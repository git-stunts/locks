#!/usr/bin/env python3
"""Wrapper admission, owned cleanup, expiry, and process-group cancellation."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import fnmatch
import io
import json
import os
import pty
import runpy
import select
import shlex
import signal
import sys
import tempfile
from contextlib import ExitStack
from unittest import TestCase
from unittest.mock import Mock, patch

import jsonschema
from candidate import CLI, REFERENCE  # bin/git-locks, or LOCKS_TEST_CANDIDATE
from fixture_session import adopt_fixture_orphans, reap_background_session

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
checks = 0
failures = []


def setup(base, weighted=False):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100')
    capacity = '2' if weighted else '1'
    assert invoke(env, 'sem', 'create', 'gpu', '--capacity', capacity).returncode == 0
    if weighted:
        assert invoke(env, 'sem', 'create', 'auxiliary', '--capacity', '1').returncode == 0
    return env


def invoke(env, *args):
    return subprocess.run([CLI, *args], env=env, text=True, capture_output=True, check=False)


def rows(text):
    try:
        parsed = [json.loads(line) for line in text.splitlines()]
    except json.JSONDecodeError as error:
        raise AssertionError(f'non-JSON lifecycle output: {text!r}') from error
    for row in parsed:
        VALIDATOR.validate(row)
    return parsed


def open_ready(path):
    return os.fdopen(os.open(path, os.O_RDWR), 'rb', buffering=0)


def await_ready(ready, pid, expected=b'ready\n'):
    # The fixture runs in a Linux worker. A pidfd reports exit even when an
    # inherited stdout or stderr descriptor is still open in a descendant.
    with os.fdopen(os.pidfd_open(pid), 'rb') as exited:
        readable, _, _ = select.select([ready, exited], [], [])
        assert ready in readable and ready.read(len(expected)) == expected, ('process exited before gate', pid)


def command_fifos(base):
    for name in ('ready', 'gate'):
        os.mkfifo(base / name)


def release_command(gate):
    with os.fdopen(os.open(gate, os.O_WRONLY | os.O_NONBLOCK), 'wb') as stream:
        stream.write(b'go\n')


def kill_fixture_groups(*groups):
    """Signal only the groups created by the fixture, tolerating independent exits."""
    caller = os.getpgrp()
    for group in dict.fromkeys(groups):
        if group <= 1 or group == caller:
            continue
        try:
            os.killpg(group, signal.SIGKILL)
        except ProcessLookupError:
            pass


def stop(process, base):
    # A late-starting fixture sees cancellation after it publishes its group.
    if (base / 'command.py').exists():
        (base / 'fixture-stopped').touch()
    if process.poll() is None:
        kill_fixture_groups(process.pid)
        process.wait()
    identity = base / 'identity'
    if identity.exists():
        data = json.loads(identity.read_text())
        kill_fixture_groups(data['group'], data['supervisor'], process.pid)


def cleanup_after_wrapper_exit(base):
    (base / 'identity').write_text(json.dumps({'group': 3102, 'supervisor': 3103}))
    process = Mock(pid=3101)
    process.poll.return_value = None

    def kill(group, signum):
        assert signum == signal.SIGKILL
        if group == process.pid:
            raise ProcessLookupError

    with patch.object(os, 'getpgrp', return_value=3103), patch.object(os, 'killpg', side_effect=kill) as sent:
        stop(process, base)
    assert {call.args[0] for call in sent.call_args_list} == {3101, 3102}
    process.wait.assert_called_once_with()


def probe_ready_or_exit(base):
    probe = runpy.run_path(str(ROOT / 'docs/studies/child-setpgid/probe.py'))
    fifo = base / 'launch.ready'
    os.mkfifo(fifo)
    with ExitStack() as owned:
        for payload in (b'RC-127\r\n', b''):
            descriptor, writer = os.pipe()
            owned.callback(os.close, descriptor)
            with os.fdopen(writer, 'wb') as transcript:
                transcript.write(payload)
            with os.fdopen(os.open(fifo, os.O_RDWR), 'rb', buffering=0) as readiness:
                terminal = probe['Term'](descriptor)
                expected = 'wrapper exited before the launch gate' if payload else 'terminal closed before the launch gate'
                try:
                    terminal.await_launch_ready(readiness.fileno())
                except AssertionError as error:
                    assert expected in str(error), error
                else:
                    raise AssertionError('an absent gate was accepted')
        descriptor, writer = os.pipe()
        owned.callback(os.close, descriptor)
        owned.callback(os.close, writer)
        with os.fdopen(os.open(fifo, os.O_RDWR), 'r+b', buffering=0) as readiness:
            readiness.write(b'closed\n')
            probe['Term'](descriptor).await_launch_ready(readiness.fileno())

        # Exercise the actual failed-launch coordination using a pipe as the transcript.
        descriptor, writer = os.pipe()
        owned.callback(os.close, descriptor)
        owned.callback(os.close, writer)
        terminal = probe['Term'](descriptor)
        # Run the actual caller command. Keep our transcript writer open, as
        # the interactive shell would after it has reported the wrapper exit.
        def send(command):
            subprocess.run(['bash', '-c', command], stdout=writer, stderr=writer, check=True)

        terminal.send = Mock(side_effect=send)
        system_select = select.select

        def readable(inputs, outputs, errors):
            result = system_select(inputs, outputs, errors, 0)
            assert result[0], 'caller exited but the probe still wants to wait for input'
            return result

        run = Mock(base=base / 'failed-launch')
        run.base.mkdir()
        diagnostic = run.base / 'diagnostic with space.py'
        diagnostic.write_text('import sys; sys.stderr.write("unterminated"); sys.exit(127)')
        probe['LAYOUT']['roles'] = ('command', 'wrapper')
        try:
            with patch.object(select, 'select', side_effect=readable), \
                    patch.dict(probe['failed_launch'].__globals__, OWNER=':'):
                probe['failed_launch'](run, {}, terminal, 0, descriptor, shlex.join([sys.executable, str(diagnostic)]) + ' -- missing')
        except AssertionError as error:
            assert 'wrapper exited before the launch gate' in str(error), error
        else:
            raise AssertionError('the failed-launch probe accepted an absent gate')
        finally:
            while probe['GATES']:
                os.close(probe['GATES'].pop())
        terminal.send.assert_called_once()
        assert terminal.data == b'unterminated\nRC-127\n', terminal.data


def probe_ungated_launch(base):
    probe = runpy.run_path(str(ROOT / 'docs/studies/child-setpgid/probe.py'))
    probe['LAYOUT']['roles'] = ('command', 'wrapper')
    run = Mock(base=base)
    terminal = probe['Term'](0)
    terminal.send = Mock()
    report = {}
    # Fail synchronously if the ungated path tries to create or wait on a FIFO.
    chunks = [b'RC-12', b'7\r\nOWNER-FG\r\n', probe['PROMPT'], b'OWN-42']
    with patch.object(os, 'read', side_effect=chunks), \
            patch.object(os, 'mkfifo', side_effect=AssertionError('unexpected test gate')), \
            patch.dict(probe['failed_launch'].__globals__, foreground=lambda fd: 17):
        probe['failed_launch'](run, report, terminal, 17, 0, 'preview -- command', pause=False)
    line = terminal.send.call_args_list[0].args[0]
    assert 'GIT_LOCKS_TEST_HOOKS' not in line and 'GIT_LOCKS_PAUSE_IN_LAUNCH' not in line, line
    assert report == {'exit_status': 127, 'caller_owns_terminal_after': True, 'shell_owns_terminal_after': True}


def probe_condition_selection(base):
    probe = runpy.run_path(str(ROOT / 'docs/studies/child-setpgid/probe.py'))
    executable = base / 'git-locks'
    executable.touch(mode=0o755)
    for layout, requested in [('bash', []), ('preview', []), ('preview', ['failed launch ungated'])]:
        record = Mock(return_value={})
        args = ['probe.py', '--executable', str(executable), '--layout', layout, '--out', str(base), *requested]
        with patch.object(sys, 'argv', args), patch.dict(probe['CONDITIONS'], dict.fromkeys(probe['CONDITIONS'], record)), \
                patch.dict(probe['main'].__globals__, Run=Mock(), describe=lambda path: {}), patch('builtins.print'):
            probe['main']()
        seen = [call.args[1] for call in record.call_args_list]
        if requested:
            assert seen == requested, seen
        else:
            assert len(seen) == 13 and 'failed launch' in seen and 'failed launch ungated' not in seen, seen


def start(base, env, kind='path', code=0, stubborn=False, wait_ready=True, background=False):
    ready, gate = base / 'ready', base / 'gate'
    if not background:
        command_fifos(base)
    script = base / 'command.py'
    script.write_text('''import json, os, signal, subprocess, sys
from pathlib import Path
base = Path(sys.argv[1])
signal.signal(signal.SIGINT, signal.SIG_DFL)
if sys.argv[3] == 'stubborn':
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
# Publish group ownership before creating a child. stop() marks cancellation
# before looking for this record, so a late starter never enters the gate.
ownership = base / 'identity.next'
group = {'pid': os.getpid(), 'group': os.getpgrp(), 'supervisor': os.getppid()}
ownership.write_text(json.dumps(group))
ownership.replace(base / 'identity')
if (base / 'fixture-stopped').exists():
    sys.exit(1)
# The child installs its own INT disposition before reporting readiness.
child = subprocess.Popen([sys.executable, '-c',
    'import os, signal; signal.signal(signal.SIGINT, signal.SIG_DFL); '
    'os.write(1, b"R"); signal.pause()'], stdout=subprocess.PIPE)
try:
    with child.stdout as ready_pipe:
        assert ready_pipe.read(1) == b'R', 'child exited before signal setup'
    ownership.write_text(json.dumps(dict(group, child=child.pid)))
    ownership.replace(base / 'identity')
    with os.fdopen(os.open(base / 'gate', os.O_RDWR), 'rb') as release:
        (base / 'ready').write_bytes(b'ready\\n')
        release.readline()
finally:
    child.kill()
    child.wait()
sys.exit(int(sys.argv[2]))
''')
    args = [CLI, 'with', '--job', 'w', '--holder', 'alice', '--ttl', '5']
    if kind == 'weighted':
        args += ['--sem', 'gpu*2', '--sem', 'auxiliary']
    elif kind in ('sem', 'both'):
        args += ['--sem', 'gpu']
    if kind in ('path', 'both', 'weighted'):
        args += ['x.md']
    process = subprocess.Popen([*args, '--', 'python3', str(script), str(base), str(code), 'stubborn' if stubborn else 'normal'],
                               env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               start_new_session=not background, process_group=0 if background else None)
    try:
        if wait_ready:
            with open_ready(ready) as events:
                await_ready(events, process.pid)
    except BaseException:
        stop(process, base)
        raise
    return process, gate


def interrupted_shared_command_setup(base):
    # Generate the same command that start() launches, then inject a failed
    # identity update. No real pausing child is needed at this boundary.
    with patch.object(subprocess, 'Popen'):
        start(base, {}, wait_ready=False)
    script = base / 'command.py'
    real_replace = Path.replace
    def fail_full_identity(staged, target):
        if 'child' in json.loads(staged.read_text()):
            raise OSError('injected full identity failure')
        return real_replace(staged, target)

    child = Mock(pid=123, stdout=io.BytesIO(b'R'))
    with patch.object(sys, 'argv', [str(script), str(base), '0', 'normal']), \
            patch.object(signal, 'signal'), patch.object(subprocess, 'Popen', return_value=child) as spawn:
        with patch.object(Path, 'replace', fail_full_identity):
            try:
                runpy.run_path(str(script))
            except OSError as error:
                assert str(error) == 'injected full identity failure', error
            else:
                raise AssertionError('accepted failed identity publication')
        spawn.assert_called_once()
        child.kill.assert_called_once_with()
        child.wait.assert_called_once_with()
        (base / 'fixture-stopped').touch()
        spawn.reset_mock()
        try:
            runpy.run_path(str(script))
        except SystemExit as error:
            assert error.code == 1, error
        else:
            raise AssertionError('a late command ignored fixture cancellation')
        spawn.assert_not_called()


def advance_clock(clock, value):
    staged = clock.with_name(clock.name + '.next')
    staged.write_text(str(value))
    staged.replace(clock)


def lost(base, kind, mode, code=0):
    env = setup(base)
    # The test clock file exercises expiry inside the wrapper's own process.
    clock = base / 'clock'
    clock.write_text('100')
    env.pop('GIT_LOCKS_NOW')
    env.update(GIT_LOCKS_CLOCK=str(clock))
    process, gate = start(base, env, kind, code=code)
    try:
        if mode == 'expired':
            advance_clock(clock, 105)
        elif mode == 'missing':
            args = ('release', '--job', 'w') if kind == 'path' else ('sem', 'release', 'gpu', '--job', 'w')
            assert invoke(env, *args).returncode == 0
        elif mode == 'superseded':
            if kind == 'path':
                assert invoke(env, 'claim', '--job', 'w', '--holder', 'bob', 'x.md').returncode == 0
            else:
                assert invoke(env, 'sem', 'release', 'gpu', '--job', 'w').returncode == 0
                assert invoke(env, 'sem', 'acquire', 'gpu', '--job', 'w', '--holder', 'bob').returncode == 0
        release_command(gate)
        out, err = process.communicate()
        assert process.returncode == 125 and not out, (process.returncode, out, err)
        events = rows(err)
        lost_rows = [row for row in events if row['event'] == 'lost']
        assert len(lost_rows) == (2 if kind == 'both' else 1), events
        assert all(row['reason'] == mode and row['command_status'] == code for row in lost_rows), events
        if mode == 'superseded':
            state = invoke(env, 'show', '--job', 'w') if kind == 'path' else invoke(env, 'sem', 'show', 'gpu')
            record = json.loads(state.stdout)
            assert (record['holder'] if kind == 'path' else record['slots'][0]['holder']) == 'bob', record
        else:
            assert not invoke(env, 'list').stdout
            assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0
    finally:
        stop(process, base)


def cancelled(base, sig, stubborn=False):
    env = setup(base)
    process, _ = start(base, env, 'both', stubborn=stubborn)
    try:
        identity = json.loads((base / 'identity').read_text())
        process.send_signal(sig)
        out, err = process.communicate()
        assert process.returncode == 128 + sig and not out, (process.returncode, out, err)
        rows(err)
        # /proc is inspected only inside the Linux test worker. Zombies are no
        # longer executing and are reaped by the worker's init.
        for pid in (identity['pid'], identity['child']):
            path = Path(f'/proc/{pid}/stat')
            assert not path.exists() or path.read_text().split()[2] == 'Z', (pid, 'still running')
        assert not invoke(env, 'list').stdout
        assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0
    finally:
        stop(process, base)


def active_name(base, kind):
    env = setup(base)
    process, gate = start(base, env, kind)
    try:
        args = ['with', '--job', 'w', '--holder', 'alice']
        if kind in ('sem', 'both'):
            args += ['--sem', 'gpu']
        if kind in ('path', 'both'):
            args += ['x.md']
        marker = base / 'forbidden'
        second = invoke(env, *args, '--', 'touch', str(marker))
        assert second.returncode == 1 and not marker.exists(), second
        assert rows(second.stderr)[0]['reason'] == 'active'
        release_command(gate)
        out, err = process.communicate()
        assert process.returncode == 0 and not out, (process.returncode, out, err)
        rows(err)
    finally:
        stop(process, base)


def cleanup_error(base):
    env = setup(base)
    process, gate = start(base, env, 'both')
    lock = Path(env['GIT_LOCKS_STORE']) / 'refs/locks/state.lock'
    try:
        lock.write_text('owned fault fixture')
        release_command(gate)
        out, err = process.communicate()
        assert process.returncode == 125 and not out, (process.returncode, out, err)
        events = rows(err)
        assert any(row.get('reason') == 'store-write' for row in events), events
        assert any(row.get('event') == 'with-failed' and row['reason'] == 'cleanup' and row['command_status'] == 0 for row in events), events
        assert lock.read_text() == 'owned fault fixture'
    finally:
        lock.unlink(missing_ok=True)
        stop(process, base)


def atomic_wait(base):
    env = setup(base)
    assert invoke(env, 'claim', '--job', 'blocker', '--holder', 'bob', 'x.md').returncode == 0
    clock, ready = base / 'clock', base / 'clock.ready'
    clock.write_text('100')
    os.mkfifo(ready)
    env.pop('GIT_LOCKS_NOW')
    env['GIT_LOCKS_CLOCK'] = str(clock)
    process = subprocess.Popen([CLI, 'with', '--job', 'w', '--holder', 'alice', '--sem', 'gpu', '--wait', '10', 'x.md', '--', 'true'],
                               env=env, text=True, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, start_new_session=True)
    try:
        with open_ready(ready) as events:
            await_ready(events, process.pid, b'101\n')
            assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0, 'path wait acquired a slot early'
            assert invoke(env, 'release', '--job', 'blocker').returncode == 0
            advance_clock(clock, 101)
            out, err = process.communicate()
        assert process.returncode == 0 and not out, (process.returncode, out, err)
        acquired = [row for row in rows(err) if row['event'] in ('claimed', 'acquired')]
        assert len(acquired) == 2 and len({row['acquisition'] for row in acquired}) == 1, acquired
    finally:
        stop(process, base)


def pass_through(base):
    env = setup(base)
    result = subprocess.run([CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'sh', '-c', 'cat; exit 17'],
                            env=env, input='preserve input\n', text=True, capture_output=True, check=False)
    assert result.returncode == 17 and result.stdout == 'preserve input\n', result
    rows(result.stderr)
    assert not invoke(env, 'list').stdout



def caller_shell_options(base, exported, nounset, pipefail, application_exported=True):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_') and k not in {
        'BASH_ENV', 'SHELLOPTS', 'LOCKS_TEST_UNSET', 'caller_shellopts', 'W_CALLER_SHELLOPTS',
    }}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100')
    if application_exported:
        env.update(caller_shellopts='application lower', W_CALLER_SHELLOPTS='application upper')
    caller = '; '.join([
        'set -f',
        'set -u' if nounset else 'set +u',
        'set -o pipefail' if pipefail else 'set +o pipefail',
        'export SHELLOPTS' if exported else 'export -n SHELLOPTS',
        '"$@"',
    ])
    probe = (
        'printf "application:<%s>:<%s>\n" "${caller_shellopts-unset}" "${W_CALLER_SHELLOPTS-unset}"\n'
        'case $- in *f*) echo "noglob:on";; *) echo "noglob:off";; esac\n'
        'false | true; printf "pipeline:%s\n" "$?"\n'
        'printf "unset:<%s>\n" "$LOCKS_TEST_UNSET"'
    )
    shell = ['bash', '--noprofile', '--norc', '-c']
    child = [*shell, probe, 'locks-option-probe']
    direct = subprocess.run([*shell, caller, 'caller', *child],
                            env=env, text=True, capture_output=True, check=False)
    command = [CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', *child]
    wrapped = subprocess.run([*shell, caller, 'caller', *command],
                             env=env, text=True, capture_output=True, check=False)

    pipeline = int(exported and pipefail)
    unset = '' if exported and nounset else 'unset:<>\n'
    glob = 'on' if exported else 'off'
    app = '<application lower>:<application upper>' if application_exported else '<unset>:<unset>'
    assert direct.stdout == f'application:{app}\nnoglob:{glob}\npipeline:{pipeline}\n{unset}', direct
    assert (wrapped.returncode, wrapped.stdout) == (direct.returncode, direct.stdout), (direct, wrapped)
    events = []
    diagnostics = []
    for line in wrapped.stderr.splitlines():
        if line.startswith('{'):
            events.extend(rows(line))
        else:
            diagnostics.append(line)
    assert diagnostics == direct.stderr.splitlines(), (direct, wrapped)
    assert [entry['event'] for entry in events] == ['claimed', 'released'], events
    listed = subprocess.run([CLI, 'list'], env=env, text=True, capture_output=True, check=False)
    assert listed.returncode == 0 and not listed.stdout, listed



def command_statuses(base):
    env = setup(base)
    for status in (0, 1, 17, 125, 126, 127, 130, 143, 255):
        result = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--',
                        'sh', '-c', 'exit "$1"', 'command', str(status))
        assert result.returncode == status, (status, result.returncode, result.stderr)
        assert all(row['event'] in ('claimed', 'released') for row in rows(result.stderr))
    assert not invoke(env, 'list').stdout


UNSTARTABLE = {  # kind: (command, status, reason)
    'keyword': ('if', 127, 'command not found'),
    'name': ('no-such-command-xyz', 127, 'command not found'),
    'relative': ('./missing', 127, 'command not found'),
    'absolute': (None, 127, 'command not found'),
    'dangling symlink': ('./dangling', 127, 'command not found'),
    'directory': ('./directory', 126, 'Is a directory'),
    'not executable': ('./plain', 126, 'Permission denied'),
    'through a file': ('./plain/tool', 126, 'Not a directory'),
    'not executable on PATH': ('plain-on-path', 126, 'Permission denied'),
}


def unstartable(base, kind):
    # A command that cannot start gets one diagnostic naming the tool and the
    # command, never the internal launcher shell or a line in it (#210).
    env = setup(base)
    command, status, reason = UNSTARTABLE[kind]
    command = command or str(base / 'nonexistent' / 'tool')
    (base / 'directory').mkdir()
    (base / 'plain').write_text('#!/bin/sh\nexit 0\n')
    (base / 'plain').chmod(0o644)
    (base / 'dangling').symlink_to(base / 'gone')
    (base / 'path').mkdir()
    (base / 'path' / 'plain-on-path').write_text('#!/bin/sh\nexit 0\n')
    (base / 'path' / 'plain-on-path').chmod(0o644)
    env['PATH'] = str(base / 'path') + os.pathsep + env['PATH']
    result = subprocess.run([CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', command],
                            check=False, env=env, cwd=base, text=True, capture_output=True)
    assert result.returncode == status, result
    lines = result.stderr.splitlines()
    diagnostics = [line for line in lines if not line.startswith('{')]
    assert diagnostics == [f'git-locks: {command}: {reason}'], result.stderr
    events = rows('\n'.join(line for line in lines if line.startswith('{')))
    assert [row['event'] for row in events] == ['claimed', 'released'], events
    assert not invoke(env, 'list').stdout


def launch_diagnostic(base, label):
    # Bash itself is the independent exit-status oracle on each supported
    # version. The wrapper owns the prefix and still releases the reservation.
    env = dict(setup(base), LC_ALL='C')
    comparison_bash = os.environ.get('GIT_LOCKS_TEST_WRAPPER_BASH', 'bash')
    (base / 'interpreted').write_text('#!/nonexistent/interpreter\n')
    (base / 'interpreted').chmod(0o755)
    env['OLDPWD'] = str(base)
    for depth in range(6):
        script = base / f'chain-{depth}'
        script.write_text(f'#!./chain-{depth + 1}\n')
        script.chmod(0o755)
    (base / 'nested-script').write_text('#!./interpreted\n')
    (base / 'nested-script').chmod(0o755)
    (base / 'dash-interpreter').write_text('#!-\n')
    (base / 'dash-interpreter').chmod(0o755)
    (base / 'long-shebang-arg').write_text('#!/nonexistent/interpreter\t' + 'arg' * 100 + '\n')
    (base / 'long-shebang-arg').chmod(0o755)
    (base / 'loop1').symlink_to('loop2')
    (base / 'loop2').symlink_to('loop1')
    (base / 'broken1').symlink_to('broken2')
    (base / 'broken2').symlink_to('missing')
    restricted = base / 'restricted'
    restricted.mkdir()
    restricted.chmod(0o000)
    cases = {
        'long missing path': ('./' + 'd' * 200 + '/' + 'e' * 60, 'command not found'),
        'overlong component': ('./' + 'n' * (os.pathconf(base, 'PC_NAME_MAX') + 1), 'File name too long'),
        'symlink loop': ('./loop1', 'Too many levels of symbolic links'),
        'symlink loop in parent': ('./loop1/tool', 'Too many levels of symbolic links'),
        'dangling chain': ('./broken1', 'command not found'),
        'missing interpreter in six scripts': ('./chain-0', 'No such file or directory'),
        'missing interpreter in nested script': ('./nested-script', 'No such file or directory'),
        'missing interpreter named dash': ('./dash-interpreter', 'No such file or directory'),
        'missing interpreter': ('./interpreted', 'No such file or directory'),
        'missing interpreter on PATH': ('interpreted', 'No such file or directory'),
        'missing interpreter with long argument': ('./long-shebang-arg', 'No such file or directory'),
        'unsearchable parent': ('./restricted/tool', 'Permission denied'),
    }
    command, reason = cases[label]
    if label == 'missing interpreter on PATH':
        env['PATH'] = str(base) + os.pathsep + env['PATH']
    try:
        if label == 'unsearchable parent':
            assert os.geteuid() != 0, 'lookup permission fixture requires the worker user'
        plain = subprocess.run([comparison_bash, '--noprofile', '--norc', '-c', '"$@"', 'bash', command],
                               check=False, env=env, cwd=base, capture_output=True)
        assert plain.returncode in (126, 127), (command, plain)
        result = subprocess.run([CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', command],
                                check=False, env=env, cwd=base, text=True, capture_output=True)
        expected = 127 if label.startswith('missing interpreter') and not Path(CLI).samefile(REFERENCE) else plain.returncode
        assert result.returncode == expected, (command, expected, result)
        lines = result.stderr.splitlines()
        diagnostics = [line for line in lines if not line.startswith('{')]
        if Path(CLI).samefile(REFERENCE):
            assert diagnostics == [f'git-locks: {command}: {reason}'], result.stderr
        else:
            assert len(diagnostics) == 1, result.stderr
        lifecycle = rows('\n'.join(line for line in lines if line.startswith('{')))
        assert [event['event'] for event in lifecycle] == ['claimed', 'released'], lifecycle
        assert not invoke(env, 'list').stdout
    finally:
        restricted.chmod(0o700)


def application_names_on_path(base):
    env = setup(base)
    env['PATH'] = str(base) + os.pathsep + env['PATH']
    (base / 'report').mkdir()
    for name in ('if', '_git_locks_missing_interpreter', '_git_locks_missing_interpreter_status', 'command_not_found_handle', 'report\n'):
        tool = base / name
        tool.write_text('#!/bin/sh\necho dispatched\nexit 7\n')
        tool.chmod(0o755)
        result = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', name)
        assert (result.returncode, result.stdout.strip()) == (7, 'dispatched'), result
    shebang = base / 'hash-interpreter'
    shebang.write_text('#!/bin/sh#comment\nexit 7\n')
    shebang.chmod(0o755)
    comparison_bash = os.environ.get('GIT_LOCKS_TEST_WRAPPER_BASH', 'bash')
    plain = subprocess.run([comparison_bash, '-c', '"$@"', 'bash', str(shebang)], check=False, cwd=base, env=env, capture_output=True)
    wrapped = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', str(shebang))
    assert wrapped.returncode == plain.returncode, (wrapped, plain)
    script = base / 'task.sh'
    script.write_text('command_not_found_handle\n')
    result = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'source', str(script))
    assert (result.returncode, result.stdout.strip()) == (7, 'dispatched'), result



def missing_interpreter_text_file_busy(base):
    # Linux refuses exec of a write-open executable with ETXTBSY before it reads
    # the shebang. Keep one writable descriptor open across both invocations so
    # the wrapper cannot close the race by finishing before the second open.
    env = dict(setup(base), LC_ALL='C')
    comparison_bash = os.environ.get('GIT_LOCKS_TEST_WRAPPER_BASH', 'bash')
    script = base / 'busy-interpreted'
    script.write_text('#!/nonexistent/interpreter\n')
    script.chmod(0o755)
    command = './busy-interpreted'
    busy = os.open(script, os.O_WRONLY)
    try:
        plain = subprocess.run(
            [comparison_bash, '--noprofile', '--norc', '-c', '"$@"', 'bash', command],
            check=False, env=env, cwd=base, capture_output=True)
        assert plain.returncode == 126, plain
        assert b'Text file busy' in plain.stderr, plain.stderr
        result = subprocess.run(
            [CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', command],
            check=False, env=env, cwd=base, text=True, capture_output=True)
        assert result.returncode == 126, result
        lines = result.stderr.splitlines()
        diagnostics = [line for line in lines if not line.startswith('{')]
        assert diagnostics == [f'git-locks: {command}: Text file busy'], result.stderr
        lifecycle = rows('\n'.join(line for line in lines if line.startswith('{')))
        assert [event['event'] for event in lifecycle] == ['claimed', 'released'], lifecycle
        assert not invoke(env, 'list').stdout
    finally:
        os.close(busy)


def missing_interpreter_with_noexec_scratch(base):
    # The guard's /dev/shm is writable but does not permit executable files.
    # A permission error from a scratch probe must not become the child's status.
    env = dict(setup(base), LC_ALL='C')
    comparison_bash = os.environ.get('GIT_LOCKS_TEST_WRAPPER_BASH', 'bash')
    script = base / 'interpreted'
    script.write_text('#!/nonexistent/interpreter\n')
    script.chmod(0o755)
    plain = subprocess.run([comparison_bash, '--noprofile', '--norc', '-c', '"$@"', 'bash', str(script)],
                           env=env, capture_output=True, check=False)
    assert plain.returncode in (126, 127), plain
    with tempfile.TemporaryDirectory(dir='/dev/shm') as scratch:
        probe = Path(scratch) / 'probe'
        probe.write_text('#!/bin/sh\nexit 0\n')
        probe.chmod(0o755)
        assert not os.access(probe, os.X_OK), 'fixture directory must prevent execution'
        result = invoke(dict(env, TMPDIR=scratch), 'with', '--job', 'w', '--holder', 'alice', 'x.md',
                        '--', str(script))
    assert result.returncode == plain.returncode, (plain.returncode, result)
    diagnostics = [line for line in result.stderr.splitlines() if not line.startswith('{')]
    assert diagnostics == [f'git-locks: {script}: No such file or directory'], result.stderr
    lifecycle = rows('\n'.join(line for line in result.stderr.splitlines() if line.startswith('{')))
    assert [event['event'] for event in lifecycle] == ['claimed', 'released'], lifecycle
    assert not invoke(env, 'list').stdout


def command_owns_diagnostic(base):
    env = setup(base)
    message = 'git-locks-command: line 80: tool: File name too long'
    script = base / 'command-stderr'
    script.write_text('#!/bin/sh\nprintf "%s\\n" "$1" >&2\nexit 126\n')
    script.chmod(0o755)
    result = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', str(script), message)
    assert result.returncode == 126 and result.stdout == '', result
    lines = result.stderr.splitlines()
    assert [line for line in lines if not line.startswith('{')] == [message], result.stderr
    lifecycle = rows('\n'.join(line for line in lines if line.startswith('{')))
    assert [event['event'] for event in lifecycle] == ['claimed', 'released'], lifecycle


def leftover_child(base):
    env = setup(base)
    pidfile = base / 'child'
    result = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'python3', '-c',
                    'import subprocess, sys; from pathlib import Path; '
                    'child = subprocess.Popen([sys.executable, "-c", "import signal; signal.pause()"]); '
                    'Path(sys.argv[1]).write_text(str(child.pid)); sys.exit(17)', str(pidfile))
    assert result.returncode == 17, result
    rows(result.stderr)
    state = Path(f'/proc/{int(pidfile.read_text())}/stat')
    assert not state.exists() or state.read_text().rsplit(')', 1)[1].split()[0] == 'Z', 'child outlived reservation cleanup'
    assert not invoke(env, 'list').stdout


def blocked_child_signal(base):
    # A caller that blocks SIGCHLD must not leave the wrapper waiting forever.
    env = setup(base)
    result = subprocess.run([CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'sh', '-c', 'exit 5'],
                            env=env, text=True, capture_output=True, check=False,
                            preexec_fn=lambda: signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGCHLD}))
    assert result.returncode == 5, result
    assert [row['event'] for row in rows(result.stderr)] == ['claimed', 'released'], result
    assert not invoke(env, 'list').stdout


def ps_shim(base, env, body):
    shim = base / 'shim'
    shim.mkdir()
    (shim / 'ps').write_text('#!/bin/sh\n' + body)
    (shim / 'ps').chmod(0o755)
    env['PATH'] = str(shim) + os.pathsep + env['PATH']


# A macOS seatbelt sandbox that forbids setuid exec refuses /bin/ps this way.
DENIED_PS = 'echo "/bin/ps: Operation not permitted" >&2\nexit 126\n'


def launch_error(base):
    env = setup(base)
    marker = base / 'forbidden'
    args = ('with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'touch', str(marker))
    if Path(CLI).samefile(REFERENCE):
        # The Bash supervisor cannot establish ownership from these groups.
        ps_shim(base, env, 'echo "not a process group"\n')
        result = invoke(env, *args)
    else:
        # The Rust supervisor does not invoke ps. Refuse its launch handshake.
        gate = base / 'launch'
        ready = base / 'launch.ready'
        os.mkfifo(gate)
        os.mkfifo(ready)
        env['GIT_LOCKS_PAUSE_IN_LAUNCH'] = str(gate)
        with open_ready(ready), os.fdopen(os.open(gate, os.O_RDWR), 'wb', buffering=0) as verdict:
            verdict.write(b'f')
            result = invoke(env, *args)
    assert result.returncode == 125 and not marker.exists(), result
    events = rows(result.stderr)
    assert [row['event'] for row in events] == ['claimed', 'with-failed', 'released'], events
    assert events[1]['reason'] == 'launch' and events[1]['command_status'] is None, events
    assert not invoke(env, 'list').stdout


def ps_fails(base):
    # Bash fails closed when ps runs and fails. Rust checks terminal ownership directly.
    env = setup(base)
    called = base / 'ps-called'
    env['LOCKS_PS_CALLED'] = str(called)
    ps_shim(base, env, 'touch "$LOCKS_PS_CALLED"\nexit 1\n')
    marker = base / 'forbidden'
    result = invoke(env, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'touch', str(marker))
    events = rows(result.stderr)
    if Path(CLI).samefile(REFERENCE):
        assert result.returncode == 125 and not marker.exists() and called.exists(), result
        assert any(row.get('event') == 'with-failed' and row['reason'] == 'launch' and row['command_status'] is None for row in events), events
    else:
        assert result.returncode == 0 and marker.exists() and not called.exists(), result
        assert [row['event'] for row in events] == ['claimed', 'released'], events
    assert not invoke(env, 'list').stdout


def ps_denied_runs(base, ps=DENIED_PS):
    env = setup(base)
    ps_shim(base, env, ps)
    result = invoke(env, 'with', '--job', 'probe-1', '--holder', 'probe', '--ttl', '30', 'x/', '--', '/bin/echo', 'COMMAND-RAN')
    events = rows(result.stderr)
    assert result.returncode == 0 and result.stdout == 'COMMAND-RAN\n', result
    assert [row['event'] for row in events] == ['claimed', 'released'], events
    assert not invoke(env, 'list').stdout


def ps_denied_status(base):
    env = setup(base)
    ps_shim(base, env, DENIED_PS)
    result = invoke(env, 'with', '--job', 'probe-1', '--holder', 'probe', 'x/', '--', 'sh', '-c', 'exit 7')
    events = rows(result.stderr)
    assert result.returncode == 7 and not result.stdout, result
    assert not any(row['event'] == 'with-failed' for row in events), events
    assert not invoke(env, 'list').stdout


def ps_denied_interrupt(base):
    env = setup(base)
    ps_shim(base, env, DENIED_PS)
    marker = base / 'interrupted'
    script = base / 'interruptible.py'
    script.write_text('''import signal, sys
from pathlib import Path
def interrupted(*_):
    Path(sys.argv[1]).touch()
    sys.exit(130)
signal.signal(signal.SIGINT, interrupted)
print('COMMAND READY', flush=True)
while True:
    signal.pause()
''')
    # Synchronize on the command's own output, not on time.
    process = subprocess.Popen([CLI, 'with', '--job', 'probe-1', '--holder', 'probe', '--sem', 'gpu', 'x/', '--',
                                'python3', str(script), str(marker)],
                               env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        assert process.stdout.readline() == 'COMMAND READY\n', 'command never started'
        process.send_signal(signal.SIGINT)
        out, err = process.communicate()
        events = rows(err)
        assert process.returncode == 130 and not out, (process.returncode, out, err)
        assert marker.exists(), 'INT never reached the command'
        assert not any(row['event'] == 'with-failed' for row in events), events
        assert not invoke(env, 'list').stdout
        assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def ps_denied_terminal(base):
    with adopt_fixture_orphans():
        run_ps_denied_terminal(base)


def run_ps_denied_terminal(base):
    # Bash cannot verify ownership without ps. Rust can still hand off the terminal.
    env = setup(base)
    ps_shim(base, env, DENIED_PS)
    release = base / 'release'
    os.mkfifo(release)
    script = base / 'terminal.py'
    identity = base / 'command-group'
    script.write_text('''import os, sys
from pathlib import Path
identity = Path(sys.argv[2])
staged = identity.with_suffix('.next')
staged.write_text(str(os.getpgrp()))
staged.replace(identity)
print('COMMAND READY', flush=True)
with open(sys.argv[1]) as gate:
    gate.read()
''')
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.execvpe(CLI, [CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--',
                             'python3', str(script), str(release), str(identity)], env)
        except (OSError, ValueError) as error:
            print(f'PTY wrapper setup failed: {error}', file=sys.stderr, flush=True)
        finally:
            os._exit(1)
    output = b''
    try:
        # Synchronize on the command's own output, not on time.
        while b'COMMAND READY' not in output:
            chunk = os.read(fd, 65536)
            assert chunk, output
            output += chunk
        command_group = int(identity.read_text())
        assert command_group != pid, 'command must run in a group distinct from the wrapper'
        expected = pid if Path(CLI).samefile(REFERENCE) else command_group
        assert os.tcgetpgrp(fd) == expected, 'terminal ownership disagrees with the wrapper contract'
        with open(release, 'w') as gate:
            gate.write('go')
        while True:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                break  # PTY EIO after the last slave closes.
            if not chunk:
                break
            output += chunk
        status = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOWAIT)
        assert (status.si_code, status.si_status) == (os.CLD_EXITED, 0), (status, output)
        assert b'with-failed' not in output, output
        assert not invoke(env, 'list').stdout
    finally:
        try:
            try:
                reap_background_session(pid)
            finally:
                os.waitpid(pid, 0)
        finally:
            os.close(fd)



def denied_terminal_exec_failure(base):
    parent = os.getpid()
    waitpid, forkpty = os.waitpid, pty.fork
    leader = None
    statuses = []

    def fork():
        nonlocal leader
        leader, fd = forkpty()
        return leader, fd

    def observe(pid, flags):
        result = waitpid(pid, flags)
        if pid == leader:
            statuses.append(os.waitstatus_to_exitcode(result[1]))
        return result

    with patch.object(pty, 'fork', side_effect=fork), \
            patch.object(os, 'execvpe', side_effect=OSError('injected exec failure')), \
            patch.object(os, 'waitpid', side_effect=observe):
        try:
            ps_denied_terminal(base)
        except (AssertionError, OSError):
            pass  # A closed PTY returns EOF or EIO.
        finally:
            if os.getpid() != parent:
                # Bound the negative control if the child reaches the harness.
                os._exit(90)
    assert statuses == [1], ('PTY child must exit inside its failed exec branch', statuses)


def interrupted_terminal_before_identity(base):
    # The replacement wrapper's child explicitly moves to a separate group.
    # The PTY announces its PID while no identity file exists.
    def launch(*_args):
        try:
            if os.fork() == 0:
                os.setpgid(0, 0)
                signal.signal(signal.SIGHUP, signal.SIG_IGN)
                print(os.getpid(), flush=True)
            while True:
                signal.pause()
        finally:
            os._exit(1)

    original_fork, original_read = pty.fork, os.read
    terminal = survivor = None

    def fork():
        nonlocal terminal
        pid, terminal = original_fork()
        return pid, terminal

    class Interrupted(Exception):
        pass

    def interrupt(fd, count):
        nonlocal survivor
        if fd != terminal:
            return original_read(fd, count)
        line = b''
        while not line.endswith(b'\n'):
            chunk = original_read(fd, count)
            assert chunk, 'fixture exited before its separated child was ready'
            line += chunk
        survivor = os.pidfd_open(int(line.strip()))
        raise Interrupted()

    with adopt_fixture_orphans():
        try:
            with patch.object(pty, 'fork', side_effect=fork), patch.object(os, 'execvpe', side_effect=launch), \
                    patch.object(os, 'read', side_effect=interrupt):
                try:
                    ps_denied_terminal(base)
                except Interrupted:
                    pass
            assert survivor is not None and not (base / 'command-group').exists()
            try:
                signal.pidfd_send_signal(survivor, 0)
            except ProcessLookupError:
                pass
            else:
                raise AssertionError('unpublished separated command was not reaped')
        finally:
            if survivor is not None:
                try:
                    signal.pidfd_send_signal(survivor, signal.SIGKILL)
                    os.waitid(os.P_PIDFD, survivor, os.WEXITED)
                except ProcessLookupError:
                    pass
                finally:
                    os.close(survivor)


def terminal(base, mode):
    env = setup(base)
    script = base / 'terminal.py'
    script.write_text("""import json, os, signal, subprocess, sys
from pathlib import Path
signal.signal(signal.SIGINT, signal.SIG_DFL)
# The child installs its own INT disposition before reporting readiness.
child = subprocess.Popen([sys.executable, '-c',
    'import os, signal; signal.signal(signal.SIGINT, signal.SIG_DFL); '
    'os.write(1, b"R"); signal.pause()'], stdout=subprocess.PIPE)
assert child.stdout.read(1) == b'R'
child.stdout.close()
Path(sys.argv[1]).write_text(json.dumps({'pid': os.getpid(), 'child': child.pid, 'group': os.getpgrp(), 'supervisor': os.getppid()}))
print('TERMINAL READY', flush=True)
line = input()
print('TERMINAL INPUT:' + line, flush=True)
child.terminate()
child.wait()
sys.exit(17)
""")
    pid, fd = pty.fork()
    if pid == 0:
        args = [CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--',
                'python3', str(script), str(base / 'identity')]
        if mode == 'redirected':
            with (base / 'stderr').open('wb') as stream:
                os.dup2(stream.fileno(), 2)
        if mode == 'caller':
            os.execvpe('bash', ['bash', '-c',
                              '"$@"; status=$?; echo CALLER_READY; read -r line; echo CALLER_INPUT:$line; exit "$status"',
                              'caller', *args], env)
        os.execvpe(CLI, args, env)
    output = b''
    status = None
    suspended = False

    def read_until(marker):
        nonlocal output
        while marker not in output:
            chunk = os.read(fd, 65536)
            assert chunk, ('terminal closed before', marker, output)
            output += chunk

    try:
        read_until(b'TERMINAL READY')
        if mode in ('input', 'caller', 'redirected'):
            os.write(fd, b'terminal input\n')
        elif mode == 'suspend':
            os.write(fd, b'\x1a')
            _, stopped = os.waitpid(pid, os.WUNTRACED)
            if not os.WIFSTOPPED(stopped):
                status = stopped
            assert os.WIFSTOPPED(stopped), ('wrapper exited instead of suspending', stopped, output)
            suspended = True
            assert invoke(env, 'list').stdout, 'suspended command released its reservation'
            os.kill(pid, signal.SIGCONT)
            os.write(fd, b'terminal input\n')
        elif mode == 'interrupt':
            os.write(fd, b'\x03')
        else:
            os.kill(pid, signal.SIGTERM)
        if mode == 'caller':
            read_until(b'CALLER_READY')
            assert os.tcgetpgrp(fd) == pid, 'wrapper did not return the terminal to its caller'
            os.write(fd, b'caller input\n')
        while True:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                break  # PTY EIO after the last slave closes.
            if not chunk:
                break
            output += chunk
        _, status = os.waitpid(pid, 0)
        expected = {'input': 17, 'caller': 17, 'redirected': 17, 'suspend': 17, 'interrupt': 130, 'terminate': 143}[mode]
        assert status is not None and os.waitstatus_to_exitcode(status) == expected, (status, output)
        if mode in ('input', 'suspend', 'caller', 'redirected'):
            assert b'TERMINAL INPUT:terminal input' in output, output
        if mode == 'caller':
            assert b'CALLER_INPUT:caller input' in output, output
        if mode == 'redirected':
            rows((base / 'stderr').read_text())
        assert mode != 'suspend' or suspended, 'terminal stop was ignored'
        assert not invoke(env, 'list').stdout
        identity = json.loads((base / 'identity').read_text())
        for child in (identity['pid'], identity['child']):
            path = Path(f'/proc/{child}/stat')
            assert not path.exists() or path.read_text().split()[2] == 'Z', (child, 'still running')
    finally:
        groups = {pid}
        if (base / 'identity').exists():
            identity = json.loads((base / 'identity').read_text())
            groups.update((identity['group'], identity['supervisor']))
        for group in groups:
            try:
                os.killpg(group, signal.SIGKILL)
            except ProcessLookupError:
                pass
        if status is None:
            os.waitpid(pid, 0)
        os.close(fd)


def suspended_shell_keeps_terminal(base):
    """git-stunts/locks#139: Ctrl-Z, then `fg`, from an interactive job-control shell.

    Linux evidence only (this Docker worker); the native macOS probe is docs/studies/child-setpgid. The Bash
    supervisor forks a sleep during the stop. A shim checks that this fork never takes the terminal. Rust
    waits in its own event loop. For both executables, the caller gets the terminal while the command is
    stopped and the resumed command reads from it. Also check exit status, descendant lifetime and release.
    """
    env = setup(base)
    reference = Path(CLI).samefile(REFERENCE)
    shim = base / 'shim'
    shim.mkdir()
    report, ack = base / 'sleep-report', base / 'sleep-ack'
    os.mkfifo(report)
    os.mkfifo(ack)
    (shim / 'sleep').write_text(f'''#!/bin/sh
case "$(ps -o args= -p "$PPID")" in
  *" git-locks-supervisor "*)
    if mkdir "{base}/sleep-seen" 2>/dev/null; then
      echo "$$ $(ps -o pgid=,tpgid= -p "$$")" >"{report}"
      read -r _ <"{ack}"
    fi ;;
esac
exit 0
''')
    (shim / 'sleep').chmod(0o755)
    env.update(PATH=str(shim) + os.pathsep + env['PATH'], PS1='@@P@@ ', HISTFILE=os.devnull, TERM='dumb')
    script = base / 'terminal.py'
    script.write_text("""import json, os, subprocess, sys
from pathlib import Path
child = subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()'])
# With Bash, the parent command shell sits between this command and the supervisor.
supervisor = os.getppid()
if sys.argv[2] == 'bash':
    supervisor = int(Path(f'/proc/{supervisor}/stat').read_text().rsplit(')', 1)[1].split()[1])
Path(sys.argv[1]).write_text(json.dumps({'pid': os.getpid(), 'child': child.pid, 'group': os.getpgrp(),
                                         'wrapper_group': os.getpgid(supervisor)}))
print('TERMINAL READY', flush=True)
print('TERMINAL INPUT:' + input(), flush=True)
sys.exit(17)
""")
    pid, fd = pty.fork()
    if pid == 0:
        os.execvpe('bash', ['bash', '--norc', '--noprofile', '--noediting', '-i'], env)
    output = b''
    transcript = []  # every byte the terminal showed, for the whole session

    def expect(marker):
        nonlocal output
        while marker not in output:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                chunk = b''  # PTY EIO: the shell exited
            assert chunk, ('terminal closed before', marker, output)
            output += chunk
            transcript.append(chunk)
        output = output.split(marker, 1)[1]
        return marker

    try:
        expect(b'@@P@@ ')
        os.write(fd, b'set -b\n')
        expect(b'@@P@@ ')
        implementation = 'bash' if reference else 'rust'
        os.write(fd, f'{CLI} with --job w --holder alice x.md -- python3 {script} '
                     f'{base / "identity"} {implementation}\n'.encode())
        expect(b'TERMINAL READY')
        identity = json.loads((base / 'identity').read_text())
        assert os.tcgetpgrp(fd) == identity['group'], 'the foreground command does not own the terminal'
        os.write(fd, b'\x1a')
        # Hold the supervisor's first wait-loop child in the shim. A job-control foreground job there leads its own
        # group, takes the terminal from the caller's shell, and on exit the supervisor hands the terminal to the
        # stopped wrapper's group.
        if reference:
            with open(report) as stream:
                sleeper, group, owner = (int(field) for field in stream.read().split())
            with open(ack, 'w') as stream:
                stream.write('go\n')
            assert group != sleeper and owner != sleeper, ('the supervisor ran its wait as a terminal job', sleeper, group, owner)
        expect(b'Stopped')
        expect(b'@@P@@ ')
        os.write(fd, b'echo ALIVE-$((2+3))\n')
        expect(b'ALIVE-5')
        expect(b'@@P@@ ')
        assert os.tcgetpgrp(fd) == pid, 'the stopped wrapper kept the terminal from the caller\'s shell'
        assert invoke(env, 'list').stdout, 'a stopped command released its reservation'
        os.write(fd, b'fg\n')
        os.write(fd, b'resumed\n')
        expect(b'TERMINAL INPUT:resumed')
        expect(b'@@P@@ ')
        os.write(fd, b'echo RC-$?\n')
        expect(b'RC-17')
        expect(b'@@P@@ ')
        assert os.tcgetpgrp(fd) == pid, 'the wrapper did not return the terminal to its caller'
        os.write(fd, b'exit\n')
        while True:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                break
            if not chunk:
                break
            transcript.append(chunk)
        os.waitpid(pid, 0)
        pid = None
        assert b'setpgid' not in b''.join(transcript), b''.join(transcript)
        assert not invoke(env, 'list').stdout, 'the reservation outlived the command'
        path = Path(f'/proc/{identity["child"]}/stat')
        assert not path.exists() or path.read_text().rsplit(')', 1)[1].split()[0] == 'Z', 'descendant outlived the wrapper'
    finally:
        if pid is not None:
            groups = {pid}
            if (base / 'identity').exists():
                data = json.loads((base / 'identity').read_text())
                groups.update((data['group'], data['wrapper_group']))
            for group in groups - {os.getpgrp()}:
                try:
                    os.killpg(group, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            os.waitpid(pid, 0)
        os.close(fd)


def terminal_typed_ahead(base):
    """git-stunts/locks#266: a command that reads the terminal at once gets the input typed before it started.

    The command must own the foreground before it can read: a command left in a background group stops on SIGTTIN,
    which stops the wrapper, and the blocking wait below then reports a stop instead of an exit.
    """
    env = setup(base)
    script = base / 'terminal.py'
    script.write_text("""import os, sys
print('FOREGROUND' if os.tcgetpgrp(0) == os.getpgrp() else 'BACKGROUND', flush=True)
print('TERMINAL INPUT:' + input(), flush=True)
sys.exit(17)
""")
    pid, fd = pty.fork()
    if pid == 0:
        os.execvpe(CLI, [CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', 'python3', str(script)], env)
    status = None
    try:
        os.write(fd, b'typed ahead\n')
        _, status = os.waitpid(pid, os.WUNTRACED)
        assert not os.WIFSTOPPED(status), 'the command stopped instead of reading the terminal'
        output = b''
        while True:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                break  # PTY EIO after the last slave closes.
            if not chunk:
                break
            output += chunk
        assert os.waitstatus_to_exitcode(status) == 17, (status, output)
        assert b'FOREGROUND' in output and b'TERMINAL INPUT:typed ahead' in output, output
        assert not invoke(env, 'list').stdout
    finally:
        if status is None or os.WIFSTOPPED(status):
            try:
                os.killpg(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)
        os.close(fd)


def interactive_job(base, mode):
    """git-stunts/locks#266: an interactive job-control Bash runs `with`, then Ctrl-Z and `fg`, or `&` and `fg`.

    Either implementation: the command owns the terminal while it runs in the foreground, the caller's shell owns
    it at every prompt, `fg` hands it back to the command, which reads it, and the wrapper exits with the command's
    status and releases its reservation. Every wait is a marker read from the terminal or process exit.

    A job-control shell takes the terminal back itself whenever its job stops or ends, so the prompt checks here show
    the caller's view, not that the wrapper restored anything; `tests/preview_with.rs` checks the wrapper's own
    restores under a caller without job control.
    """
    env = setup(base)
    env.update(PS1='@@P@@ ', HISTFILE=os.devnull, TERM='dumb')
    script = base / 'terminal.py'
    script.write_text("""import json, os, subprocess, sys
from pathlib import Path
child = subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()'])
Path(sys.argv[1]).write_text(json.dumps({'pid': os.getpid(), 'child': child.pid, 'group': os.getpgrp()}))
print('TERMINAL READY', flush=True)
print('TERMINAL INPUT:' + input(), flush=True)
sys.exit(17)
""")
    pid, fd = pty.fork()
    if pid == 0:
        os.execvpe('bash', ['bash', '--norc', '--noprofile', '--noediting', '-i'], env)
    output = b''

    def expect(marker):
        nonlocal output
        while marker not in output:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                chunk = b''  # PTY EIO: the shell exited
            assert chunk, ('terminal closed before', marker, output)
            output += chunk
        before, output = output.split(marker, 1)
        return before

    try:
        expect(b'@@P@@ ')
        os.write(fd, b'set -b\n')
        expect(b'@@P@@ ')
        line = f'{CLI} with --job w --holder alice x.md -- python3 {script} {base / "identity"}'
        if mode == 'suspend':
            os.write(fd, line.encode() + b'\n')
            expect(b'TERMINAL READY')
            identity = json.loads((base / 'identity').read_text())
            assert os.tcgetpgrp(fd) == identity['group'], 'the foreground command does not own the terminal'
            os.write(fd, b'\x1a')
            expect(b'@@P@@ ')
        else:
            # In the background the command's read stops it with SIGTTIN, and the wrapper stops with it.
            os.write(fd, line.encode() + b' &\n')
            expect(b'TERMINAL READY')
            identity = json.loads((base / 'identity').read_text())
        # The caller can regain its prompt before delivering an asynchronous
        # notification. Query the stopped job after Bash observes its status.
        os.write(fd, b'wait %1; jobs -s; echo JOBS-$((2+3))\n')
        stopped = expect(b'JOBS-5')
        assert b'Stopped' in stopped, ('caller did not see the stopped job', stopped)
        expect(b'@@P@@ ')
        os.write(fd, b'echo ALIVE-$((2+3))\n')
        expect(b'ALIVE-5')
        expect(b'@@P@@ ')
        assert os.tcgetpgrp(fd) == pid, 'the stopped wrapper kept the terminal from the caller\'s shell'
        assert invoke(env, 'list').stdout, 'a stopped command released its reservation'
        os.write(fd, b'fg\n')
        os.write(fd, b'resumed\n')
        expect(b'TERMINAL INPUT:resumed')
        expect(b'@@P@@ ')
        os.write(fd, b'echo RC-$?\n')
        expect(b'RC-17')
        expect(b'@@P@@ ')
        assert os.tcgetpgrp(fd) == pid, 'the wrapper did not return the terminal to its caller'
        os.write(fd, b'exit\n')
        while True:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                break
            if not chunk:
                break
        os.waitpid(pid, 0)
        pid = None
        assert not invoke(env, 'list').stdout, 'the reservation outlived the command'
        path = Path(f'/proc/{identity["child"]}/stat')
        assert not path.exists() or path.read_text().rsplit(')', 1)[1].split()[0] == 'Z', 'descendant outlived the wrapper'
    finally:
        if pid is not None:
            groups = {pid}
            if (base / 'identity').exists():
                groups.add(json.loads((base / 'identity').read_text())['group'])
            for group in groups - {os.getpgrp()}:
                try:
                    os.killpg(group, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            os.waitpid(pid, 0)
        os.close(fd)


def terminal_background(base):
    env = setup(base)
    command_fifos(base)
    with adopt_fixture_orphans():
        run_background_terminal(base, env)


def run_background_terminal(base, env):
    pid, fd = pty.fork()
    if pid == 0:
        process, _ = start(base, env, background=True, wait_ready=False)
        process.communicate()
        os._exit(process.returncode)
    try:
        with open_ready(base / 'ready') as events:
            await_ready(events, pid)
        assert os.tcgetpgrp(fd) == pid, 'background wrapper stole the controlling terminal'
        release_command(base / 'gate')
        status = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOWAIT)
        assert (status.si_code, status.si_status) == (os.CLD_EXITED, 0), status
        assert not invoke(env, 'list').stdout
    finally:
        try:
            try:
                reap_background_session(pid)
            finally:
                os.waitpid(pid, 0)
        finally:
            os.close(fd)


def terminal_background_late_fork(_base):
    # The first adopted parent exits during cleanup, leaving a child that
    # wasn't present when the reaper discovered that parent.
    with ExitStack() as stack:
        stack.enter_context(adopt_fixture_orphans())
        release, writer = os.pipe()
        events, publish = os.pipe()
        for fd in (writer, events):
            stack.callback(os.close, fd)
        session = os.fork()
        if session == 0:
            os.close(writer)
            os.close(events)
            os.setsid()
            if os.fork() == 0:
                os.write(publish, b'ready')
                os.read(release, 1)
                child = os.fork()
                if child == 0:
                    os.close(publish)
                    signal.pause()
                else:
                    os.write(publish, child.to_bytes(4, 'big'))
                os._exit(0)
            os._exit(0)

        os.close(release)
        os.close(publish)
        late_child = None
        kill = os.kill

        def fork_during_cleanup(pid, sig):
            nonlocal late_child
            if pid != session and late_child is None:
                os.write(writer, b'!')
                child = int.from_bytes(os.read(events, 4), 'big')
                late_child = os.pidfd_open(child)
                stack.callback(os.close, late_child)
                os.waitid(os.P_PID, pid, os.WEXITED | os.WNOWAIT)
            kill(pid, sig)

        try:
            assert os.read(events, 5) == b'ready'
            with patch.object(os, 'kill', side_effect=fork_during_cleanup):
                reap_background_session(session)
            assert late_child is not None and select.select([late_child], [], [], 0)[0]
        finally:
            reap_background_session(session)
            os.waitpid(session, 0)


def terminal_background_incomplete_records(base):
    original_wait = await_ready
    primary = AssertionError('injected after command readiness')
    with ExitStack() as handles:
        owned = {}
        session_pid = None

        def interrupt(ready, session):
            nonlocal session_pid
            session_pid = session
            original_wait(ready, session)
            identity = json.loads((base / 'identity').read_text())
            wrapper = int(Path(f'/proc/{session}/task/{session}/children').read_text())
            for name, pid in {'session': session, 'wrapper': wrapper, 'command': identity['pid'],
                              'child': identity['child'], 'supervisor': identity['supervisor']}.items():
                handle = os.pidfd_open(pid)
                handles.callback(os.close, handle)
                owned[name] = handle
            (base / 'identity').write_text('{"group":')
            (base / 'wrapper.pid').write_text('')
            raise primary

        try:
            with patch.dict(globals(), await_ready=interrupt):
                try:
                    terminal_background(base)
                except AssertionError as error:
                    assert error is primary
                else:
                    raise AssertionError('expected fixture interruption')
            for name, handle in owned.items():
                assert select.select([handle], [], [], 0)[0], f'{name} survived fixture cleanup'
        finally:
            for handle in owned.values():
                try:
                    signal.pidfd_send_signal(handle, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            if session_pid is not None:
                try:
                    os.waitpid(session_pid, 0)
                except ChildProcessError:
                    pass


def exported_monitor(base):
    """git-stunts/locks#255: a job-control caller that exports SHELLOPTS with `monitor`.

    The Bash fallback disables monitor in its command shell, so an exported SHELLOPTS cannot move the command
    into a background group. The Rust preview starts the command directly and passes through the caller's
    SHELLOPTS. Measure the launched Bash's monitor option for the reference or when the caller selects
    LOCKS_TEST_EXPECT_MONITOR=on or off. Other candidates run the original terminal and release probe.
    """
    with adopt_fixture_orphans():
        run_exported_monitor(base)


def run_exported_monitor(base):
    env = setup(base)
    env.update(TERM='dumb')
    script = base / 'terminal.py'
    script.write_text("""import json, os, subprocess, sys
from pathlib import Path
child = subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()'])
identity = Path(sys.argv[1])
staged = identity.with_suffix('.next')
staged.write_text(json.dumps({'pid': os.getpid(), 'child': child.pid, 'group': os.getpgrp()}))
staged.replace(identity)
print('TERMINAL READY', flush=True)
print('TERMINAL INPUT:' + input(), flush=True)
sys.exit(17)
""")
    expected_monitor = os.environ.get('LOCKS_TEST_EXPECT_MONITOR')
    if expected_monitor is None and Path(CLI).samefile(REFERENCE):
        expected_monitor = 'off'
    assert expected_monitor in (None, 'on', 'off'), 'LOCKS_TEST_EXPECT_MONITOR must be on or off'
    options = base / 'shell-options'
    command = ['python3', str(script), str(base / 'identity')]
    if expected_monitor is not None:
        # Read Bash's startup options before exec keeps the command in the same process.
        command[:0] = ['bash', '--norc', '--noprofile', '-c', 'printf "%s\\n" "$-" > "$1"; shift; exec "$@"',
                       'command', str(options)]
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.execvpe('bash', ['bash', '--norc', '--noprofile', '-c',
                                'set -m; export SHELLOPTS; "$@"; echo "RC-$?"; read -r line; echo "CALLER-INPUT:$line"',
                                'caller', CLI, 'with', '--job', 'w', '--holder', 'alice', 'x.md', '--', *command], env)
        except (OSError, ValueError) as error:
            print(f'PTY caller setup failed: {error}', file=sys.stderr, flush=True)
        finally:
            os._exit(1)
    output = b''

    def expect(marker):
        nonlocal output
        while marker not in output:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                chunk = b''  # PTY EIO: the caller exited
            assert chunk, ('terminal closed before', marker, output)
            output += chunk
        before, output = output.split(marker, 1)
        return before

    try:
        expect(b'TERMINAL READY')
        identity = json.loads((base / 'identity').read_text())
        owner = os.tcgetpgrp(fd)
        os.write(fd, b'typed\n')
        transcript = expect(b'RC-')
        status = expect(b'\n').strip()
        assert status == b'17', ('wrapper exit status', status, owner, identity, transcript)
        assert owner == identity['group'], ('the command did not own the terminal', owner, identity)
        assert b'TERMINAL INPUT:typed' in transcript, transcript
        assert os.tcgetpgrp(fd) == pid, 'the wrapper did not return the terminal to its caller'
        os.write(fd, b'caller\n')
        expect(b'CALLER-INPUT:caller')
        # Observe exit without releasing the session ID or draining the terminal.
        status = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOWAIT)
        assert (status.si_code, status.si_status) == (os.CLD_EXITED, 0), status
        listing = invoke(env, 'list')
        assert listing.returncode == 0 and not listing.stdout, ('the reservation outlived the command', listing)
        path = Path(f'/proc/{identity["child"]}/stat')
        assert not path.exists() or path.read_text().rsplit(')', 1)[1].split()[0] == 'Z', 'descendant outlived the wrapper'
        if expected_monitor is not None:
            flags = options.read_text().strip()
            assert ('m' in flags) == (expected_monitor == 'on'), (
                'unexpected monitor option in the command Bash', expected_monitor, flags, CLI)
    finally:
        try:
            reap_background_session(pid)
        finally:
            try:
                os.waitpid(pid, 0)
            finally:
                os.close(fd)


def exported_monitor_cleanup(base):
    from unittest.mock import Mock, patch

    caller, descriptor = 4101, 90
    command_group, wrapper_group = 4102, 4103
    (base / 'identity').write_text(json.dumps({
        'child': 4105, 'group': command_group, 'shell_group': command_group, 'wrapper_group': wrapper_group,
    }))

    for caller_exited in (True, False):
        status = b'17' if caller_exited else b'99'
        transcript = b'TERMINAL READY\nTERMINAL INPUT:typed\nRC-' + status + b'\nCALLER-INPUT:caller\n'
        lookup = Mock(return_value=subprocess.CompletedProcess(['list'], 0, 'unexpected reservation', ''))
        fixture_cleanup = Mock()
        with (
            patch.dict(globals(), {'setup': lambda _: {}, 'invoke': lookup}),
            patch.dict(os.environ, {'LOCKS_TEST_EXPECT_MONITOR': 'off'}),
            patch.object(pty, 'fork', return_value=(caller, descriptor)),
            patch.object(os, 'read', side_effect=(transcript, b'')),
            patch.object(os, 'write'),
            patch.object(os, 'tcgetpgrp', side_effect=(command_group, caller)),
            patch.object(os, 'killpg') as stale_group_signal,
            patch.dict(globals(), reap_background_session=fixture_cleanup),
            patch.object(os, 'waitid', return_value=Mock(si_code=os.CLD_EXITED, si_status=0)) as observe,
            patch.object(os, 'waitpid', return_value=(caller, 0)) as reap,
            patch.object(os, 'close') as close,
        ):
            try:
                run_exported_monitor(base)
            except AssertionError as failure:
                expected = 'the reservation outlived the command' if caller_exited else 'wrapper exit status'
                assert expected in str(failure), failure
            else:
                raise AssertionError('the injected fixture failure went undetected')
        stale_group_signal.assert_not_called()
        fixture_cleanup.assert_called_once_with(caller)
        assert observe.call_count == int(caller_exited)
        reap.assert_called_once_with(caller, 0)
        close.assert_called_once_with(descriptor)


def exported_monitor_surviving_child(base):
    # An extra fixture child survives the caller and holds no terminal fds.
    # The recorded command identity does not name this child.
    execute, run = os.execvpe, invoke
    identity = base / 'survivor.pid'
    survivor = None
    failure = AssertionError('injected after monitor caller exit')

    def exec_with_survivor(file, args, env):
        # The PTY caller starts the survivor before exec. Its parent already
        # owns the caller and terminal through the regular fixture cleanup.
        reader, writer = os.pipe()
        child = os.fork()
        if child == 0:
            os.setpgid(0, 0)
            os.close(reader)
            signal.signal(signal.SIGHUP, signal.SIG_IGN)
            for stream in (0, 1, 2):
                os.close(stream)
            os.write(writer, b'r')
            os.close(writer)
            signal.pause()
            os._exit(1)
        os.close(writer)
        with os.fdopen(reader, 'rb') as ready:
            if ready.read(1) != b'r':
                os._exit(1)
        assert os.getpgid(child) == child and child != os.getpgrp()
        identity.write_text(str(child))
        execute(file, args, env)

    def interrupt_after_exit(env, *args):
        nonlocal survivor
        if args == ('list',):
            survivor = os.pidfd_open(int(identity.read_text()))
            raise failure
        return run(env, *args)

    try:
        with patch.object(os, 'execvpe', exec_with_survivor), patch.dict(globals(), invoke=interrupt_after_exit):
            try:
                exported_monitor(base)
            except AssertionError as error:
                assert error is failure, error
            else:
                raise AssertionError('expected interruption after caller exit')
        assert survivor is not None and select.select([survivor], [], [], 0)[0], 'fixture child outlived cleanup'
        try:
            signal.pidfd_send_signal(survivor, 0)
        except ProcessLookupError:
            pass
        else:
            raise AssertionError('fixture child exited without being reaped')
    finally:
        if survivor is not None:
            try:
                signal.pidfd_send_signal(survivor, signal.SIGKILL)
                os.waitid(os.P_PIDFD, survivor, os.WEXITED)
            except (ProcessLookupError, ChildProcessError):
                pass
            os.close(survivor)


def exported_monitor_setup_failure(base):
    with patch.object(os, 'execvpe', side_effect=OSError('injected setup failure')):
        try:
            exported_monitor(base)
        except AssertionError as error:
            assert b'PTY caller setup failed: injected setup failure' in error.args[0][2], error
        else:
            raise AssertionError('the parent accepted a failed PTY launch')


def check_cleanup_generation(baseline, admitted, released):
    assert released not in (baseline, admitted), (baseline, admitted, released)


def publication_boundary(base, mode, weighted=False):
    env = setup(base, weighted)
    shim = base / 'shim'
    shim.mkdir()
    clock = base / 'clock'
    clock.write_text('100')
    git_script = '''#!/usr/bin/python3
import os, subprocess, sys
from pathlib import Path
args = sys.argv[1:]
if 'update-ref' not in args or not os.environ.get('PUBLICATION_GATE'):
    os.execv(os.environ['REAL_GIT'], [os.environ['REAL_GIT'], *args])
count_file = Path(os.environ['PUBLICATION_COUNT'])
count = int(count_file.read_text()) + 1 if count_file.exists() else 1
count_file.write_text(str(count))
data = sys.stdin.read()
def pause():
    gate = Path(os.environ['PUBLICATION_GATE'])
    gate.with_name(gate.name + '.ready').write_text('ready\\n')
    with gate.open() as release:
        release.readline()
selected = count == int(os.environ['PUBLICATION_TARGET'])
if selected and os.environ['PUBLICATION_PHASE'] == 'before':
    pause()
result = subprocess.run([os.environ['REAL_GIT'], *args], input=data, text=True, capture_output=True)
if selected and os.environ['PUBLICATION_PHASE'] == 'after':
    pause()
print(result.stdout, end='')
print(result.stderr, end='', file=sys.stderr)
sys.exit(result.returncode)
'''
    (shim / 'git').write_text(git_script)
    (shim / 'git').chmod(0o755)
    import shutil
    env.pop('GIT_LOCKS_NOW')
    env.update(PATH=str(shim) + os.pathsep + env['PATH'], GIT_LOCKS_CLOCK=str(clock), REAL_GIT=shutil.which('git'))
    gate = base / 'publication'
    ready = base / 'publication.ready'
    os.mkfifo(gate)
    os.mkfifo(ready)
    cleanup_cancel = mode == 'cleanup-cancel'
    during_cleanup = mode in ('cleanup', 'slot-cleanup', 'cleanup-cancel')
    cancelled = mode in ('cancel', 'group-cancel', 'empty-receipt-cancel', 'cleanup-cancel')
    if cleanup_cancel:
        unrelated = invoke(env, 'claim', '--job', 'unrelated', '--holder', 'bob', 'unrelated.md')
        assert unrelated.returncode == 0, unrelated
        tree_command = [env['REAL_GIT'], '--git-dir=' + env['GIT_LOCKS_STORE'], 'ls-tree', '-rz', 'refs/locks/state']

        def authority_entries():
            # The directory tokens remember touched paths even after cleanup.
            entries = {}
            for entry in subprocess.check_output(tree_command).split(b'\0'):
                if entry:
                    metadata, name = entry.split(b'\t', 1)
                    if not name.startswith(b'dirs/'):
                        entries[name] = metadata
            return entries

        unrelated_authority = authority_entries()
        generation = b'sem/gpu/gen'
        baseline_generation = unrelated_authority.pop(generation)
    paused = dict(env, PUBLICATION_GATE=str(gate), PUBLICATION_TARGET='2' if during_cleanup else '1',
                  PUBLICATION_PHASE='before' if during_cleanup else 'after', PUBLICATION_COUNT=str(base / 'count'))
    executable = CLI
    if mode == 'empty-receipt-cancel':
        # Recreate the Bash 4.4 result: Git publishes, TERM reaches the wrapper,
        # and the acquisition returns success with no receipt.
        executable = REFERENCE
        bash_env = base / 'bash-env'
        empty_receipt = base / 'empty-receipt'
        bash_env.write_text(r'''printf() {
    case "${1-}:${2-}" in
        '%s\n:{"event":"acquired",'*)
            : >"${EMPTY_RECEIPT_MARKER}"
            kill -TERM "$$"
            return 0 ;;
        '%s\n:{"event":"claimed",'*)
            return 0 ;;
    esac
    builtin printf "$@"
}
''')
        paused.update(BASH_ENV=str(bash_env), EMPTY_RECEIPT_MARKER=str(empty_receipt))
    ran = base / 'ran'
    claims = ['--sem', 'gpu*2', '--sem', 'auxiliary'] if weighted else ['--sem', 'gpu']
    process = subprocess.Popen([executable, 'with', '--job', 'w', '--holder', 'alice', '--ttl', '5', *claims,
                                'x.md', '--', 'touch', str(ran)], env=paused, text=True,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    release = open_ready(gate)
    try:
        with open_ready(ready) as events:
            await_ready(events, process.pid)
        # Admission has published both resources. In the cleanup cases, its
        # second publication is held before Git can remove them.
        tree = subprocess.check_output([env['REAL_GIT'], '--git-dir=' + env['GIT_LOCKS_STORE'],
                                        'ls-tree', '-r', '--name-only', 'refs/locks/state'], text=True).splitlines()
        assert 'jobs/w' in tree and 'sem/gpu/slots/w' in tree, tree
        if weighted:
            assert 'sem/auxiliary/slots/w' in tree, tree
            assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 2
        if mode == 'expired':
            # A reader opened before publication still owns the complete earlier sample.
            with clock.open() as earlier:
                advance_clock(clock, 105)
                assert earlier.read() == '100', 'updating the test clock changed an already-open sample'
            assert clock.read_text() == '105', 'a new reader did not see the complete next clock sample'
        elif mode in ('superseded', 'cleanup'):
            assert invoke(env, 'claim', '--job', 'w', '--holder', 'bob', 'x.md').returncode == 0
        elif mode in ('slot-superseded', 'slot-cleanup'):
            assert invoke(env, 'sem', 'release', 'gpu', '--job', 'w').returncode == 0
            replacement = invoke(env, 'sem', 'acquire', 'gpu', '--job', 'w', '--holder', 'bob')
            assert replacement.returncode == 0, replacement
            replacement_record = json.loads(replacement.stdout)['record']
        elif mode == 'cancel':
            process.send_signal(signal.SIGTERM)
        elif mode == 'group-cancel':
            os.killpg(process.pid, signal.SIGTERM)
        assert ran.exists() == during_cleanup
        if cleanup_cancel:
            assert process.poll() is None, 'wrapper exited before cleanup was released'
            admitted_generation = authority_entries()[generation]
            process.send_signal(signal.SIGTERM)
        os.write(release.fileno(), b'go\n')
        out, err = process.communicate()
        assert process.returncode == (143 if cancelled else 125) and not out, (process.returncode, out, err)
        if mode == 'empty-receipt-cancel':
            assert empty_receipt.exists(), 'the fixture did not suppress the acquisition receipt'
        events = rows(err)
        if mode == 'empty-receipt-cancel':
            assert [row['event'] for row in events] == ['released', 'released'], events
        if cleanup_cancel:
            releases = [row for row in events if row['event'] == 'released']
            assert len(releases) == 2 and all(row['job'] == 'w' for row in releases), events
            assert {row.get('semaphore') for row in releases} == {None, 'gpu'}, events
            assert all(row['event'] in ('acquired', 'claimed', 'released') for row in events), events
            after_cleanup = authority_entries()
            released_generation = after_cleanup.pop(generation)
            for reused in ('baseline', 'admitted'):
                with TestCase().assertRaises(AssertionError):
                    check_cleanup_generation('baseline', 'admitted', reused)
            check_cleanup_generation(baseline_generation, admitted_generation, released_generation)
            assert after_cleanup == unrelated_authority, (unrelated_authority, after_cleanup)
            doctor = invoke(env, 'doctor')
            assert doctor.returncode == 0 and rows(doctor.stdout)[-1]['healthy'], doctor
        if not cancelled:
            losses = [row for row in events if row['event'] == 'lost']
            assert len(losses) == (2 if mode == 'expired' else 1), events
            assert all(row['command_status'] == (0 if during_cleanup else None) for row in losses), events
        assert ran.exists() == during_cleanup, 'lost admission launched the command'
        gpu = json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)
        if mode in ('slot-superseded', 'slot-cleanup'):
            assert gpu['live'] == 1 and gpu['slots'][0]['record'] == replacement_record, gpu
            assert losses[0]['semaphore'] == 'gpu' and losses[0]['reason'] == 'superseded', losses
        else:
            assert gpu['live'] == 0, gpu
        if weighted:
            assert json.loads(invoke(env, 'sem', 'show', 'auxiliary').stdout)['live'] == 0
        if mode in ('superseded', 'cleanup'):
            assert json.loads(invoke(env, 'show', '--job', 'w').stdout)['holder'] == 'bob'
        elif not cleanup_cancel:
            assert not invoke(env, 'list').stdout
    finally:
        stop(process, base)
        release.close()



def admission_race(base, kind):
    weighted = kind == 'weighted'
    env = setup(base, weighted)
    racers = []
    with ExitStack() as events:
        try:
            for name in ('a', 'b'):
                directory = base / name
                directory.mkdir()
                read_gate = directory / 'read'
                read_ready = directory / 'read.ready'
                os.mkfifo(read_ready)
                observed_read = events.enter_context(open_ready(read_ready))
                process, command_gate = start(directory, dict(env, GIT_LOCKS_PAUSE_AFTER_READ=str(read_gate)),
                                              kind, wait_ready=False)
                racers.append((directory, process, read_gate, command_gate, observed_read))
            for _, process, _, _, observed_read in racers:
                await_ready(observed_read, process.pid)
            notifications = {}
            for directory, process, read_gate, command_gate, _ in racers:
                started = events.enter_context(open_ready(directory / 'ready'))
                exited = events.enter_context(os.fdopen(os.pidfd_open(process.pid), 'rb'))
                notifications[started] = (True, process, command_gate)
                notifications[exited] = (False, process, command_gate)
                read_gate.touch()
            winner = loser = None
            winner_gate = None
            while winner is None or loser is None:
                readable, _, _ = select.select(list(notifications), [], [])
                for event in readable:
                    started, process, gate = notifications.pop(event)
                    if started:
                        assert event.read(len(b'ready\n')) == b'ready\n'
                        assert winner is None, 'both racing wrappers started commands for one job'
                        winner, winner_gate = process, gate
                    else:
                        assert loser is None, 'neither racing wrapper held the job'
                        loser = process
            assert winner is not loser, 'the admitted wrapper exited with its command still held'
            out, err = loser.communicate()
            assert loser.returncode == 1 and not out and rows(err)[0]['reason'] == 'active', (loser.returncode, out, err)
            if weighted:
                assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 2
                assert json.loads(invoke(env, 'sem', 'show', 'auxiliary').stdout)['live'] == 1
            release_command(winner_gate)
            out, err = winner.communicate()
            assert winner.returncode == 0 and not out, (winner.returncode, out, err)
            rows(err)
            assert not invoke(env, 'list').stdout
            assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0
        finally:
            for directory, process, _, _, _ in racers:
                stop(process, directory)


def weighted_race_loses_late_capacity(base):
    env = setup(base, weighted=True)
    read_gate = base / 'read'
    ready = base / 'read.ready'
    os.mkfifo(ready)
    marker = base / 'disallowed'
    command = [CLI, 'with', '--job', 'w', '--holder', 'alice', '--sem', 'gpu*2',
               '--sem', 'auxiliary', 'x.md', '--', 'touch', str(marker)]
    process = subprocess.Popen(command, env=dict(env, GIT_LOCKS_PAUSE_AFTER_READ=str(read_gate)),
                               text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               start_new_session=True)
    try:
        with open_ready(ready) as events:
            await_ready(events, process.pid)
            occupied = invoke(env, 'sem', 'acquire', 'auxiliary', '--job', 'blocker', '--holder', 'bob')
            assert occupied.returncode == 0, occupied
            root = ['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'rev-parse', 'refs/locks/state']
            occupied_root = subprocess.check_output(root)
            read_gate.touch()
            out, err = process.communicate()
        assert process.returncode == 1 and not out and not marker.exists(), (process.returncode, out, err)
        refusal = rows(err)[0]
        assert refusal['reason'] == 'capacity' and refusal['semaphore'] == 'auxiliary', refusal
        assert subprocess.check_output(root) == occupied_root
        assert not invoke(env, 'list').stdout
        assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0
    finally:
        read_gate.touch()
        stop(process, base)


def case(label, body):
    global checks
    if sys.argv[1:] and not any(fnmatch.fnmatchcase(label, pattern) for pattern in sys.argv[1:]):
        return
    print(f'RUN wrapper ({label})', flush=True)
    try:
        with tempfile.TemporaryDirectory(prefix='locks-wrapper-') as tmp:
            body(Path(tmp))
        checks += 1
        print(f'PASS {label}', flush=True)
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        failures.append((label, str(error)))
        print(f'FAIL wrapper ({label}): {error}', flush=True)


case('fixture cleanup after wrapper exit', cleanup_after_wrapper_exit)
case('shared command setup failure before full identity', interrupted_shared_command_setup)
case('probe readiness or wrapper exit', probe_ready_or_exit)
case('probe ungated launch', probe_ungated_launch)
case('probe condition selection', probe_condition_selection)
for kind in ('path', 'sem'):
    for mode in ('expired', 'missing', 'superseded'):
        case(f'{kind} lost {mode}', lambda base, k=kind, m=mode: lost(base, k, m))
case('both expired', lambda base: lost(base, 'both', 'expired'))
case('lost preserves command failure', lambda base: lost(base, 'path', 'missing', 17))
case('command 125 still reports loss', lambda base: lost(base, 'path', 'missing', 125))
for sig in (signal.SIGTERM, signal.SIGINT):
    case(f'forward signal {sig}', lambda base, s=sig: cancelled(base, s))
case('terminate stubborn group', lambda base: cancelled(base, signal.SIGTERM, True))
for kind in ('path', 'sem', 'both'):
    case(f'active job {kind}', lambda base, k=kind: active_name(base, k))
case('cleanup fails', cleanup_error)
case('atomic resources while waiting', atomic_wait)
for kind in ('path', 'sem', 'both', 'weighted'):
    case(f'stale admission race {kind}', lambda base, k=kind: admission_race(base, k))
case('stdin and command status', pass_through)
for nounset, pipefail in ((False, False), (True, False), (False, True), (True, True)):
    case(f'exported SHELLOPTS nounset={nounset} pipefail={pipefail}',
         lambda base, n=nounset, p=pipefail: caller_shell_options(base, True, n, p))
case('unexported SHELLOPTS leaves command defaults', lambda base: caller_shell_options(base, False, True, True))
for exported in (False, True):
    case(f'unset application variables with SHELLOPTS exported={exported}',
         lambda base, e=exported: caller_shell_options(base, e, False, False, application_exported=False))
case('command exit statuses', command_statuses)
for kind in UNSTARTABLE:
    case(f'unstartable command {kind}', lambda base, k=kind: unstartable(base, k))
for kind in ('long missing path', 'overlong component', 'symlink loop', 'symlink loop in parent',
             'dangling chain', 'missing interpreter', 'missing interpreter on PATH',
             'missing interpreter with long argument', 'missing interpreter named dash', 'missing interpreter in nested script', 'missing interpreter in six scripts', 'unsearchable parent'):
    case(f'launcher diagnostic {kind}', lambda base, k=kind: launch_diagnostic(base, k))
if Path(CLI).samefile(REFERENCE):
    case('application command names on PATH', application_names_on_path)
    case('missing interpreter with noexec scratch', missing_interpreter_with_noexec_scratch)
    case('missing interpreter text file busy', missing_interpreter_text_file_busy)
case('wrapped command owns diagnostic text', command_owns_diagnostic)
case('remaining command group stops before cleanup', leftover_child)
case('blocked SIGCHLD in the caller', blocked_child_signal)
case('launch fails closed', launch_error)
case('failing ps preserves the terminal ownership contract', ps_fails)
case('denied ps still runs the command', ps_denied_runs)
case('missing ps still runs the command', lambda base: ps_denied_runs(base, 'exit 127\n'))
case('denied ps preserves the terminal ownership contract', ps_denied_terminal)
case('denied ps cleanup before group publication', interrupted_terminal_before_identity)
case('denied ps terminal child exits on exec failure', denied_terminal_exec_failure)
case('denied ps preserves command status', ps_denied_status)
case('denied ps still forwards INT', ps_denied_interrupt)
case('terminal background late fork', terminal_background_late_fork)
case('terminal background incomplete records', terminal_background_incomplete_records)
case('terminal background ownership', terminal_background)
for mode in ('input', 'interrupt', 'terminate', 'suspend', 'caller', 'redirected'):
    case(f'terminal {mode}', lambda base, m=mode: terminal(base, m))
case('terminal input typed ahead', terminal_typed_ahead)
case('interactive ctrl-z then fg', lambda base: interactive_job(base, 'suspend'))
case('interactive background then fg', lambda base: interactive_job(base, 'background'))
case('child setpgid warning: ctrl-z and fg keep the shell terminal', suspended_shell_keeps_terminal)
case('exported SHELLOPTS monitor keeps the command in the foreground', exported_monitor)
case('exported monitor cleans up its session after caller exit', exported_monitor_cleanup)
case('exported monitor detects forked caller setup failure', exported_monitor_setup_failure)
case('exported monitor reaps a surviving fixture child', exported_monitor_surviving_child)
for mode in ('expired', 'superseded', 'cancel', 'group-cancel', 'cleanup', 'cleanup-cancel'):
    case(f'publication boundary {mode}', lambda base, m=mode: publication_boundary(base, m))
case('publication boundary cancelled with an empty receipt', lambda base: publication_boundary(base, 'empty-receipt-cancel'))
for mode in ('slot-superseded', 'cancel', 'slot-cleanup'):
    case(f'weighted publication boundary {mode}', lambda base, m=mode: publication_boundary(base, m, weighted=True))
case('weighted stale admission refuses late capacity', weighted_race_loses_late_capacity)
print(f'wrapper lifecycle: {checks} cases passed; {len(failures)} failed')
assert checks or failures, 'no cases matched the requested patterns'
assert not failures, failures
