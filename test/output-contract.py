#!/usr/bin/env python3
"""The public output contract: every line's schema branch, stream and exit status.

`schema/git-locks.schema.json` names each line shape a route: a line definition, or
one branch of a definition's `oneOf`, with a `title`. Each route carries `x-stream`
and `x-exit`, keyed by the command that emits it (`*` for any other command, `help`
for explicit help). Each fixture below runs `bin/git-locks` in a scratch store and
checks every line it prints: the line validates against the schema, matches exactly
one route, appeared on that route's stream for the command, and the command exited
with a status the route lists. A fixture names the routes it expects, in order, and
never builds the JSON it expects. The coverage check then fails when a route, a
command key of a route, a documented field, or a `reason`, `state` or `detail` value
has no fixture that produces it.

No case reads the wall clock, sleeps, or bounds anything by elapsed real time. The
lease clock is GIT_LOCKS_NOW, or GIT_LOCKS_CLOCK where a case moves time; cases that
race the CLI synchronize on readiness lines it writes to FIFOs, and on process exit.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import queue
import shutil
import signal
import stat
import sys
import tempfile
import threading
from contextlib import nullcontext

import jsonschema
from candidate import CANDIDATE, CLI, REFERENCE  # bin/git-locks, or LOCKS_TEST_CANDIDATE

SCHEMA = json.loads((ROOT / 'schema/git-locks.schema.json').read_text())
VALIDATOR = jsonschema.Draft202012Validator(SCHEMA)
BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
REAL_GIT = shutil.which('git')
NOW = 1000000  # a fixed epoch: nothing here depends on the host's clock
STREAMS = ('stdout', 'stderr')
ENUM_FIELDS = ('reason', 'state', 'detail')  # a value of one of these names a distinct outcome
# Every key an annotation may use: a command (a `sem` verb with its verb), `help` for an
# explicit help request (`help`, `--help`, `-h`, `<command> --help`), and `*` for any other.
COMMANDS = {'claim', 'batch', 'release', 'check', 'list', 'sweep', 'store', 'show', 'ttl', 'extend', 'with',
            'doctor', 'migrate', 'recover', 'gc', 'sem create', 'sem acquire', 'sem release', 'sem show',
            'sem list', 'sem delete', 'version', 'help', '*'}
failures = []


# ------------------------------------------------------------------ routes


class Route:
    def __init__(self, pointer, schema):
        self.pointer = pointer
        self.schema = schema
        self.id = schema.get('title') or pointer
        self.stream = schema.get('x-stream')
        self.exit = schema.get('x-exit')
        self.validator = jsonschema.Draft202012Validator(dict(SCHEMA, oneOf=[{'$ref': pointer}]))

    def key(self, command):
        """The annotation key that governs command: its own key, else `*`."""
        if isinstance(self.stream, dict) and command in self.stream:
            return command
        return '*'


def load_routes():
    routes = []
    for entry in SCHEMA['oneOf']:
        name = entry['$ref'].rsplit('/', 1)[1]
        definition = SCHEMA['$defs'][name]
        if 'oneOf' in definition:
            routes += [Route(f'#/$defs/{name}/oneOf/{i}', branch) for i, branch in enumerate(definition['oneOf'])]
        else:
            routes.append(Route(f'#/$defs/{name}', definition))
    problems = []
    seen = set()
    for route in routes:
        if 'title' not in route.schema:
            problems.append(f'{route.pointer}: no title')
        if route.id in seen:
            problems.append(f'{route.id}: title used twice')
        seen.add(route.id)
        if not isinstance(route.stream, dict) or not route.stream:
            problems.append(f'{route.id}: no x-stream')
            continue
        if not isinstance(route.exit, dict) or set(route.exit) != set(route.stream):
            problems.append(f'{route.id}: x-exit must name exactly the commands of x-stream')
            continue
        for command, stream in route.stream.items():
            if command not in COMMANDS:
                problems.append(f'{route.id}: x-stream names unknown command {command!r}')
            if stream not in STREAMS:
                problems.append(f'{route.id}: x-stream {command!r} is {stream!r}, not stdout or stderr')
            statuses = route.exit[command]
            if not statuses or not all(s == 'command' or (isinstance(s, int) and 0 <= s <= 255) for s in statuses):
                problems.append(f'{route.id}: x-exit {command!r} must list exit statuses or "command"')
    return routes, problems


def acquisition_problems():
    """$defs/acquisition states the accepted text rule (docs/decisions/acquisition-identifiers.md), no pattern of the generator."""
    rule = jsonschema.Draft202012Validator(dict(SCHEMA, oneOf=[{'$ref': '#/$defs/acquisition'}]))
    problems = []
    for value in ('', 'two\nlines', 'two\rlines', 'nul\u0000byte', 'trailing\n', 'trailing\r', '\n'):
        if rule.is_valid(value):
            problems.append(f'$defs/acquisition accepts {value!r}')
    for value in ('1000000-4242-123456789', 'stale-owner', '*', '[0-9]*', 'café', 'café', ' spaced '):
        if not rule.is_valid(value):
            problems.append(f'$defs/acquisition rejects the opaque identifier {value!r}')
    return problems


def store_line_problems():
    """The store line reports its selector's source and the self indicator, and never a `shared` claim (#84)."""
    line = SCHEMA['$defs']['store_line']
    properties = line.get('properties', {})
    problems = []
    if set(line.get('required', [])) != {'store', 'source', 'self'}:
        problems.append('store_line must require exactly store, source and self')
    if properties.get('source', {}).get('enum') != ['env', 'config', 'default']:
        problems.append('store_line source must be one of env, config and default')
    if properties.get('self', {}).get('type') != 'boolean':
        problems.append('store_line self must be a boolean')
    if 'shared' in properties:
        problems.append('store_line must not define shared: coordination cannot be read from a path')
    if line.get('additionalProperties') is not False:
        problems.append('store_line must stay closed')
    return problems


ROUTES, ROUTE_PROBLEMS = load_routes()
ROUTE_PROBLEMS += acquisition_problems()
ROUTE_PROBLEMS += store_line_problems()
OBSERVED = []  # (route id, command, line, fixture, exit status) for every line a fixture's subject run printed


def route_of(line):
    matches = [route for route in ROUTES if route.validator.is_valid(line)]
    if len(matches) != 1:
        raise AssertionError(f'{line} matches {len(matches)} routes: {[r.id for r in matches]}')
    return matches[0]


# ------------------------------------------------------------------ processes


def command_key(args):
    words = list(args)
    head = words[:words.index('--')] if '--' in words else words
    if not words or words[0] not in {'claim', 'batch', 'release', 'check', 'list', 'sweep', 'store', 'show', 'ttl',
                                     'extend', 'with', 'doctor', 'migrate', 'recover', 'gc', 'sem', 'version',
                                     'schema', 'help'}:
        return 'help' if words and words[0] in ('--help', '-h') else '*'
    if words[0] == 'help' or '--help' in head[1:] or '-h' in head[1:]:
        return 'help'
    if words[0] == 'sem':
        return 'sem ' + words[1] if len(words) > 1 else '*'
    return words[0]


class Proc:
    """A CLI process whose exit is an event, so a readiness read cannot outlive it."""

    def __init__(self, env, args, stdin=None, stdout_file=None):
        self.args = args
        self.stdout_file = stdout_file
        with stdout_file.open('w') if stdout_file else nullcontext(subprocess.PIPE) as stdout:
            self.process = subprocess.Popen([CLI, *args], env=env, text=True,
                                            stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                                            stdout=stdout, stderr=subprocess.PIPE, start_new_session=True)
        STARTED.append(self.process)
        self.events = queue.Queue()
        self.result = None
        threading.Thread(target=self._drain, args=(stdin,), daemon=True).start()

    def _drain(self, stdin):
        stdout, stderr = self.process.communicate(stdin)
        if self.stdout_file:
            stdout = self.stdout_file.read_text()
        self.result = subprocess.CompletedProcess(self.process.args, self.process.returncode, stdout, stderr)
        self.events.put(('exit', None))

    def ready(self, fifo):
        """Block until one line arrives on fifo; fail if the process exits first."""
        def read():
            with open(fifo, encoding='utf-8') as stream:
                self.events.put(('ready', stream.read()))
        threading.Thread(target=read, daemon=True).start()
        kind, text = self.events.get()
        assert kind == 'ready', f'exited {self.result.returncode} before writing {fifo.name}: {self.result.stderr!r}'
        return text

    def keep_reading(self, fifo):
        """Read every later line on fifo, so a gate pass never blocks the process."""
        def read():
            while self.process.poll() is None:
                try:
                    with open(fifo, encoding='utf-8') as stream:
                        stream.read()
                except FileNotFoundError:
                    return
        threading.Thread(target=read, daemon=True).start()

    def finish(self):
        while self.events.get()[0] != 'exit':
            pass
        return self.result


STARTED = []


class Case:
    """One fixture: a scratch store, a fixed clock, and the runs it checks."""

    def __init__(self, name, tmp):
        self.name = name
        self.dir = tmp
        self.store = tmp / 'store.git'
        scratch = tmp / 'tmp'
        scratch.mkdir()
        self.env = dict(BASE, GIT_LOCKS_STORE=str(self.store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW=str(NOW),
                        TMPDIR=str(scratch), LOCKS_CLI=CLI)

    def start(self, *args, env=None, stdin=None):
        return Proc(env or self.env, args, stdin)

    def run(self, *args, expect, status, env=None, stdin=None, proc=None, child=None):
        """Run (or finish) one subject invocation and check every line it printed."""
        result = (proc or self.start(*args, env=env, stdin=stdin)).finish()
        return self.check(args, result, expect, status, child)

    def setup(self, *args, env=None, stdin=None, status=0):
        """A preparatory run: its lines are checked against the schema and routes, not credited."""
        result = self.start(*args, env=env, stdin=stdin).finish()
        assert result.returncode == status, (args, result)
        self.check(args, result, None, status, None, subject=False)
        return result

    def receipt(self, *args, **kwargs):
        return json.loads(self.setup(*args, **kwargs).stdout.splitlines()[-1])

    def check(self, args, result, expect, status, child, subject=True):
        command = command_key(args)
        assert result.returncode == status, f'{args}: exit {result.returncode}, wanted {status}: {result}'
        text = {'stdout': result.stdout, 'stderr': result.stderr}
        if child is not None:
            # The wrapped command owns stdout; its stderr lines interleave with the lifecycle.
            assert result.stdout == child.get('stdout', ''), f'{args}: stdout is not the command\'s: {result.stdout!r}'
            text['stdout'] = ''
            rest = result.stderr.splitlines(keepends=True)
            for line in child.get('stderr', '').splitlines(keepends=True):
                assert line in rest, f'{args}: command stderr {line!r} missing from {result.stderr!r}'
                rest.remove(line)
            text['stderr'] = ''.join(rest)
        seen = []
        for stream in STREAMS:
            for raw in text[stream].splitlines():
                try:
                    line = json.loads(raw)
                except json.JSONDecodeError:
                    raise AssertionError(f'{args}: {stream} line is not JSON: {raw!r}') from None
                VALIDATOR.validate(line)
                route = route_of(line)
                key = route.key(command)
                assert isinstance(route.stream, dict) and key in route.stream, \
                    f'{route.id}: no x-stream for {command!r} (observed on {stream}, exit {status})'
                assert route.stream[key] == stream, \
                    f'{route.id}: {command!r} printed it on {stream}; x-stream says {route.stream[key]}'
                allowed = route.exit.get(key, []) if isinstance(route.exit, dict) else []
                command_status = None if child is None else child.get('status')
                assert status in allowed or ('command' in allowed and status == command_status), \
                    f'{route.id}: {command!r} exited {status}; x-exit says {allowed}'
                seen.append(route.id)
                if subject:
                    OBSERVED.append((route.id, command, line, self.name, status))
        if expect is not None:
            assert seen == expect, f'{args}: printed {seen}, expected {expect}'
        return result

    # store and environment helpers

    def git(self, *args, stdin=None, env=None):
        return subprocess.run([REAL_GIT, '--git-dir=' + str(self.store), *args], input=stdin, text=True,
                              capture_output=True, check=True, env=dict(BASE, **(env or {}))).stdout.strip()

    def put(self, path, content):
        """Replace one entry of the state tree and publish the new root, as a damaged or hand-made store."""
        blob = self.git('hash-object', '-w', '--stdin', stdin=content)
        index = {'GIT_INDEX_FILE': str(self.dir / 'edit.index')}
        self.git('read-tree', 'refs/locks/state', env=index)
        self.git('update-index', '--add', '--cacheinfo', f'100644,{blob},{path}', env=index)
        self.git('update-ref', 'refs/locks/state', self.git('write-tree', env=index))

    def stray_ref(self):
        """A ref under refs/locks/ beside the root: every later read is a store-read error."""
        self.git('update-ref', 'refs/locks/stray', self.git('rev-parse', 'refs/locks/state'))

    def fifo(self, name):
        path = self.dir / name
        os.mkfifo(path)
        return path

    def clock(self, value):
        """A GIT_LOCKS_CLOCK environment at value, and the file to move."""
        path = self.dir / 'clock'
        set_clock(path, value)
        env = {k: v for k, v in self.env.items() if k != 'GIT_LOCKS_NOW'}
        env['GIT_LOCKS_CLOCK'] = str(path)
        return env, path

    def lose_every_swap(self, passing=0, fault='swap'):
        """A `git` on PATH that fails every root update after `passing`: as a lost compare-and-swap
        (fault 'swap'), or as a write failure that is not contention (fault 'write')."""
        bindir = self.dir / 'bin'
        bindir.mkdir(exist_ok=True)
        shim = bindir / 'git'
        shim.write_text(LOSE_SWAP)
        shim.chmod(0o755)
        return dict(self.env, PATH=f'{bindir}{os.pathsep}{self.env["PATH"]}', LOCKS_REAL_GIT=REAL_GIT,
                    LOCKS_SHIM_DIR=str(self.dir), LOCKS_SHIM_PASS=str(passing), LOCKS_SHIM_FAULT=fault)

    def failing_ps(self):
        """A `ps` on PATH that fails, so the wrapper cannot hand the command the terminal."""
        bindir = self.dir / 'psbin'
        bindir.mkdir()
        shim = bindir / 'ps'
        shim.write_text('#!/bin/sh\nexit 1\n')
        shim.chmod(0o755)
        return dict(self.env, PATH=f'{bindir}{os.pathsep}{self.env["PATH"]}')


# Every root publication after the first LOCKS_SHIM_PASS fails the way a concurrent writer makes it fail.
LOSE_SWAP = r'''#!/usr/bin/env bash
set -u
if [[ " $* " == *" update-ref "* ]]; then
  count=0
  [[ ! -f "${LOCKS_SHIM_DIR}/swaps" ]] || read -r count <"${LOCKS_SHIM_DIR}/swaps"
  count=$((count + 1))
  printf '%s\n' "${count}" >"${LOCKS_SHIM_DIR}/swaps"
  if ((count > LOCKS_SHIM_PASS)); then
    input="$(cat)"
    while read -r verb ref new old; do
      if [[ "${verb}" == update && "${ref}" == refs/locks/state && "${LOCKS_SHIM_FAULT}" == write ]]; then
        if [[ -n "${LOCKS_SHIM_READY:-}" ]]; then
          printf 'ready\n' >"${LOCKS_SHIM_READY}"
          read -r verdict <"${LOCKS_SHIM_RESUME}"
        fi
        printf 'fatal: unable to write refs/locks/state: No space left on device\n' >&2
        exit 128
      elif [[ "${verb}" == update && "${ref}" == refs/locks/state ]]; then
        printf "fatal: cannot lock ref 'refs/locks/state': is at %s but expected %s\n" "${new}" "${old}" >&2
        exit 128
      fi
    done <<<"${input}"
    printf '%s\n' "${input}" | exec "${LOCKS_REAL_GIT}" "$@"
  fi
fi
exec "${LOCKS_REAL_GIT}" "$@"
'''

CHILD = {'stdout': 'command stdout\n', 'stderr': 'command stderr\n', 'status': 3}
CHILD_SCRIPT = 'printf "command stdout\\n"; printf "command stderr\\n" >&2; exit 3'


def set_clock(clock, value):
    """Replace the clock file in one rename so the CLI never reads a partial write."""
    staged = clock.with_name(clock.name + '.next')
    staged.write_text(f'{value}\n')
    os.replace(staged, clock)


def wrapped(script):
    return ['--', 'sh', '-c', script]


# ------------------------------------------------------------------ fixtures

FIXTURES = []


def fixture(function):
    FIXTURES.append(function)
    return function


# claim and batch


@fixture
def claim_paths(f):
    f.run('claim', '--job', 'a', '--holder', 'alice', '--ttl', '100', '--note', 'refactor', 'src/', 'README.md',
          expect=['claimed'], status=0)


@fixture
def claim_child(f):
    f.setup('claim', '--job', 'parent', '--holder', 'alice', 'src/')
    f.run('claim', '--job', 'child', '--holder', 'alice', '--parent', 'parent', 'docs/x.md',
          expect=['claimed'], status=0)


@fixture
def claim_refused_exact_path(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'x.md')
    f.run('claim', '--job', 'b', '--holder', 'bob', 'x.md', expect=['refused/path'], status=1)


@fixture
def claim_refused_under_prefix(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--note', 'build', 'dist/')
    f.run('claim', '--job', 'b', '--holder', 'bob', 'dist/app.js', expect=['refused/path'], status=1)


@fixture
def claim_parent_missing(f):
    f.run('claim', '--job', 'c', '--holder', 'alice', '--parent', 'absent', 'x.md',
          expect=['refused/parent'], status=1)


@fixture
def claim_parent_expired(f):
    f.setup('claim', '--job', 'p', '--holder', 'alice', '--ttl', '10', 'x.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    f.run('claim', '--job', 'c', '--holder', 'alice', '--parent', 'p', 'y.md', env=later,
          expect=['refused/parent'], status=1)


@fixture
def claim_parent_holder(f):
    f.setup('claim', '--job', 'p', '--holder', 'alice', 'x.md')
    f.run('claim', '--job', 'c', '--holder', 'bob', '--parent', 'p', 'y.md', expect=['refused/parent'], status=1)


@fixture
def claim_parent_cycle(f):
    f.setup('claim', '--job', 'p', '--holder', 'alice', 'x.md')
    f.setup('claim', '--job', 'c', '--holder', 'alice', '--parent', 'p', 'y.md')
    f.run('claim', '--job', 'p', '--holder', 'alice', '--parent', 'c', 'x.md', expect=['refused/parent'], status=1)


@fixture
def claim_parent_descendants(f):
    f.setup('claim', '--job', 'p', '--holder', 'alice', 'x.md')
    f.setup('claim', '--job', 'c', '--holder', 'alice', '--parent', 'p', 'y.md')
    f.run('claim', '--job', 'p', '--holder', 'alice', 'z.md', expect=['refused/parent'], status=1)


@fixture
def claim_transaction(f):
    f.setup('claim', '--job', 'seed', '--holder', 'alice', 'seed.md')
    f.run('claim', '--job', 'a', '--holder', 'alice', 'x.md', env=f.lose_every_swap(),
          expect=['refused/transaction'], status=1)


@fixture
def claim_usage(f):
    f.run('claim', '--job', 'a', '--holder', 'alice', '--ttl', '0', 'x.md', expect=['error/exit-2'], status=2)


@fixture
def claim_store_write(f):
    f.setup('claim', '--job', 'seed', '--holder', 'alice', 'seed.md')
    objects = f.store / 'objects'
    modes = {p: p.stat().st_mode for p in [objects, *objects.rglob('*')] if p.is_dir()}
    try:
        for path, mode in modes.items():
            path.chmod(stat.S_IMODE(mode) & ~0o222)
        f.run('claim', '--job', 'a', '--holder', 'alice', 'x.md', expect=['error/exit-2'], status=2)
    finally:
        for path, mode in modes.items():
            path.chmod(stat.S_IMODE(mode))


@fixture
def batch_claimed(f):
    records = 'job: a\nholder: alice\nnote: docs\npaths:\ndocs/\n\njob: b\nholder: alice\nparent: a\npaths:\nsrc/x.md\n'
    f.run('batch', stdin=records, expect=['claimed', 'claimed'], status=0)


@fixture
def batch_refused_path(f):
    f.setup('claim', '--job', 'held', '--holder', 'bob', 'x.md')
    f.run('batch', stdin='job: a\nholder: alice\npaths:\nx.md\n', expect=['refused/path'], status=1)


@fixture
def batch_duplicate(f):
    records = ('job: a\nholder: alice\npaths:\nm.md\n\njob: b\nholder: alice\npaths:\nm.md\n\n'
               'job: c\nholder: alice\npaths:\nn/\n\njob: d\nholder: alice\npaths:\nn/o.md\n')
    f.run('batch', stdin=records, expect=['refused/duplicate', 'refused/duplicate'], status=1)


@fixture
def batch_parent(f):
    f.run('batch', stdin='job: a\nholder: alice\nparent: absent\npaths:\nx.md\n', expect=['refused/parent'], status=1)


@fixture
def batch_transaction(f):
    f.setup('claim', '--job', 'seed', '--holder', 'alice', 'seed.md')
    f.run('batch', stdin='job: a\nholder: alice\npaths:\nx.md\n', env=f.lose_every_swap(),
          expect=['refused/transaction'], status=1)


# release, extend, show, ttl, list, check


@fixture
def release_cascade(f):
    f.setup('claim', '--job', 'p', '--holder', 'alice', 'x.md', 'y.md')
    f.setup('claim', '--job', 'c', '--holder', 'alice', '--parent', 'p', 'z.md')
    f.run('release', '--job', 'p', expect=['released/path'], status=0)


@fixture
def release_guards(f):
    # matching, stale, absent: one line per --job, in order
    held = f.receipt('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.setup('claim', '--job', 'b', '--holder', 'alice', 'b.md')
    f.run('release', '--job', 'a', '--acquisition', held['acquisition'], '--job', 'b', '--acquisition', 'stale',
          '--job', 'absent', '--acquisition', 'stale', expect=['released/path', 'nothing/path', 'nothing/path'],
          status=0)


@fixture
def release_expired_matching_guard(f):
    held = f.receipt('claim', '--job', 'a', '--holder', 'alice', '--ttl', '10', 'a.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    f.run('release', '--job', 'a', '--record', held['record'], '--acquisition', held['acquisition'], env=later,
          expect=['released/path'], status=0)


@fixture
def release_malformed_guard(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('release', '--job', 'a', '--acquisition', 'two\nlines', expect=['error/exit-2'], status=2)


@fixture
def release_transaction(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('release', '--job', 'a', env=f.lose_every_swap(), expect=['refused/transaction'], status=1)


@fixture
def extend_matching_guard(f):
    held = f.receipt('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('extend', '--job', 'a', '--ttl', '600', '--acquisition', held['acquisition'], expect=['extended'], status=0)


@fixture
def extend_reports_renewed_semaphores(f):
    held = f.receipt('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    def same_acquisition(record):
        return '\n'.join('acquisition: ' + held['acquisition'] if line.startswith('acquisition: ') else line
                         for line in record.splitlines())
    weighted_slot(f, same_acquisition)
    result = f.run('extend', '--job', 'a', '--ttl', '600', '--acquisition', held['acquisition'],
                   expect=['extended'], status=0)
    assert json.loads(result.stdout)['semaphores'] == ['pool']


@fixture
def extend_stale_guard(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('extend', '--job', 'a', '--ttl', '600', '--acquisition', 'stale', expect=['refused/renewal'], status=1)


@fixture
def extend_expired(f):
    held = f.receipt('claim', '--job', 'a', '--holder', 'alice', '--ttl', '10', 'a.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    f.run('extend', '--job', 'a', '--ttl', '600', '--acquisition', held['acquisition'], env=later,
          expect=['refused/renewal'], status=1)


@fixture
def extend_missing(f):
    f.run('extend', '--job', 'absent', '--ttl', '600', expect=['missing/job'], status=1)


@fixture
def extend_transaction(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('extend', '--job', 'a', '--ttl', '600', env=f.lose_every_swap(), expect=['refused/transaction'], status=1)


@fixture
def show_and_ttl(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('show', '--job', 'a', expect=['lock'], status=0)
    f.run('ttl', '--job', 'a', expect=['ttl'], status=0)
    f.run('show', '--job', 'absent', expect=['missing/job'], status=1)
    f.run('ttl', '--job', 'absent', expect=['missing/job'], status=1)


@fixture
def list_live_expired_child(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--note', 'release prep', 'a.md')
    f.setup('claim', '--job', 'b', '--holder', 'alice', '--parent', 'a', 'b.md')
    f.setup('claim', '--job', 'c', '--holder', 'bob', '--ttl', '10', 'c.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    f.run('list', env=later, expect=['lock', 'lock', 'lock'], status=0)


@fixture
def list_no_init(f):
    f.run('list', '--no-init', expect=['store-missing'], status=1)


@fixture
def check_free_exact_prefix_expired(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--note', 'build', 'dist/')
    f.setup('claim', '--job', 'b', '--holder', 'alice', 'src/main.c')
    f.setup('claim', '--job', 'c', '--holder', 'alice', '--ttl', '10', 'old.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    f.run('check', 'free.md', env=later, expect=['check'], status=0)
    f.run('check', 'free.md', 'old.md', env=later, expect=['check', 'check'], status=0)
    f.run('check', 'src/main.c', 'dist/app.js', 'src/', env=later, expect=['check', 'check', 'check'], status=1)


@fixture
def check_invalid_after_valid(f):
    # An invalid path is refused before any path is checked or the store is read (#145): no check line.
    f.run('check', 'free.md', '/absolute', expect=['error/exit-2'], status=2)


# sweep


@fixture
def sweep_cascade(f):
    f.setup('claim', '--job', 'a-parent', '--holder', 'alice', '--ttl', '10', 'x.md')
    f.setup('claim', '--job', 'b-child', '--holder', 'alice', '--ttl', '10', '--parent', 'a-parent', 'y.md')
    f.setup('claim', '--job', 'c-grandchild', '--holder', 'alice', '--ttl', '10', '--parent', 'b-child', 'z.md')
    f.setup('claim', '--job', 'd-unrelated', '--holder', 'bob', '--ttl', '10', 'unrelated.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    result = f.run('sweep', env=later, expect=['swept', 'swept'], status=0)
    family, unrelated = map(json.loads, result.stdout.splitlines())
    assert family['job'] == 'a-parent' and family['cascaded'] == ['b-child', 'c-grandchild'], family
    assert unrelated['job'] == 'd-unrelated', unrelated
    assert not result.stderr, result.stderr
    f.run('sweep', env=later, expect=[], status=0)


def sweep_after_change(f, change):
    """Sweep reads the expired lock, then the lock changes before sweep can delete it."""
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--ttl', '10', 'x.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    gate = f.dir / 'gate'
    ready = f.fifo('gate.ready')
    proc = f.start('sweep', env=dict(later, GIT_LOCKS_PAUSE_AFTER_READ=str(gate)))
    proc.ready(ready)  # sweep has read the store and seen the expired lock
    change(later)
    gate.touch()
    proc.keep_reading(ready)
    f.run('sweep', proc=proc, expect=['skipped'], status=0)


@fixture
def sweep_skipped_replaced(f):
    sweep_after_change(f, lambda env: f.setup('claim', '--job', 'a', '--holder', 'alice', 'x.md', env=env))


@fixture
def sweep_skipped_removed(f):
    sweep_after_change(f, lambda env: f.setup('release', '--job', 'a', env=env))


@fixture
def sweep_store_write_after_swept(f):
    # Each expired lock is its own publication: the second fails after the first line was printed.
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--ttl', '10', 'x.md')
    f.setup('claim', '--job', 'b', '--holder', 'alice', '--ttl', '10', 'y.md')
    ready = f.fifo('write.ready')
    resume = f.fifo('write.resume')
    stdout = f.dir / 'sweep.stdout'
    later = dict(f.lose_every_swap(passing=1, fault='write'), GIT_LOCKS_NOW=str(NOW + 20),
                 LOCKS_SHIM_READY=str(ready), LOCKS_SHIM_RESUME=str(resume))
    proc = Proc(later, ('sweep',), stdout_file=stdout)
    proc.ready(ready)
    try:
        first = stdout.read_text()
    finally:
        with resume.open('w') as gate:
            gate.write('continue\n')
    result = f.run('sweep', proc=proc, expect=['swept', 'error/exit-2'], status=2)
    assert first and json.loads(first)['job'] == 'a', first
    assert json.loads(result.stdout)['job'] == 'a', result.stdout
    assert json.loads(result.stderr)['reason'] == 'store-write', result.stderr
    remaining = f.git('ls-tree', '-r', '--name-only', 'refs/locks/state', 'jobs').splitlines()
    assert remaining == ['jobs/b'], remaining


@fixture
def sweep_skipped_contended(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--ttl', '10', 'x.md')
    before = f.git('rev-parse', 'refs/locks/state')
    later = dict(f.lose_every_swap(), GIT_LOCKS_NOW=str(NOW + 20))
    result = f.run('sweep', env=later, expect=['skipped'], status=0)
    assert json.loads(result.stderr)['job'] == 'a', result.stderr
    assert f.git('rev-parse', 'refs/locks/state') == before


@fixture
def sweep_refreshes_the_snapshot_clock(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', '--ttl', '10', 'x.md')
    before = f.git('rev-parse', 'refs/locks/state')
    later, clock = f.clock(NOW + 20)
    gate = f.dir / 'sweep-gate'
    ready = f.fifo('sweep-gate.ready')
    proc = f.start('sweep', env=dict(later, GIT_LOCKS_PAUSE_AFTER_READ=str(gate)))
    proc.ready(ready)
    clock.write_text('invalid\n')
    gate.touch()
    proc.keep_reading(ready)
    result = f.run('sweep', proc=proc, expect=['error/exit-2'], status=2)
    assert json.loads(result.stderr)['reason'] == 'clock', result.stderr
    assert f.git('rev-parse', 'refs/locks/state') == before


# store, version, help, usage, store errors, doctor, migrate


@fixture
def store_version_help(f):
    f.run('store', expect=['store'], status=0)
    f.run('version', expect=['version'], status=0)
    f.run('help', expect=['usage'], status=0)
    f.run('-h', expect=['usage'], status=0)
    f.run('claim', '--help', expect=['usage'], status=0)
    f.run('sem', 'acquire', '--help', expect=['usage'], status=0)


@fixture
def usage_errors(f):
    f.run(expect=['usage'], status=2)
    f.run('unknown', expect=['usage'], status=2)
    # Contract D1 preserves the full usage event from Bash. The preview
    # emits one error naming the missing argument for a recognized command.
    for args, detail in (
        (('claim',), 'claim needs --job <id>'),
        (('with', '--job', 'a', '--holder', 'alice', 'x.md'), 'with needs -- followed by the <command> to run'),
    ):
        if Path(CLI).samefile(REFERENCE):
            f.run(*args, expect=['usage'], status=2)
        else:
            result = f.run(*args, expect=['error/exit-2'], status=2)
            assert json.loads(result.stderr) == {'event': 'error', 'reason': 'usage', 'detail': detail}, result


@fixture
def store_read(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.stray_ref()
    f.run('check', 'a.md', expect=['error/exit-2'], status=2)
    f.run('list', expect=['error/exit-2'], status=2)


@fixture
def doctor_healthy(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('doctor', expect=['doctor'], status=0)


@fixture
def doctor_findings(f):
    f.setup('claim', '--job', 'p', '--holder', 'alice', '--ttl', '10', 'x.md')
    f.setup('claim', '--job', 'c', '--holder', 'alice', '--ttl', '100', '--parent', 'p', 'y.md')
    later = dict(f.env, GIT_LOCKS_NOW=str(NOW + 20))
    f.run('doctor', env=later, expect=['finding', 'doctor'], status=1)


@fixture
def doctor_operational(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    (f.store / 'refs/locks/state.lock').write_text('left behind\n')
    f.run('doctor', expect=['doctor'], status=0)


@fixture
def migrate_legacy(f):
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.setup('sem', 'create', 'pool', '--capacity', '2')
    # Downgrade the stopped scratch store to the per-ref layout that 0.7 clients wrote.
    for row in f.git('ls-tree', '-r', 'refs/locks/state').splitlines():
        meta, name = row.split('\t')
        f.git('update-ref', 'refs/locks/' + name, meta.split()[2])
    f.git('update-ref', '-d', 'refs/locks/state')
    f.run('migrate', '--offline', expect=['migrated'], status=0)


@fixture
def recover_offline(f):
    backup = str(f.dir / 'backup')
    f.run('recover', '--offline', '--backup', backup, expect=['store-missing'], status=1)
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'a.md')
    f.run('recover', '--offline', '--backup', backup, expect=['recovery/clean'], status=0)
    (f.store / 'refs/locks/state.lock').write_text('left by a killed writer\n')
    f.run('recover', '--offline', '--backup', backup, expect=['recovery/receipt', 'recovery/receipt'], status=0)
    f.put('future/authority', 'unknown\n')
    f.run('recover', '--offline', '--backup', str(f.dir / 'second'), expect=['refused/recovery'], status=1)


@fixture
def gc_offline(f):
    f.run('gc', '--offline', expect=['store-missing'], status=1)
    f.setup('claim', '--job', 'a', '--holder', 'alice', 'src/a.md')
    f.setup('release', '--job', 'a')
    f.run('store', '--objects', expect=['store'], status=0)
    f.run('gc', expect=['error/exit-2'], status=2)
    f.run('gc', '--offline', expect=['maintained'], status=0)


# semaphores


@fixture
def sem_lifecycle(f):
    f.run('sem', 'create', 'pool', '--capacity', '2', expect=['created'], status=0)
    f.run('sem', 'create', 'pool', '--capacity', '2', expect=['refused/exists'], status=1)
    f.run('sem', 'acquire', 'pool', '--job', 'a', '--holder', 'alice', expect=['acquired'], status=0)
    f.run('sem', 'acquire', 'pool', '--job', 'b', '--holder', 'bob', expect=['acquired'], status=0)
    f.run('sem', 'acquire', 'pool', '--job', 'c', '--holder', 'carol', expect=['refused/capacity'], status=1)
    f.run('sem', 'show', 'pool', expect=['sem'], status=0)
    f.run('sem', 'list', expect=['sem'], status=0)
    f.run('sem', 'delete', 'pool', expect=['refused/live'], status=1)
    f.run('sem', 'release', 'pool', '--job', 'a', '--acquisition', 'stale', expect=['nothing/semaphore'], status=0)
    f.run('sem', 'release', 'pool', '--job', 'a', expect=['released/semaphore'], status=0)
    f.run('sem', 'release', 'pool', '--job', 'a', expect=['nothing/semaphore'], status=0)
    f.run('sem', 'release', 'pool', '--job', 'b', expect=['released/semaphore'], status=0)
    f.run('sem', 'delete', 'pool', expect=['deleted'], status=0)


@fixture
def sem_missing(f):
    for args in (('acquire', 'absent', '--job', 'a', '--holder', 'alice'), ('release', 'absent', '--job', 'a'),
                 ('show', 'absent'), ('delete', 'absent')):
        f.run('sem', *args, expect=['missing/semaphore'], status=1)


@fixture
def sem_transactions(f):
    f.setup('sem', 'create', 'pool', '--capacity', '2')
    f.setup('sem', 'create', 'idle', '--capacity', '2')
    f.setup('sem', 'acquire', 'pool', '--job', 'a', '--holder', 'alice')
    lose = f.lose_every_swap()
    f.run('sem', 'create', 'new', '--capacity', '1', env=lose, expect=['refused/transaction'], status=1)
    f.run('sem', 'acquire', 'pool', '--job', 'b', '--holder', 'bob', env=lose,
          expect=['refused/transaction'], status=1)
    f.run('sem', 'release', 'pool', '--job', 'a', env=lose, expect=['refused/transaction'], status=1)
    f.run('sem', 'delete', 'idle', env=lose, expect=['refused/transaction'], status=1)


@fixture
def sem_acquire_without_scratch_space(f):
    not_directory = f.dir / 'file'
    not_directory.touch()
    for temporary in (f.dir / 'absent', not_directory):
        env = dict(f.env, TMPDIR=str(temporary))
        result = f.run('sem', 'acquire', 'pool', '--job', 'a', '--holder', 'alice', env=env,
                       expect=['error/failed'], status=1)
        assert json.loads(result.stderr)['detail'].startswith('cannot create a temporary directory:')
    f.run('sem', 'acquire', 'pool', '--job', 'a', '--holder', 'alice', expect=['missing/semaphore'], status=1)


@fixture
def sem_acquire_clock_backwards(f):
    f.setup('sem', 'create', 'pool', '--capacity', '1')
    f.setup('sem', 'acquire', 'pool', '--job', 'a', '--holder', 'alice')
    env, clock = f.clock(NOW)
    announced = f.fifo('clock.ready')
    proc = f.start('sem', 'acquire', 'pool', '--job', 'b', '--holder', 'bob', '--wait', '10', env=env)
    proc.ready(announced)  # refused once; now waiting for the clock to reach the next instant
    set_clock(clock, NOW - 1)
    f.run('sem', 'acquire', proc=proc, expect=['error/exit-2'], status=2)


def weighted_slot(f, edit):
    """A slot record edited in the store, as a client or a hand repair could leave it."""
    f.setup('sem', 'create', 'pool', '--capacity', '3')
    f.setup('sem', 'acquire', 'pool', '--job', 'a', '--holder', 'alice')
    path = 'sem/pool/slots/a'
    record = f.git('cat-file', 'blob', f'refs/locks/state:{path}')
    f.put(path, edit(record) + '\n')


@fixture
def sem_show_weighted_leading_zero(f):
    # A stored count with a leading zero is the decimal it spells, as every stored number is.
    weighted_slot(f, lambda r: r.replace('git-locks-slot/1', 'git-locks-slot/2') + '\ncount: 02')
    result = f.run('sem', 'show', 'pool', expect=['sem'], status=0)
    row = json.loads(result.stdout)
    assert row['live'] == 2 and row['slots'][0]['count'] == 2, row


@fixture
def sem_weighted_record_without_count(f):
    weighted_slot(f, lambda r: r.replace('git-locks-slot/1', 'git-locks-slot/2'))
    f.run('sem', 'show', 'pool', expect=['error/exit-2'], status=2)


@fixture
def sem_unweighted_record_with_count(f):
    weighted_slot(f, lambda r: r + '\ncount: 2')
    f.run('sem', 'show', 'pool', expect=['error/exit-2'], status=2)


# with


@fixture
def with_paths_and_slots(f):
    # Combined slot and path admission, child stdout and stderr passthrough, cleanup.
    f.setup('sem', 'create', 'pool', '--capacity', '3')
    f.setup('sem', 'create', 'gpu', '--capacity', '1')
    f.setup('claim', '--job', 'parent', '--holder', 'alice', 'parent.md')
    f.run('with', '--job', 'w', '--holder', 'alice', '--sem', 'pool*2', '--sem', 'gpu', '--parent', 'parent',
          '--note', 'nightly', 'x.md', 'out/', *wrapped(CHILD_SCRIPT),
          expect=['acquired', 'acquired', 'claimed', 'released/path', 'released/semaphore', 'released/semaphore'],
          status=3, child=CHILD)


@fixture
def with_refused_path(f):
    f.setup('claim', '--job', 'held', '--holder', 'bob', 'x.md')
    f.run('with', '--job', 'w', '--holder', 'alice', 'x.md', *wrapped(CHILD_SCRIPT), expect=['refused/path'],
          status=1, child={})


@fixture
def with_refused_parent(f):
    f.run('with', '--job', 'w', '--holder', 'alice', '--parent', 'absent', 'x.md', *wrapped(CHILD_SCRIPT),
          expect=['refused/parent'], status=1, child={})


@fixture
def with_refused_capacity(f):
    f.setup('sem', 'create', 'pool', '--capacity', '1')
    f.setup('sem', 'acquire', 'pool', '--job', 'other', '--holder', 'bob')
    f.run('with', '--job', 'w', '--holder', 'alice', '--sem', 'pool', *wrapped(CHILD_SCRIPT),
          expect=['refused/capacity'], status=1, child={})


@fixture
def with_missing_semaphore(f):
    f.run('with', '--job', 'w', '--holder', 'alice', '--sem', 'absent', *wrapped(CHILD_SCRIPT),
          expect=['missing/semaphore'], status=1, child={})


@fixture
def with_refused_active(f):
    f.setup('claim', '--job', 'w', '--holder', 'alice', 'x.md')
    f.run('with', '--job', 'w', '--holder', 'alice', 'y.md', *wrapped(CHILD_SCRIPT), expect=['refused/active'],
          status=1, child={})
    f.setup('sem', 'create', 'pool', '--capacity', '2')
    f.setup('sem', 'acquire', 'pool', '--job', 's', '--holder', 'alice')
    f.run('with', '--job', 's', '--holder', 'alice', '--sem', 'pool', *wrapped(CHILD_SCRIPT),
          expect=['refused/active'], status=1, child={})


@fixture
def with_transaction(f):
    f.setup('claim', '--job', 'seed', '--holder', 'alice', 'seed.md')
    f.run('with', '--job', 'w', '--holder', 'alice', 'x.md', *wrapped(CHILD_SCRIPT), env=f.lose_every_swap(),
          expect=['refused/transaction'], status=1, child={})


@fixture
def with_lost_missing(f):
    # The command releases its own path and slot; cleanup finds both gone.
    f.setup('sem', 'create', 'pool', '--capacity', '1')
    script = '"$LOCKS_CLI" release --job w >/dev/null && "$LOCKS_CLI" sem release pool --job w >/dev/null'
    f.run('with', '--job', 'w', '--holder', 'alice', '--sem', 'pool', 'x.md', *wrapped(script),
          expect=['acquired', 'claimed', 'lost', 'lost'], status=125, child={'status': 0})


@fixture
def with_lost_superseded(f):
    script = '"$LOCKS_CLI" release --job w >/dev/null && "$LOCKS_CLI" claim --job w --holder bob x.md >/dev/null'
    f.run('with', '--job', 'w', '--holder', 'alice', 'x.md', *wrapped(script), expect=['claimed', 'lost'],
          status=125, child={'status': 0})


@fixture
def with_lost_expired_during_command(f):
    env, _clock = f.clock(NOW)
    script = f'printf "%s\\n" {NOW + 100} >"$GIT_LOCKS_CLOCK.next" && mv "$GIT_LOCKS_CLOCK.next" "$GIT_LOCKS_CLOCK"'
    f.run('with', '--job', 'w', '--holder', 'alice', '--ttl', '10', 'x.md', *wrapped(script), env=env,
          expect=['claimed', 'released/path', 'lost'], status=125, child={'status': 0})


def with_change_at_admission(f, change, expect):
    """Pause the wrapper's admission at its publication, change the store, then let it publish."""
    env, clock = f.clock(NOW)
    gate = f.dir / 'gate'
    ready = f.fifo('gate.ready')
    proc = f.start('with', '--job', 'w', '--holder', 'alice', '--ttl', '10', 'x.md', *wrapped(CHILD_SCRIPT),
                   env=dict(env, GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate)))
    proc.ready(ready)
    change(clock)
    gate.touch()
    proc.keep_reading(ready)
    f.run('with', proc=proc, expect=expect, status=125, child={})


@fixture
def with_lost_expired_before_command(f):
    with_change_at_admission(f, lambda clock: set_clock(clock, NOW + 100), ['claimed', 'lost', 'released/path'])


@fixture
def with_failed_verification(f):
    f.setup('claim', '--job', 'seed', '--holder', 'alice', 'seed.md')
    with_change_at_admission(f, lambda clock: f.stray_ref(),
                             ['claimed', 'error/exit-2', 'with-failed', 'error/exit-2', 'with-failed'])


@fixture
def with_failed_cleanup(f):
    script = ('git --git-dir="$GIT_LOCKS_STORE" update-ref refs/locks/stray '
              '"$(git --git-dir="$GIT_LOCKS_STORE" rev-parse refs/locks/state)"; ' + CHILD_SCRIPT)
    f.run('with', '--job', 'w', '--holder', 'alice', 'x.md', *wrapped(script),
          expect=['claimed', 'error/exit-2', 'with-failed'], status=125, child=CHILD)


@fixture
def with_failed_launch(f):
    args = ('with', '--job', 'w', '--holder', 'alice', 'x.md', *wrapped(CHILD_SCRIPT))
    expected = ['claimed', 'with-failed', 'released/path']
    if Path(CLI).samefile(REFERENCE):
        f.run(*args, env=f.failing_ps(), expect=expected, status=125, child={})
        return

    # The Rust supervisor uses the terminal API directly. Fail its launch
    # handshake and check the same public output as the failing Bash probe.
    gate = f.fifo('launch')
    ready = f.fifo('launch.ready')
    env = dict(f.env, GIT_LOCKS_PAUSE_IN_LAUNCH=str(gate))
    with os.fdopen(os.open(ready, os.O_RDWR), 'rb', buffering=0), \
         os.fdopen(os.open(gate, os.O_RDWR), 'wb', buffering=0) as verdict:
        verdict.write(b'f')
        f.run(*args, env=env, expect=expected, status=125, child={})


@fixture
def with_terminated(f):
    started = f.fifo('started')
    block = f.fifo('block')  # nothing writes it: the command waits on it until TERM ends it
    script = f'printf "started\\n" >"{started}"; read -r line <"{block}"'
    proc = f.start('with', '--job', 'w', '--holder', 'alice', 'x.md', *wrapped(script))
    proc.ready(started)
    proc.process.send_signal(signal.SIGTERM)
    f.run('with', proc=proc, expect=['claimed', 'released/path'], status=143, child={})


@fixture
def with_failed_renewal(f):
    """`with --renew` (#78): a stray ref makes the first renewal cycle's read fail, so the wrapper stops the
    command and reports with-failed reason renewal; cleanup reads the same store and fails too. The Bash reference
    does not implement --renew and refuses it as an unknown option (docs/contract.md, D7)."""
    args = ('with', '--renew', '--ttl', '3', '--job', 'w', '--holder', 'alice', 'x.md')
    if not CANDIDATE:
        f.run(*args, *wrapped(CHILD_SCRIPT), expect=['usage'], status=2)
        return
    env, clock = f.clock(NOW)
    started = f.fifo('started')
    block = f.fifo('block')  # Nothing writes it; the supervisor terminates the blocked command.
    script = f'printf "started\\n" >"{started}"; read -r line <"{block}"'
    proc = f.start(*args, *wrapped(script), env=env)
    proc.ready(started)
    f.stray_ref()
    set_clock(clock, NOW + 1)  # one renewal interval: the cycle falls due
    f.run('with', proc=proc, expect=['claimed', 'error/exit-2', 'with-failed', 'error/exit-2', 'with-failed'],
          status=125, child={})


@fixture
def with_wait_clock_backwards(f):
    f.setup('claim', '--job', 'held', '--holder', 'bob', 'x.md')
    env, clock = f.clock(NOW)
    announced = f.fifo('clock.ready')
    proc = f.start('with', '--job', 'w', '--holder', 'alice', '--wait', '10', 'x.md', *wrapped(CHILD_SCRIPT),
                   env=env)
    proc.ready(announced)
    set_clock(clock, NOW - 1)
    f.run('with', proc=proc, expect=['error/exit-2'], status=2, child={})


# ------------------------------------------------------------------ coverage


def fields(schema, prefix=''):
    """Every documented property of a route, nested objects and array items included."""
    out = set()
    for name, sub in schema.get('properties', {}).items():
        out.add(prefix + name)
        if 'properties' in sub:
            out |= fields(sub, prefix + name + '.')
        items = sub.get('items', {})
        if 'properties' in items:
            out |= fields(items, prefix + name + '[].')
    return out


def present(line, prefix=''):
    out = set()
    for name, value in line.items():
        out.add(prefix + name)
        if isinstance(value, dict):
            out |= present(value, prefix + name + '.')
        if isinstance(value, list):
            for item in value:
                if isinstance(item, dict):
                    out |= present(item, prefix + name + '[].')
    return out


def outcomes(schema):
    """The values of reason, state and detail that name distinct outcomes of a route."""
    out = set()
    for name in ENUM_FIELDS:
        sub = schema.get('properties', {}).get(name, {})
        values = sub.get('enum', [sub['const']] if 'const' in sub else [])
        out |= {(name, value) for value in values}
    return out


# Annotated emitters that only a broken internal invariant can reach, so no fixture can produce them.
# Each is printed on every run; a fixture that does produce one makes its entry unnecessary.
INVARIANT_ONLY = {
    ('error/failed', 'with'): 'only `fail "${PLAN_CONFLICT}" 1` in admission or cleanup planning emits it',
}


# Outcomes only the Rust preview emits, because they need an option the Bash reference refuses (docs/contract.md
# deliberate differences). Run against the reference, each is printed instead of required; a candidate must
# produce it.
PREVIEW_ONLY = {
    ('with-failed', 'reason', 'renewal'): '`with --renew` (#78); the Bash reference refuses --renew (D7)',
}


def coverage(shared_only):
    problems = []
    table = []
    for route in ROUTES:
        rows = [o for o in OBSERVED if o[0] == route.id]
        if not rows:
            problems.append(f'{route.id}: no fixture produces it')
        for key in (route.stream or {}):
            if key == '*':
                hit = [o for o in rows if route.key(o[1]) == '*']
            else:
                hit = [o for o in rows if o[1] == key]
            if hit and (route.id, key) in INVARIANT_ONLY:
                problems.append(f'{route.id}: a fixture produces it from {key!r}; remove its INVARIANT_ONLY entry')
            elif not hit and (route.id, key) in INVARIANT_ONLY:
                print(f'UNFIXTURED {route.id} from {key!r}: {INVARIANT_ONLY[route.id, key]}', flush=True)
            elif not hit:
                problems.append(f'{route.id}: no fixture produces it from {key!r}')
        seen = set().union(*(present(o[2]) for o in rows)) if rows else set()
        for name in sorted(fields(route.schema) - seen):
            problems.append(f'{route.id}: no fixture produces field {name}')
        values = {(n, o[2][n]) for o in rows for n in ENUM_FIELDS if n in o[2]}
        for name, value in sorted(outcomes(route.schema) - values):
            if (not CANDIDATE or shared_only) and (route.id, name, value) in PREVIEW_ONLY:
                print(f'PREVIEW-ONLY {route.id} {name} {value!r}: {PREVIEW_ONLY[route.id, name, value]}', flush=True)
                continue
            problems.append(f'{route.id}: no fixture produces {name} {value!r}')
        names = sorted({o[3] for o in rows})
        streams = sorted({f'{route.stream.get(route.key(o[1]))}' for o in rows}) if rows else []
        # Observed exits: an annotated status no fixture produces is stated from the code, not observed.
        exits = sorted({f'{o[1]} {o[4]}' for o in rows})
        table.append((route.id, ', '.join(streams), '; '.join(exits), ', '.join(names)))
    return problems, table


# ------------------------------------------------------------------ main


def main():
    """Run every fixture, then the coverage check; named fixtures alone skip the coverage check."""
    checks = 0
    shared_only = sys.argv[1:] == ['--shared']
    only = set() if shared_only else set(sys.argv[1:])
    for problem in ROUTE_PROBLEMS:
        failures.append(problem)
        print('FAIL schema', problem, flush=True)
    for function in FIXTURES:
        name = function.__name__.replace('_', '-')
        if shared_only and function is with_failed_renewal:
            continue
        if only and name not in only:
            continue
        try:
            with tempfile.TemporaryDirectory(prefix='locks-output-') as tmp:
                function(Case(name, Path(tmp)))
            checks += 1
            print('PASS', name, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append(name)
            print('FAIL', name, repr(error), flush=True)
        finally:
            for process in STARTED:  # a failed case may leave a CLI paused at a gate or on the clock
                if process.poll() is None:
                    try:
                        os.killpg(process.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    process.wait()
            STARTED.clear()
    if only:
        unknown = only - {f.__name__.replace('_', '-') for f in FIXTURES}
        failures.extend(f'unknown fixture {name}' for name in sorted(unknown))
        print(f'{checks} fixtures passed; {len(failures)} failed; coverage not checked')
        raise SystemExit(bool(failures))
    problems, table = coverage(shared_only)
    for problem in problems:
        failures.append(problem)
        print('FAIL coverage', problem, flush=True)
    print('\n| Route | Stream | Observed exits | Fixtures |\n| --- | --- | --- | --- |')
    for route, streams, exits, names in table:
        print(f'| `{route}` | {streams} | {exits} | {names} |')
    print(f'\n{checks} fixtures passed; {len(failures)} failed')
    raise SystemExit(bool(failures))


main()
