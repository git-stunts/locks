#!/usr/bin/env python3
"""The committed child setpgid study (#139) states what its evidence records and publishes no machine-local paths."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import re

STUDY = ROOT / 'docs/studies/child-setpgid'
# Per-user prefixes: a home directory, or macOS's per-user temporary tree, whole or cut short by the probe's
# 120-character argument limit.
LOCAL = re.compile(r'/Users/|/home/[^/\s"]|/private\b|/var/fo')
checks = 0


def check(condition, detail):
    global checks
    assert condition, detail
    checks += 1


for path in sorted(STUDY.rglob('*')):
    if path.is_file():
        for number, line in enumerate(path.read_text().splitlines(), 1):
            found = LOCAL.search(line)
            check(found is None, f'{path.relative_to(ROOT)}:{number} publishes a machine-local path: {found and found.group(0)}')

attempts = {'native': 0, 'docker': 0}
for path in sorted((STUDY / 'evidence').glob('*-report.json')):
    report = json.loads(path.read_text())
    platform = path.name.split('-', 1)[0]
    check(platform in attempts, f'{path.name} names no platform the study counts')
    attempts[platform] += len(report['results'])
    for result in report['results']:
        where = f"{path.name} {result['condition']} attempt {result['attempt']}"
        check(not result['warning_lines'], f'{where} recorded a warning the study says never appeared')
        check('setpgid' not in (result.get('transcript') or ''), f'{where} has setpgid text in its transcript')

outcome = (STUDY / 'README.md').read_text().split('## Outcome', 1)[1].split('\n## ', 1)[0]
check(f"{attempts['native']} native macOS attempts" in outcome,
      f"the study's Outcome does not state the {attempts['native']} native attempts its evidence records")
check(f"{attempts['docker']} Linux Docker attempts" in outcome,
      f"the study's Outcome does not state the {attempts['docker']} Docker attempts its evidence records")
print(f'child setpgid evidence: {checks} checks')
