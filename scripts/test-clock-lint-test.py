#!/usr/bin/env python3
"""Exercise the clock lint against temporary test trees."""

import subprocess
import sys
import tempfile
from pathlib import Path

CHECKER = Path(__file__).with_name('lint-test-clocks.py')


def scan(tree, sources):
    for filename, source in sources.items():
        path = tree / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(source, encoding='utf-8')
    return subprocess.run([sys.executable, str(CHECKER), str(tree / 'test')],
                          text=True, capture_output=True, check=False)


with tempfile.TemporaryDirectory(prefix='git-locks-clock-lint-') as scratch:
    tree = Path(scratch)
    ordinary = {
        'test/fixtures.py': '''import time
from datetime import datetime
from subprocess import run
calls = ['sleep']  # A fake executable's name is not a command.
result = run(['git', 'status'])
''',
        'test/observation/study.py': 'results = time.perf_counter()\n',
        'scripts/benchmark.py': 'start = time.monotonic()\n',
    }
    result = scan(tree, ordinary)
    assert result.returncode == 0 and not result.stderr, result

    cases = {
        'test/new/probe.py': (
            '''import time as clock
from time import (
    monotonic as elapsed,
)
from datetime import datetime as Date
clock.time()
clock.sleep(1)
clock.perf_counter()
Date.now()
from datetime import datetime
# The previous implementation used time.monotonic().
example = 'datetime.now()'
process.communicate(timeout=1)
example = 'subprocess.run([], timeout=1)'
call = ['sleep', '10']
import os, time as tick
tick.monotonic()
from datetime import (datetime as WallDate,)
WallDate.now()
import time as first, datetime as dates
first.monotonic()
dates.datetime.now()
from time import (
    # Keep the alias near its reason.
    perf_counter as observe,
)
from datetime import (timezone, datetime as Sample)
Sample.now()
result = run(['git', 'status'], timeout
 = 3)
result = run(['date', '-u', '+%s'])
''',
            {
                (3, 'time.monotonic'), (6, 'time.time'), (7, 'time.sleep'),
                (8, 'time.perf_counter'), (9, 'datetime.now'), (11, 'time.monotonic'),
                (12, 'datetime.now'), (13, 'timeout='), (14, 'timeout='), (15, 'sleep'),
                (17, 'time.monotonic'), (19, 'datetime.now'), (21, 'time.monotonic'),
                (22, 'datetime.now'), (25, 'time.perf_counter'), (28, 'datetime.now'),
                (29, 'timeout='), (31, 'date +%s'),
            },
        ),
        'test/new/launcher': (
            '''#!/bin/sh
/bin/sleep "$PAUSE"
printf '%s\\n' 'stand-in'
# Old command: date -u '+%s'
'/bin/sleep' +1
"date" +%s
sleep \\\n 1
date -u \\\n +%s
''',
            {(2, 'sleep'), (4, 'date +%s'), (5, 'sleep'), (6, 'date +%s'), (7, 'sleep'), (9, 'date +%s')},
        ),
        'test/new/direct.py': (
            '''from time import time, sleep, perf_counter
from datetime import datetime
stamp = datetime.now()
''',
            {(1, 'time.time'), (1, 'time.sleep'), (1, 'time.perf_counter'), (3, 'datetime.now')},
        ),
    }
    result = scan(tree, {path: source for path, (source, _) in cases.items()})
    assert result.returncode == 1 and not result.stdout, result
    actual = set(result.stderr.splitlines())
    expected = {
        f'{path}:{line}: {pattern}'
        for path, (_, diagnostics) in cases.items()
        for line, pattern in diagnostics
    }
    assert actual == expected, (expected - actual, actual - expected)

print('Test clock lint: fixtures and diagnostics agree')
