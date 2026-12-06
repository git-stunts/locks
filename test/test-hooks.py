#!/usr/bin/env python3
"""Ambient instrumentation cannot change production authority or write files.

No case reads the wall clock, sleeps, or bounds anything by elapsed real time: a gate's
readiness is a line the CLI writes to a FIFO, and every other wait is for process exit.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import queue
import signal
import tempfile
import threading

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
# A fixed epoch far beyond any host clock: a reservation the host's clock made is live now, expired then.
FUTURE = 2**62
failures = []
checks = 0
started = []  # every CLI process of the current case, so a failed case cannot leave one paused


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
                self.events.put(('ready', stream.readline()))
        threading.Thread(target=read, daemon=True).start()
        kind, line = self.events.get()
        assert kind == 'ready', f'exited {self.result.returncode} before writing {fifo.name}: {self.result.stderr!r}'
        return line

    def finish(self):
        while self.events.get()[0] != 'exit':
            pass
        return self.result


def run(env, *args):
    return Run(env, *args).finish()


def reject(result):
    assert result.returncode == 2, (result.returncode, result.stdout, result.stderr)
    assert not result.stdout, result.stdout
    lines = [json.loads(line) for line in result.stderr.splitlines()]
    assert len(lines) == 1 and lines[0]['event'] == 'error' and lines[0]['reason'] == 'usage', lines
    VALIDATOR.validate(lines[0])
    assert 'GIT_LOCKS_TEST_HOOKS=1' in result.stderr, result.stderr


def environment(base):
    return dict(BASE, GIT_LOCKS_STORE=str(base / 'store.git'))


def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-test-hooks-') as tmp:
            body(Path(tmp))
        checks += 1
        print('PASS', label, flush=True)
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        failures.append(label)
        print('FAIL', label, repr(error), flush=True)
    finally:
        for process in started:  # a failed case may leave a CLI paused at a gate
            if process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
        started.clear()


def disabled(base, name, selector):
    env = environment(base)
    gate = base / 'gate'
    gate.write_text('ready')  # already open: a broken baseline that honored the gate would pass it, not wait
    trace = base / 'trace'
    trace.write_text('preserve\n')
    env[name] = '100' if name == 'GIT_LOCKS_NOW' else str(trace if name == 'GIT_LOCKS_TRACE' else gate)
    if selector is not None:
        env['GIT_LOCKS_TEST_HOOKS'] = selector
    marker = base / 'command-ran'
    result = run(env, 'with', '--job', 'probe', '--holder', 'test', '--ttl', '10',
                 'report.md', '--', 'touch', str(marker))
    reject(result)
    assert not Path(env['GIT_LOCKS_STORE']).exists(), 'refused input initialized a store'
    assert trace.read_text() == 'preserve\n', 'trace was written without test opt-in'
    assert not gate.with_suffix('.ready').exists(), 'pause gate wrote its ready marker'
    assert not marker.exists(), 'protected command ran despite invalid test configuration'


for hook in ('GIT_LOCKS_NOW', 'GIT_LOCKS_TRACE', 'GIT_LOCKS_PAUSE_AFTER_READ', 'GIT_LOCKS_PAUSE_BEFORE_COMMIT'):
    for selector in (None, '', '0', 'true', '01'):
        case(f'{hook} refuses selector {selector!r} before all side effects',
             lambda base, h=hook, s=selector: disabled(base, h, s))


def preserve_live(base):
    env = environment(base)
    assert run(env, 'claim', '--job', 'owner', '--holder', 'alice', '--ttl', '300', 'held.md').returncode == 0
    git = ['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'rev-parse', 'refs/locks/state']
    before = subprocess.check_output(git)
    contaminated = dict(env, GIT_LOCKS_NOW=str(FUTURE))
    reject(run(contaminated, 'claim', '--job', 'contender', '--holder', 'bob', 'held.md'))
    assert subprocess.check_output(git) == before, 'test clock replaced a live production reservation'
    assert run(env, 'check', 'held.md').returncode == 1


case('ambient future clock cannot expire a live production reservation', preserve_live)


def empty_controls(base):
    for name in ('GIT_LOCKS_NOW', 'GIT_LOCKS_TRACE', 'GIT_LOCKS_PAUSE_AFTER_READ', 'GIT_LOCKS_PAUSE_BEFORE_COMMIT'):
        env = environment(base / name)
        env[name] = ''
        reject(run(env, 'list'))
        assert not Path(env['GIT_LOCKS_STORE']).exists()


case('empty controls still require explicit opt-in', empty_controls)


def static_output(base):
    env = dict(environment(base), GIT_LOCKS_NOW='invalid', GIT_LOCKS_TRACE=str(base / 'trace'))
    for args in (('help',), ('version',), ('schema',), ('claim', '--help')):
        result = run(env, *args)
        assert result.returncode == 0 and not result.stderr, result
        json.loads(result.stdout)
    assert not Path(env['GIT_LOCKS_STORE']).exists() and not (base / 'trace').exists()


case('static output remains available without enabling ambient controls', static_output)


def enabled_clock(base):
    env = dict(environment(base), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='00100')
    result = run(env, 'claim', '--job', 'clock', '--holder', 'test', '--ttl', '10', 'clock.md')
    assert result.returncode == 0, result.stderr
    record = json.loads(result.stdout)
    VALIDATOR.validate(record)
    assert record['claimed'] == 100 and record['expires'] == 110, record
    assert run(dict(env, GIT_LOCKS_NOW='110'), 'check', 'clock.md').returncode == 0
    invalid = dict(environment(base / 'invalid'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='')
    bad = run(invalid, 'store')
    assert bad.returncode == 2 and not Path(invalid['GIT_LOCKS_STORE']).exists()
    VALIDATOR.validate(json.loads(bad.stderr))


case('explicit test mode retains normalized clock and expiry behavior', enabled_clock)


# Stands in for sleep(1) on the CLI's PATH: each pause passes at once and is logged, and the first is
# announced on a FIFO. A gate polls for its release with sleep, so that announcement proves the gate
# is waiting, with no wall clock.
FAKE_SLEEP = '''#!/usr/bin/env bash
printf '%s\\n' "$*" >>"${FAKE_SLEEP_LOG}"
count=0
while IFS= read -r _; do count=$((count + 1)); done <"${FAKE_SLEEP_LOG}"
((count != 1)) || printf 'waiting\\n' >"${FAKE_SLEEP_FIRST}"
'''


def enabled_gate(base, name):
    gate = base / 'gate'
    trace = base / 'trace'
    shim = base / 'shim'
    shim.mkdir()
    (shim / 'sleep').write_text(FAKE_SLEEP)
    (shim / 'sleep').chmod(0o755)
    os.mkfifo(base / 'gate.ready')
    os.mkfifo(base / 'first-pause')
    env = dict(environment(base), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100', GIT_LOCKS_TRACE=str(trace))
    paused = Run(dict(env, **{name: str(gate)}, PATH=f'{shim}{os.pathsep}{env["PATH"]}',
                      FAKE_SLEEP_LOG=str(base / 'pauses'), FAKE_SLEEP_FIRST=str(base / 'first-pause')),
                 'claim', '--job', 'gated', '--holder', 'test', 'gated.md')
    assert paused.ready(base / 'gate.ready') == 'ready\n', 'enabled gate was not reached'
    # The gate's first poll for its release: a gate that announced and went on would exit instead.
    assert paused.ready(base / 'first-pause') == 'waiting\n', 'enabled gate did not wait for its release'
    # On the claim's own clock, nothing it could publish is visible while it waits.
    probe = run(env, 'check', 'gated.md')
    assert probe.returncode == 0, ('the paused claim published before its gate opened', probe)
    (base / 'gate.ready').unlink()  # a later pass leaves a marker file instead of blocking on a FIFO nobody reads
    gate.touch()
    result = paused.finish()
    assert result.returncode == 0, result.stderr
    VALIDATOR.validate(json.loads(result.stdout))
    assert 'snapshot ' in trace.read_text()
    assert run(env, 'check', 'gated.md').returncode == 1, 'the released claim did not publish'


for hook in ('GIT_LOCKS_PAUSE_AFTER_READ', 'GIT_LOCKS_PAUSE_BEFORE_COMMIT'):
    case(f'explicit test mode enables {hook} and tracing', lambda base, h=hook: enabled_gate(base, h))


def ordinary(base):
    env = dict(environment(base), GIT_LOCKS_TEST_HOOKS='0')
    result = run(env, 'with', '--job', 'normal', '--holder', 'test', '--ttl', '60', 'normal.md',
                 '--', 'python3', '-c', 'import os; print(os.environ["GIT_LOCKS_TEST_HOOKS"])')
    assert result.returncode == 0 and result.stdout == '0\n', result
    for line in result.stderr.splitlines():
        VALIDATOR.validate(json.loads(line))
    assert run(env, 'check', 'normal.md').returncode == 0


case('ordinary wrapper keeps the caller environment and releases its reservation', ordinary)
print(f'Test hooks: {checks} passed; {len(failures)} failed', flush=True)
raise SystemExit(bool(failures))
