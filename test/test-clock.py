#!/usr/bin/env python3
"""The test-controlled clock and blocking gate readiness.

No case here reads the wall clock, sleeps, or bounds anything by elapsed real
time. Each case synchronizes on events only: a readiness line the CLI writes to
a FIFO (the gate's `<file>.ready`, or `<clock>.ready` when the CLI waits for the
clock), the clock file the test rewrites, and process exit. A regression that
stops the CLI from announcing makes the case fail when the process exits first;
one that leaves it blocked is ended by the test runner's job limit, not by a deadline
in the case.
"""
import contextlib
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import hashlib
import json
import os
import queue
import shutil
import signal
import tempfile
import threading

import jsonschema
from candidate import CLI, REFERENCE  # bin/git-locks, or LOCKS_TEST_CANDIDATE

BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
T = 1000  # a fixed epoch: nothing here depends on the host's clock
failures = []
checks = 0
started = []  # every CLI process of the current case, so a failed case cannot leave one paused
# A runner that started this file with SIGINT ignored would pass that to the CLI, which cannot
# then trap it; a handled disposition resets to the default in each child.
signal.signal(signal.SIGINT, signal.default_int_handler)


def lines(text):
    """Parse and validate JSON Lines; a line that does not parse fails with the whole text."""
    try:
        rows = [json.loads(line) for line in text.splitlines()]
    except json.JSONDecodeError as error:
        raise AssertionError(f'not JSON Lines ({error}): {text!r}') from None
    for row in rows:
        VALIDATOR.validate(row)
    return rows


def set_clock(clock, value):
    """Replace the clock file in one rename so the CLI never reads a partial write."""
    staged = clock.with_name(clock.name + '.next')
    staged.write_text(f'{value}\n')
    os.replace(staged, clock)


class Run:
    """A CLI process whose exit is an event, so a readiness read cannot outlive it."""

    def __init__(self, env, *args):
        self.process = subprocess.Popen([CLI, *args], env=env, text=True, stdin=subprocess.DEVNULL,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        started.append(self.process)
        self.events = queue.Queue()
        self.result = None
        threading.Thread(target=self._drain, daemon=True).start()

    def _drain(self):
        stdout, stderr = self.process.communicate()
        self.result = subprocess.CompletedProcess(self.process.args, self.process.returncode, stdout, stderr)
        self.events.put(('exit', None))

    def ready(self, fifo):
        """Block until the CLI writes one readiness line to fifo; fail if it exits first."""
        def read():
            with open(fifo, encoding='utf-8') as stream:
                self.events.put(('ready', stream.read()))
        threading.Thread(target=read, daemon=True).start()
        kind, line = self.events.get()
        assert kind == 'ready', f'exited {self.result.returncode} before writing {fifo.name}: {self.result.stderr!r}'
        return line

    def next(self, fifo):
        """Return ('ready', line) when the CLI writes one line to fifo, or ('exit', result) when it exits first."""
        def read():
            try:
                with open(fifo, encoding='utf-8') as stream:
                    self.events.put(('ready', stream.read()))
            except FileNotFoundError:  # the fixture removed the FIFO before this reader could open it
                pass
        # If the CLI exits first, a reader already in open() can stay blocked.
        threading.Thread(target=read, daemon=True).start()
        kind, line = self.events.get()
        return (kind, line) if kind == 'ready' else (kind, self.result)

    def finish(self):
        while self.result is None:
            self.events.get()
        return self.result


def run(env, *args):
    return Run(env, *args).finish()


def fixture(base):
    base.mkdir(parents=True, exist_ok=True)
    clock = base / 'clock'
    set_clock(clock, T)
    os.mkfifo(base / 'clock.ready')
    scratch = base / 'tmp'  # a signalled CLI can leave its temporary files here, never in the caller's TMPDIR
    scratch.mkdir()
    env = dict(BASE, GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_CLOCK=str(clock),
               TMPDIR=str(scratch))
    return env, clock


def hold(env, job='holder', path='x.md'):
    result = run(env, 'claim', '--job', job, '--holder', 'alice', '--ttl', '1000', path)
    assert result.returncode == 0, result
    return lines(result.stdout)[0]


def snapshots(trace):
    return sum(1 for line in trace.read_text().splitlines() if line.startswith('snapshot '))


def state(env):
    return subprocess.run(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'rev-parse', 'refs/locks/state'],
                          text=True, capture_output=True, check=True).stdout


def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-test-clock-') as tmp:
            body(Path(tmp))
        checks += 1
        print('PASS', label, flush=True)
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        failures.append(label)
        print('FAIL', label, repr(error), flush=True)
    finally:
        for process in started:  # a failed case may leave a CLI paused at a gate or on the clock
            if process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
        started.clear()


def fast_publication(base):
    env, _ = fixture(base)
    hold(env)
    root = state(env).strip()
    transaction = f'start\nupdate refs/locks/state {root} {root}\nprepare\ncommit\n'
    script = r'''
source lib/040-the-store.sh
source lib/060-the-transition-plan.sh
STORE="${GIT_LOCKS_STORE}"
PUBLISH_SCRATCH="$1"
test_clock_enabled() { return 0; }
clock_file_v() { printf -v "$1" '%s' 1000; }
# Simulate observing the child alive once and exited on the next check.
# The helper still waits for the actual Git process and captures its output.
kill() {
  if [[ "$1" == -0 ]]; then
    [[ -z "${checked:-}" ]] || return 1
    checked=1
    return 0
  fi
  builtin kill "$@"
}
sleep() { printf '%s\n' 'forked a publication poll' > "${POLL_MARKER}"; }
publish_within_budget "$2" || exit "$?"
printf '%s\n' "${TRANSACT_ERR}"
'''
    marker = base / 'forked-poll'
    result = subprocess.run(['bash', '-c', script, 'publication-fixture', str(base / 'publication'),
                             transaction], cwd=ROOT, env=dict(env, POLL_MARKER=str(marker)),
                            text=True, capture_output=True, check=False)
    assert result.returncode == 0 and not result.stderr, result
    assert result.stdout.splitlines() == ['start: ok', 'prepare: ok', 'commit: ok'], result
    assert state(env).strip() == root
    assert not marker.exists(), 'a successful publication forked a fixed poll'


case('a fast successful publication does not fork a poll', fast_publication)


def lease_time(base):
    env, clock = fixture(base)
    record = hold(env)
    assert record['claimed'] == T and record['expires'] == T + 1000, record
    set_clock(clock, T + 1000)
    assert run(env, 'check', 'x.md').returncode == 0, 'the lease clock did not follow the clock file'


case('every read of the current time uses the clock file', lease_time)


def wait_deadline(base):
    env, clock = fixture(base)
    hold(env)
    trace = base / 'trace'
    marker = base / 'ran'
    waiter = Run(dict(env, GIT_LOCKS_TRACE=str(trace)), 'with', '--job', 'waiter', '--holder', 'bob', '--ttl', '5',
                 '--wait', '10', 'x.md', '--', 'touch', str(marker))
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n', 'the first retry must wait for one clock second'
    set_clock(clock, T + 11)  # past the deadline, and past ten retry intervals at once
    result = waiter.finish()
    assert result.returncode == 1 and not result.stdout, result
    assert lines(result.stderr)[-1]['event'] == 'refused', result.stderr
    assert not marker.exists(), 'the command ran without admission'
    # The sample at the end of the pause reads T+11, past the deadline T+10, so no pass starts after it.
    assert snapshots(trace) == 1, f'expected one attempt at T and none at T+11, got {snapshots(trace)} reads'


case('with --wait 10 refuses on its deadline once the clock passes T+10', wait_deadline)


def retry_interval(base):
    env, clock = fixture(base)
    trace = base / 'trace'
    traced = dict(env, GIT_LOCKS_TRACE=str(trace))
    result = run(traced, 'with', '--job', 'baseline', '--holder', 'bob', '--ttl', '5', 'y.md', '--', 'true')
    assert result.returncode == 0, result
    admitted = snapshots(trace)
    trace.unlink()
    hold(env)
    waiter = Run(traced, 'with', '--job', 'waiter', '--holder', 'bob', '--ttl', '5', '--wait', '10', 'x.md', '--', 'true')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    set_clock(clock, T + 1)
    assert waiter.ready(base / 'clock.ready') == f'{T + 2}\n', 'one interval must allow exactly one retry'
    released = run(env, 'release', '--job', 'holder')
    assert released.returncode == 0, released
    set_clock(clock, T + 2)
    result = waiter.finish()
    assert result.returncode == 0, result
    rows = lines(result.stderr)
    assert rows[0]['claimed'] == T + 2 and rows[0]['expires'] == T + 7, rows
    assert snapshots(trace) == admitted + 2, f'expected two refused attempts, got {snapshots(trace) - admitted}'


case('each clock second of a with --wait allows exactly one retry', retry_interval)


def backwards(base, command):
    env, clock = fixture(base)
    if command == 'with':
        hold(env)
        args = ('with', '--job', 'waiter', '--holder', 'bob', '--wait', '10', 'x.md', '--', 'true')
        free = ('release', '--job', 'holder')
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        assert run(env, 'sem', 'acquire', 's', '--job', 'holder', '--holder', 'alice', '--ttl', '1000').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'waiter', '--holder', 'bob', '--wait', '10')
        free = ('sem', 'release', 's', '--job', 'holder')
    waiter = Run(env, *args)
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    assert run(env, *free).returncode == 0  # the next attempt would be admitted: the step back must stop it first
    before = state(env)
    set_clock(clock, T - 1)
    result = waiter.finish()
    assert result.returncode == 2 and not result.stdout, result
    row = lines(result.stderr)[-1]
    assert row['reason'] == 'clock' and row['detail'] == 'test clock moved backwards while waiting', row
    assert state(env) == before, 'the waiter published after the clock moved backwards'


for command in ('with', 'sem'):
    case(f'a test clock moved backwards during a {command} wait is a clock error before the next attempt',
         lambda base, c=command: backwards(base, c))


def unreadable_during_wait(base):
    env, clock = fixture(base)
    hold(env)
    waiter = Run(env, 'with', '--job', 'waiter', '--holder', 'bob', '--wait', '10', 'x.md', '--', 'true')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    set_clock(clock, 'soon')
    result = waiter.finish()
    assert result.returncode == 2, result
    row = lines(result.stderr)[-1]
    assert row['reason'] == 'clock' and 'GIT_LOCKS_CLOCK' in row['detail'], row


case('a clock file that stops holding an epoch during a wait exits 2', unreadable_during_wait)


def signalled(base, number, status):
    env, _ = fixture(base)
    hold(env)
    before = state(env)
    marker = base / 'ran'
    waiter = Run(env, 'with', '--job', 'waiter', '--holder', 'bob', '--wait', '10', 'x.md', '--', 'touch', str(marker))
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    os.kill(waiter.process.pid, number)  # the wrapper is now waiting on the clock, which never moves
    result = waiter.finish()
    assert result.returncode == status and not result.stdout, result
    assert state(env) == before, 'the interrupted waiter published'
    assert not marker.exists(), 'the command ran without admission'
    assert run(env, 'show', '--job', 'waiter').returncode == 1, 'the waiter holds a reservation'


case('INT ends a with waiting on the test clock with 130 and nothing published',
     lambda base: signalled(base, signal.SIGINT, 130))
case('TERM ends a with waiting on the test clock with 143 and nothing published',
     lambda base: signalled(base, signal.SIGTERM, 143))


def sem_terminated(base):
    env, _ = fixture(base)
    assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
    assert run(env, 'sem', 'acquire', 's', '--job', 'holder', '--holder', 'alice', '--ttl', '1000').returncode == 0
    before = state(env)
    waiter = Run(env, 'sem', 'acquire', 's', '--job', 'waiter', '--holder', 'bob', '--wait', '10')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    os.kill(waiter.process.pid, signal.SIGTERM)  # sem acquire installs no handler: the default action ends it
    result = waiter.finish()
    assert result.returncode == -signal.SIGTERM and not result.stdout, result
    assert state(env) == before, 'the terminated waiter published'


case('TERM ends a sem acquire --wait waiting on the test clock with nothing published', sem_terminated)


def semaphore_wait(base):
    env, clock = fixture(base)
    assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
    held = run(env, 'sem', 'acquire', 's', '--job', 'a', '--holder', 'alice', '--ttl', '1000')
    assert held.returncode == 0, held
    waiter = Run(env, 'sem', 'acquire', 's', '--job', 'b', '--holder', 'bob', '--wait', '5')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    set_clock(clock, T + 6)
    result = waiter.finish()
    assert result.returncode == 1 and not result.stdout, result
    assert lines(result.stderr)[-1]['event'] == 'refused', result.stderr


case('sem acquire --wait refuses on its deadline once the clock passes it', semaphore_wait)


def fifo_gate(base, name):
    env, _ = fixture(base)
    hold(env, 'other', 'other.md')
    gate = base / 'gate'
    os.mkfifo(base / 'gate.ready')
    paused = Run(dict(env, **{name: str(gate)}), 'claim', '--job', 'gated', '--holder', 'bob', 'gated.md')
    assert paused.ready(base / 'gate.ready') == 'ready\n', 'the gate must write one readiness line'
    assert (base / 'gate.ready').is_fifo(), 'the gate replaced the FIFO'
    # A FIFO gate has no real-time cap, so the claim stays paused however long this check takes.
    assert run(env, 'check', 'gated.md').returncode == 0, 'the paused claim published before its gate opened'
    gate.touch()
    result = paused.finish()
    assert result.returncode == 0, result
    assert lines(result.stdout)[0]['job'] == 'gated'
    assert run(env, 'check', 'gated.md').returncode == 1


for hook in ('GIT_LOCKS_PAUSE_BEFORE_COMMIT', 'GIT_LOCKS_PAUSE_AFTER_READ'):
    case(f'{hook} writes one readiness line to a FIFO and waits for the gate',
         lambda base, h=hook: fifo_gate(base, h))


# Stands in for sleep(1) on the CLI's PATH: each pause passes at once and is counted, and the
# 1000th is announced on a FIFO. The gate's real-time cap is a count of pauses, so this shows it
# without any wall clock.
FAKE_SLEEP = '''#!/usr/bin/env bash
count=0
[[ ! -s "${FAKE_SLEEP_COUNT}" ]] || read -r count <"${FAKE_SLEEP_COUNT}"
count=$((count + 1))
printf '%s\\n' "${count}" >"${FAKE_SLEEP_COUNT}"
((count != 1000)) || printf 'spun\\n' >"${FAKE_SLEEP_SPUN}"
'''


def instant_pauses(base, env):
    shim = base / 'shim'
    shim.mkdir()
    (shim / 'sleep').write_text(FAKE_SLEEP)
    (shim / 'sleep').chmod(0o755)
    return dict(env, PATH=f'{shim}{os.pathsep}{env["PATH"]}', FAKE_SLEEP_COUNT=str(base / 'pauses'),
                FAKE_SLEEP_SPUN=str(base / 'spun'))


def gate_cap(base, fifo):
    env, _ = fixture(base)
    hold(env, 'other', 'other.md')
    gate = base / 'gate'
    os.mkfifo(base / 'spun')
    if fifo:
        os.mkfifo(base / 'gate.ready')
    paused = Run(dict(instant_pauses(base, env), GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate)),
                 'claim', '--job', 'gated', '--holder', 'bob', 'gated.md')
    if not fifo:  # the marker-file gate gives up after 600 pauses and publishes without its release
        result = paused.finish()
        assert result.returncode == 0, result
        assert (base / 'pauses').read_text() == '600\n', (base / 'pauses').read_text()
        return
    assert paused.ready(base / 'gate.ready') == 'ready\n'
    assert paused.ready(base / 'spun') == 'spun\n', 'the FIFO gate gave up waiting for its release'
    assert run(env, 'check', 'gated.md').returncode == 0, 'the paused claim published before its gate opened'
    gate.touch()
    result = paused.finish()
    assert result.returncode == 0, result
    assert run(env, 'check', 'gated.md').returncode == 1


case('a FIFO gate waits for its release past any real-time cap', lambda base: gate_cap(base, True))
case('a marker-file gate still gives up after 600 pauses', lambda base: gate_cap(base, False))


def refused(base, env, *needles):
    result = run(env, 'list')
    assert result.returncode == 2 and not result.stdout, result
    rows = lines(result.stderr)
    assert len(rows) == 1 and rows[0]['event'] == 'error', rows
    for needle in needles:
        assert needle in rows[0]['detail'], rows
    assert not (base / 'store.git').exists(), 'a refused clock reached store discovery'


def without_opt_in(base):
    for selector in (None, '', '0'):
        env, _ = fixture(base / f'selector-{selector}')
        if selector is None:
            del env['GIT_LOCKS_TEST_HOOKS']
        else:
            env['GIT_LOCKS_TEST_HOOKS'] = selector
        refused(base / f'selector-{selector}', env, 'GIT_LOCKS_TEST_HOOKS=1')


case('GIT_LOCKS_CLOCK without GIT_LOCKS_TEST_HOOKS=1 exits 2', without_opt_in)


def unreadable(base):
    env, clock = fixture(base)
    clock.unlink()
    refused(base, env, 'GIT_LOCKS_CLOCK')
    clock.mkdir()
    refused(base, env, 'GIT_LOCKS_CLOCK')
    clock.rmdir()
    refused(base, dict(env, GIT_LOCKS_CLOCK=''), 'GIT_LOCKS_CLOCK')


case('an unreadable clock file exits 2 naming GIT_LOCKS_CLOCK', unreadable)


def non_decimal(base):
    env, clock = fixture(base)
    for text in ('', '\n', 'soon\n', '-1\n', '+5\n', '1.5\n', ' 5\n', '12\n13\n', '9223372036854775808\n',
                 '1234\x00garbage\n', '5\x00', '1000\n\n'):
        clock.write_text(text)
        refused(base, env, 'GIT_LOCKS_CLOCK')


case('a non-decimal clock file exits 2 naming GIT_LOCKS_CLOCK', non_decimal)


def exclusive(base):
    env, _ = fixture(base)
    refused(base, dict(env, GIT_LOCKS_NOW=str(T)), 'GIT_LOCKS_CLOCK', 'GIT_LOCKS_NOW')


case('GIT_LOCKS_CLOCK and GIT_LOCKS_NOW together exit 2', exclusive)


# Stands in for Git on the CLI's PATH. Handshake mode gates each publication
# before real Git runs. Admission mode stalls a selected read, hash or tree
# operation. The remaining modes stall the first publication before Git,
# after real Git commits, or after closing the completion descriptor.
# Tests can also install a competitor's lock while a publication is stalled.
STUB_GIT = """#!/usr/bin/env bash
stall_git() {
  if [[ -n "${STUB_LAUNCH_EPOCH:-}" ]]; then
    printf '%s\\n' "$$" >"${STUB_DIR}/stall.pid"
    printf '%s\\n' "${STUB_LAUNCH_EPOCH}" >"${GIT_LOCKS_CLOCK}.next"
    mv "${GIT_LOCKS_CLOCK}.next" "${GIT_LOCKS_CLOCK}"
  else
    printf '%s\\n' "$1" >"${STUB_DIR}/stall.ready"
  fi
  : <"${STUB_DIR}/never" # a FIFO that no writer opens: only a signal ends this wait
}
if [[ "${STUB_MODE}" == wrapper-read ]]; then
  if [[ " $* " == *' update-ref --no-deref --stdin'* ]]; then
    "${STUB_REAL_GIT}" "$@" || exit
    : >"${STUB_DIR}/published"
    exit 0
  fi
  if [[ "${STUB_WRAPPER_READ}" == 'hash-object --no-filters --stdin-paths' &&
        " $* " == *' for-each-ref '* && -e "${STUB_PHASE_MARKER}" && ! -e "${STUB_DIR}/new-path" ]]; then
    : >"${STUB_DIR}/new-path"
    printf 'waiting for concurrent path\\n' >"${STUB_DIR}/publish.ready"
    read -r _ <"${STUB_DIR}/publish.go"
  fi
  if [[ " $* " == *" ${STUB_WRAPPER_READ} "* && -e "${STUB_PHASE_MARKER}" && ! -e "${STUB_DIR}/stalled" ]]; then
    : >"${STUB_DIR}/stalled"
    stall_git "$$"
  fi
elif [[ "${STUB_MODE}" == admission ]]; then
  if [[ " $* " == *" ${STUB_ADMISSION_CALL} "* ]]; then
    if [[ "${STUB_SKIP_FIRST}" == 1 && ! -e "${STUB_DIR}/first-read" ]]; then
      : >"${STUB_DIR}/first-read"
    else
      stall_git "$$"
    fi
  fi
elif [[ " $* " == *' update-ref --no-deref --stdin'* ]]; then
  case "${STUB_MODE}" in
    handshake)
      printf 'publishing\\n' >"${STUB_DIR}/publish.ready"
      read -r _ <"${STUB_DIR}/publish.go"
      ;;
    lost-status)
      "${STUB_REAL_GIT}" "$@"
      exit 255 # what Bash's wait reports when it has lost the status
      ;;
    *)
      if [[ ! -e "${STUB_DIR}/stalled" ]]; then
        : >"${STUB_DIR}/stalled"
        if [[ "${STUB_MODE}" == after* ]]; then
          "${STUB_REAL_GIT}" "$@" || exit
        fi
        if [[ "${STUB_MODE}" == close-completion ]]; then
          exec 3>&-
        fi
        stall_git stalled
      fi
      ;;
  esac
fi
exec "${STUB_REAL_GIT}" "$@"
"""


def stub_git(base, env, mode):
    shim = base / 'shim'
    shim.mkdir()
    (shim / 'git').write_text(STUB_GIT)
    (shim / 'git').chmod(0o755)
    for fifo in ('publish.ready', 'publish.go', 'stall.ready', 'never'):
        os.mkfifo(base / fifo)
    return dict(env, PATH=f'{shim}{os.pathsep}{env["PATH"]}', STUB_DIR=str(base), STUB_MODE=mode,
                STUB_REAL_GIT=shutil.which('git'))


def proceed(base):
    """Let a publication paused by the handshake stub run."""
    with open(base / 'publish.go', 'w', encoding='utf-8') as stream:
        stream.write('go\n')


def deadline_inside_pass(base, command):
    """A pass after the first replans after a lost root comparison only while the deadline has not passed."""
    env, clock = fixture(base)
    if command == 'with':
        hold(env)
        args = ('with', '--job', 'waiter', '--holder', 'bob', '--wait', '1', 'x.md', '--', 'touch', str(base / 'ran'))
        free = ('release', '--job', 'holder')
        competitor = ('claim', '--job', 'other', '--holder', 'carol', 'other.md')
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        assert run(env, 'sem', 'acquire', 's', '--job', 'holder', '--holder', 'alice', '--ttl', '1000').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'waiter', '--holder', 'bob', '--wait', '1')
        free = ('sem', 'release', 's', '--job', 'holder')
        competitor = ('sem', 'create', 'other', '--capacity', '1')
    trace = base / 'trace'
    waiter = Run(dict(stub_git(base, env, 'handshake'), GIT_LOCKS_TRACE=str(trace)), *args)
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n', 'the first pass must be refused and wait one second'
    assert run(env, *free).returncode == 0
    set_clock(clock, T + 1)  # the deadline second itself: one more pass may start
    assert waiter.ready(base / 'publish.ready') == 'publishing\n', 'the pass in the deadline second must publish'
    assert run(env, *competitor).returncode == 0  # the waiter's publication now loses the root comparison
    set_clock(clock, T + 2)  # past the deadline before the replan's clock sample
    proceed(base)
    kind, result = waiter.next(base / 'publish.ready')
    assert kind == 'exit', 'the waiter replanned after its deadline had passed'
    assert result.returncode == 1 and not result.stdout, result
    row = lines(result.stderr)[-1]
    assert row['event'] == 'refused', result.stderr
    # The refusal last observed is the T+1 pass's held resource, not the lost comparison of its replan.
    if command == 'with':
        assert row.get('path') == 'x.md' and 'reason' not in row, f'expected the held path, not {row}'
    else:
        assert row.get('reason') == 'capacity', f'expected the full semaphore, not {row}'
    # sem acquire, like every subcommand but with, reads one snapshot before admission starts.
    expected = 2 if command == 'with' else 3
    assert snapshots(trace) == expected, f'expected the pass at T and the pass at T+1, got {snapshots(trace)} reads'
    assert not (base / 'ran').exists(), 'the command ran without admission'
    assert run(env, 'show', '--job', 'waiter').returncode == 1, 'the waiter holds a reservation'


for command in ('with', 'sem'):
    case(f'a {command} pass after the first does not replan past its deadline',
         lambda base, c=command: deadline_inside_pass(base, c))


def first_pass_attempts(base, command):
    """--wait 0 keeps one whole pass: 200 publication attempts, each after a lost root comparison."""
    env, _ = fixture(base)
    store = env['GIT_LOCKS_STORE']
    if command == 'with':
        args = ('with', '--job', 'waiter', '--holder', 'bob', 'x.md', '--', 'touch', str(base / 'ran'))
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'waiter', '--holder', 'bob')
    assert run(env, 'claim', '--job', 'other', '--holder', 'carol', 'other.md').returncode == 0
    roots = [state(env).strip()]
    assert run(env, 'release', '--job', 'other').returncode == 0
    roots.append(state(env).strip())  # the current root; the first move goes back to roots[0]
    assert run(env, 'claim', '--job', 'last', '--holder', 'carol', 'last.md').returncode == 0
    final_root = state(env).strip()
    assert final_root not in roots
    assert run(env, 'release', '--job', 'last').returncode == 0
    assert state(env).strip() == roots[1]
    trace = base / 'trace'
    waiter = Run(dict(stub_git(base, env, 'handshake'), GIT_LOCKS_TRACE=str(trace)), *args)
    attempts = 0
    while True:
        kind, result = waiter.next(base / 'publish.ready')
        if kind == 'exit':
            break
        attempts += 1
        # Move the root before each comparison. Use a distinct final root so
        # restoring either of the earlier roots cannot pass the exit check.
        competitor_root = final_root if attempts == 200 else roots[(attempts - 1) % 2]
        subprocess.run(['git', '--git-dir=' + store, 'update-ref', 'refs/locks/state', competitor_root],
                       check=True)
        proceed(base)
    assert attempts == 200, f'expected 200 publication attempts in the first pass, got {attempts}'
    # Each attempt plans on a fresh snapshot (sem acquire also reads one before its pass).
    assert snapshots(trace) >= 200, f'expected a snapshot read per attempt, got {snapshots(trace)}'
    assert result.returncode == 1 and not result.stdout, result
    row = lines(result.stderr)[-1]
    assert row['event'] == 'refused' and row['reason'] == 'transaction', result.stderr
    assert state(env).strip() == final_root, 'the refused waiter changed the last competitor root'
    assert not (base / 'ran').exists(), 'the command ran without admission'


for command in ('with', 'sem'):
    case(f'--wait 0 {command} makes 200 publication attempts in its one pass',
         lambda base, c=command: first_pass_attempts(base, c))


def lost_status(base, command):
    """Bash can lose the status of a publication it already reaped; Git's own receipt says it committed."""
    env, _ = fixture(base)
    if command == 'with':
        args = ('with', '--job', 'w', '--holder', 'bob', 'x.md', '--', 'touch', str(base / 'ran'))
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'w', '--holder', 'bob')
    result = Run(stub_git(base, env, 'lost-status'), *args).finish()
    assert result.returncode == 0, result
    if command == 'with':
        assert (base / 'ran').exists() and run(env, 'show', '--job', 'w').returncode == 1, result
    else:
        assert json.loads(run(env, 'sem', 'show', 's').stdout)['slots'][0]['job'] == 'w', result


if CLI == REFERENCE:  # the Rust preview reads its child's status itself, so 255 there is Git's own
    for command in ('with', 'sem'):
        case(f'a {command} publication that Git committed succeeds when Bash loses its exit status',
             lambda base, c=command: lost_status(base, c))


BUDGET_DETAIL = ('could not publish the state root: the Git call exceeded its 10-second budget and was terminated; '
                 'whether it published is unknown')


def stalled_publication(base, command, mode, wait=(), advance_on_launch=False):
    """A publication that outlives the 10-second Git budget on the test clock is terminated and reported."""
    env, clock = fixture(base)
    store = Path(env['GIT_LOCKS_STORE'])
    if command == 'with':
        hold(env, 'other', 'other.md')
        args = ('with', '--job', 'w', '--holder', 'bob', *wait, 'x.md', '--', 'touch', str(base / 'ran'))
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'w', '--holder', 'bob', *wait)
    before = state(env)
    shim = stub_git(base, env, mode)
    if advance_on_launch:
        shim['STUB_LAUNCH_EPOCH'] = str(T + 10)
    waiter = Run(shim, *args)
    if not advance_on_launch:
        assert waiter.ready(base / 'stall.ready') == 'stalled\n'
    lock = store / 'refs/locks/state.lock'
    if mode == 'competitor':
        lock.write_text('another publisher\n')  # a competitor's ref lock, which cleanup must never remove
    if not advance_on_launch:
        set_clock(clock, T + 10)  # the Git budget is 10 seconds on the waiting clock
    result = waiter.finish()
    if advance_on_launch:
        assert clock.read_text() == f'{T + 10}\n'
    assert result.returncode == 2 and not result.stdout, result
    rows = lines(result.stderr)
    errors = [row for row in rows if row['event'] == 'error']
    assert len(errors) == 1 and errors[0]['reason'] == 'store-write', rows
    if command == 'sem':
        prefix = f'{BUDGET_DETAIL}; attempted acquisition ID: '
        assert errors[0]['detail'].startswith(prefix), errors[0]
        acquisition = errors[0]['detail'][len(prefix):]
        assert acquisition, errors[0]
    else:
        assert errors[0]['detail'] == BUDGET_DETAIL, errors[0]
    assert not any(row['event'] in ('claimed', 'acquired') for row in rows), rows
    assert not (base / 'ran').exists(), 'the command ran after an uncertain publication'
    if mode == 'after' and command == 'with':
        # The terminated call had committed: cleanup releases this invocation's members by its identity.
        assert [row['event'] for row in rows] == ['error', 'released'] and rows[1]['job'] == 'w', rows
        # Release restores the tree the waiter found, so the root returns to its value before admission.
        assert state(env) == before, 'cleanup changed more than this invocation published'
        assert run(env, 'show', '--job', 'w').returncode == 1, 'the uncertain admission was not released'
        assert run(env, 'show', '--job', 'other').returncode == 0, 'cleanup released another job'
    elif mode == 'after':
        assert state(env) != before
        slot = json.loads(run(env, 'sem', 'show', 's').stdout)['slots'][0]
        assert slot['job'] == 'w' and slot['acquisition'] == acquisition, slot
        release = run(env, 'sem', 'release', 's', '--job', 'w', '--acquisition', acquisition)
        assert release.returncode == 0 and lines(release.stdout)[0]['event'] == 'released', release
        assert json.loads(run(env, 'sem', 'show', 's').stdout)['slots'] == []
    else:
        assert [row['event'] for row in rows] == ['error'], rows
        assert state(env) == before, 'a publication that never ran changed the root'
    if mode == 'competitor':
        assert lock.read_text() == 'another publisher\n', "cleanup removed a competitor's ref lock"


for command, mode in (('with', 'before'), ('with', 'after'), ('with', 'competitor'), ('sem', 'before'),
                      ('sem', 'after')):
    case(f'a {command} publication stalled {mode} its Git call ends at the 10-second budget with exit 2',
         lambda base, c=command, m=mode: stalled_publication(base, c, m))

# A wait does not extend the budget: the first pass's stalled publication ends at its 10 seconds, within
# the decision's bound of the first pass or D + 1, plus one attempt (#14).
case('a sem acquire --wait 2 whose every publication stalls ends at the 10-second budget with exit 2',
     lambda base: stalled_publication(base, 'sem', 'before', ('--wait', '2')))


# The shim advances the clock immediately after launch. The timeout may
# kill it before it can announce readiness, so the clock update is the witness.
case('a stalled publication times out when Git advances the clock at launch',
     lambda base: stalled_publication(base, 'with', 'before', advance_on_launch=True))

case('a stalled publication keeps its budget after closing the completion descriptor',
     lambda base: stalled_publication(base, 'with', 'close-completion'))


def stalled_wrapper_read(base, phase, operation="for-each-ref"):
    env, clock = fixture(base)
    marker = base / 'ran'
    armed = base / 'published' if phase == 'verification' else marker
    shim = dict(stub_git(base, env, 'wrapper-read'), STUB_PHASE_MARKER=str(armed), STUB_WRAPPER_READ=operation)
    waiter = Run(shim, 'with', '--job', 'w', '--holder', 'bob', 'x.md', '--', 'touch', str(marker))
    path_hash = operation == 'hash-object --no-filters --stdin-paths'
    if path_hash:
        assert waiter.ready(base / 'publish.ready').strip() == 'waiting for concurrent path'
        hold(env, 'independent', 'other.md')
        proceed(base)
    pid = waiter.ready(base / 'stall.ready').strip()
    assert pid.isdecimal(), pid
    # Keep writable references to the Git capture open across wrapper exit.
    # Only retain regular files. A pipe is already a failed isolation check.
    with contextlib.ExitStack() as held:
        captured = []
        descriptors = (0, 1, 2) if operation == 'cat-file --batch' or path_hash else (1, 2)
        if Path(CLI) == ROOT / 'bin/git-locks':
            for fd in descriptors:
                path = Path(f'/proc/{pid}/fd/{fd}')
                if path.is_file():
                    captured.append(held.enter_context(path.open('rb' if fd == 0 else 'ab')))
        else:
            # Keep a writer outside Git's process group until the Rust wrapper
            # returns. Group termination alone cannot produce stderr EOF.
            held.enter_context(Path(f'/proc/{pid}/fd/2').open('wb', buffering=0))
        set_clock(clock, T + 10)
        result = waiter.finish()
        if Path(CLI) == ROOT / 'bin/git-locks':
            assert len(captured) == len(descriptors) and all(not stream.closed for stream in captured), captured
    assert result.returncode == 125 and not result.stdout, result
    rows = lines(result.stderr)
    assert any(row.get('reason') == 'store-read' and '10-second budget' in row['detail'] for row in rows), rows
    failures = [row for row in rows if row['event'] == 'with-failed']
    assert len(failures) == 1 and failures[0]['reason'] == phase, rows
    assert failures[0]['command_status'] == (None if phase == 'verification' else 0), failures
    if phase == 'verification':
        assert run(env, 'show', '--job', 'w').returncode == 1, 'verification failure leaked the reservation'
    assert marker.exists() == (phase == 'cleanup')
    assert not Path(f'/proc/{pid}').exists(), 'stalled Git child was not reaped'

    if path_hash:
        scratch = Path(env['TMPDIR'])
        for prefix in ('git-locks-hashes.', 'git-locks-read.', 'git-locks-batch.'):
            assert not list(scratch.glob(prefix + '*')), list(scratch.iterdir())


for phase in ('verification', 'cleanup'):
    case(f'with bounds snapshot reads during {phase}', lambda base, target=phase: stalled_wrapper_read(base, target))

    if Path(CLI) == ROOT / 'bin/git-locks':
        case(f'with bounds batch input and output during {phase}',
             lambda base, target=phase: stalled_wrapper_read(base, target, 'cat-file --batch'))
        case(f'with bounds uncached path hashing during {phase}',
             lambda base, target=phase: stalled_wrapper_read(base, target, 'hash-object --no-filters --stdin-paths'))


def large_snapshot_batch(base):
    # More than a MiB of distinct IDs, with duplicates and reversed order.
    # The stand-in for cat-file only inspects the transport and reads its bytes.
    ordered = [f'{i:040x}\n' for i in range(32768)]
    inputs = base / 'batch-input'
    inputs.write_text(''.join(reversed(ordered)) + ordered[0])
    script = """
set -uo pipefail
source lib/050-the-snapshot.sh
GIT_ADMISSION_BUDGET=1
g() { [[ "$*" == "cat-file --batch" && -f /dev/stdin ]] || return 1; sha256sum; }
mapfile -t oids < "$1"
snapshot_batch "${oids[@]}"
"""
    observed = subprocess.run(['bash', '-c', script, 'batch', str(inputs)], cwd=ROOT,
                              capture_output=True, text=True, check=False)
    expected = hashlib.sha256(''.join(ordered).encode()).hexdigest()
    assert observed.returncode == 0 and observed.stdout.split()[0] == expected, observed


def failed_hash_input(base):
    scratch = base / 'hash-scratch'
    (scratch / 'names').mkdir(parents=True)
    called = base / 'git-called'
    script = r"""
set -uo pipefail
source lib/005-utf8.sh
source lib/010-json.sh
source lib/020-errors.sh
source lib/035-path-hashes.sh
source lib/050-the-snapshot.sh
declare -A PATH_HASH=()
GIT_ADMISSION_BUDGET=1
scratch="$1" called="$2"
mktemp() { printf '%s\n' "${scratch}"; }
g() { touch "${called}"; }
hash_paths 'owned.md'
"""
    result = subprocess.run(['bash', '-c', script, 'hash-input', str(scratch), str(called)],
                            cwd=ROOT, capture_output=True, text=True, check=False)
    assert result.returncode == 2 and not result.stdout, result
    row, = lines(result.stderr)
    assert row['event'] == 'error' and row['reason'] == 'store-read', row
    assert row['detail'].startswith('cannot prepare path-hashing input:'), row
    assert not scratch.exists() and not called.exists()


if Path(CLI) == ROOT / 'bin/git-locks':
    case('bounded batch input stages the complete sorted unique object list', large_snapshot_batch)
    case('hash input staging failure emits one structured error before Git', failed_hash_input)


def stalled_admission_git(base, command, git_call, reason, skip_first, advance_on_launch=False):
    env, clock = fixture(base)
    hold(env, 'other', 'other.md')
    if command == 'with':
        args = ('with', '--job', 'w', '--holder', 'bob', 'x.md', '--', 'touch', str(base / 'ran'))
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'w', '--holder', 'bob')
    before = state(env)
    shim = dict(stub_git(base, env, 'admission'), STUB_ADMISSION_CALL=git_call, STUB_SKIP_FIRST=str(int(skip_first)))
    if advance_on_launch:
        shim['STUB_LAUNCH_EPOCH'] = str(T + 10)
    waiter = Run(shim, *args)
    if not advance_on_launch:
        pid = waiter.ready(base / 'stall.ready').strip()
        set_clock(clock, T + 10)
    result = waiter.finish()
    if advance_on_launch:
        assert clock.read_text() == f'{T + 10}\n'
        pid = (base / 'stall.pid').read_text().strip()
    assert pid.isdecimal(), pid
    assert result.returncode == 2 and not result.stdout, result
    rows = lines(result.stderr)
    assert len(rows) == 1 and rows[0]['event'] == 'error' and rows[0]['reason'] == reason, rows
    assert 'exceeded its 10-second budget and was terminated' in rows[0]['detail'], rows
    assert 'whether it published is unknown' not in rows[0]['detail'], rows
    assert not Path(f'/proc/{pid}').exists(), 'the stalled Git process was not reaped'
    assert state(env) == before, 'the stalled call changed the state root'
    assert not (base / 'ran').exists(), 'the command ran without admission'


for command, git_call, reason, skip_first in (
    ('with', 'ls-tree', 'store-read', False),
    ('with', 'cat-file --batch', 'store-read', False),
    ('with', 'hash-object --stdin', 'store-read', False),
    ('with', 'hash-object -w', 'store-write', False),
    ('with', 'read-tree', 'store-write', False),
    ('with', 'update-index', 'store-write', False),
    ('with', 'write-tree', 'store-write', False),
    ('sem', 'ls-tree', 'store-read', False),
    ('sem', 'ls-tree', 'store-read', True),
    ('sem', 'hash-object -w', 'store-write', False),
):
    phase = 'after preflight' if skip_first else 'on the first call'
    case(f'{command} bounds stalled {git_call} {phase}',
         lambda base, c=command, g=git_call, r=reason, s=skip_first: stalled_admission_git(base, c, g, r, s))


case('a stalled admission read times out when Git advances the clock at launch',
     lambda base: stalled_admission_git(base, 'with', 'ls-tree', 'store-read', False, advance_on_launch=True))


def uncertain_cleanup_blocked(base):
    """The terminated call committed, then a competitor holds the ref lock: cleanup fails and leaves the lock."""
    env, clock = fixture(base)
    store = Path(env['GIT_LOCKS_STORE'])
    hold(env, 'other', 'other.md')
    args = ('with', '--job', 'w', '--holder', 'bob', 'x.md', '--', 'touch', str(base / 'ran'))
    waiter = Run(stub_git(base, env, 'after-competitor'), *args)
    assert waiter.ready(base / 'stall.ready') == 'stalled\n'
    lock = store / 'refs/locks/state.lock'
    lock.write_text('another publisher\n')  # a competitor's ref lock, which cleanup must never remove
    set_clock(clock, T + 10)
    result = waiter.finish()
    assert result.returncode == 125 and not result.stdout, result
    rows = lines(result.stderr)
    assert [row['event'] for row in rows] == ['error', 'error', 'with-failed'], rows
    assert rows[0]['reason'] == 'store-write' and rows[0]['detail'] == BUDGET_DETAIL, rows[0]
    assert rows[1]['reason'] == 'store-write' and 'state.lock' in rows[1]['detail'], rows[1]
    assert rows[2]['reason'] == 'cleanup' and rows[2]['job'] == 'w' and rows[2]['command_status'] is None, rows[2]
    assert lock.read_text() == 'another publisher\n', "cleanup removed a competitor's ref lock"
    assert not (base / 'ran').exists(), 'the command ran after an uncertain publication'
    lock.unlink()  # the competitor finishes; the committed admission is still there for its TTL
    assert run(env, 'show', '--job', 'w').returncode == 0, 'the committed admission vanished without a release'


case('a with whose stalled publication committed fails cleanup against a competitor ref lock with exit 125',
     uncertain_cleanup_blocked)

print(f'Test clock: {checks} passed; {len(failures)} failed', flush=True)
raise SystemExit(bool(failures))
