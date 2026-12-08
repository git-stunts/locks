#!/usr/bin/env python3
"""Container cleanup reaches detached descendants even after their leader exits."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import os
import runpy
import tempfile

runner = runpy.run_path(str(ROOT / 'scripts/docker-exec.py'))
for leader_exits in (False, True):
    existing = runner['process_ids']()
    leader = subprocess.Popen(['python3', '-c', """import subprocess, sys
child = subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()'],
                     start_new_session=True, stdout=subprocess.DEVNULL)
print(child.pid, flush=True)
if sys.argv[1] == 'False':
    child.wait()
""", str(leader_exits)], start_new_session=True, stdout=subprocess.PIPE, text=True)
    try:
        child = int(leader.stdout.readline())
        assert os.getpgid(child) != leader.pid, 'fixture did not escape its leader group'
        if leader_exits:
            assert leader.wait() == 0
        runner['stop_workload'](existing)
        leader.wait()
        state = Path(f'/proc/{child}/stat')
        assert not state.exists() or state.read_text().rsplit(')', 1)[1].split()[0] == 'Z', 'detached child survived'
    finally:
        runner['stop_workload'](existing)
        leader.wait()
print('Docker resource cleanup: live and exited leaders with detached descendants stopped')

# A counter failure is an enforcement failure even when it is not one of the
# runner's expected quota exceptions. Exercise main's actual cleanup path.
import json

with tempfile.TemporaryDirectory(prefix='locks-monitor-failure-') as tmp:
    evidence = Path(tmp)
    identity = evidence / 'identity'
    main = runner['main']
    globals_ = main.__globals__
    real_measure = globals_['measure']

    def failed_counter():
        real_measure()
        if identity.exists():
            parent, _child = map(int, identity.read_text().split())
            state = Path(f'/proc/{parent}/stat')
            if not state.exists() or state.read_text().rsplit(')', 1)[1].split()[0] == 'Z':
                raise ValueError('injected disk-counter decoding failure')

    globals_['measure'] = failed_counter
    result = main(['python3', '-c', '''import os, subprocess, sys
from pathlib import Path
child = subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()'], start_new_session=True)
identity = Path(sys.argv[1])
ready = identity.with_suffix('.ready')
ready.write_text(f'{os.getpid()} {child.pid}')
ready.rename(identity)
''', str(identity)], evidence)
    assert result == 2
    receipt = json.loads((evidence / 'resources.json').read_text())
    assert receipt['guard_error'] == 'injected disk-counter decoding failure', receipt
    child = int(identity.read_text().split()[1])
    state = Path(f'/proc/{child}/stat')
    assert not state.exists() or state.read_text().rsplit(')', 1)[1].split()[0] == 'Z'
print('Docker resource cleanup: unexpected monitor failure stopped an orphan in another session')
