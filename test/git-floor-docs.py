#!/usr/bin/env python3
"""README.md and the Git compatibility evidence must state the floor the matrix tests."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import ast
import re

script = ast.parse((ROOT / 'scripts/git-compatibility.py').read_text())
pins = {}
for node in script.body:
    if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name) and node.targets[0].id == 'FLOOR':
        pins['FLOOR'] = ast.literal_eval(node.value)
    if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name) and node.targets[0].id == 'SOURCES':
        pins['SOURCES'] = {(pins['FLOOR'] if isinstance(key, ast.Name) else ast.literal_eval(key)): ast.literal_eval(value)
                           for key, value in zip(node.value.keys, node.value.values)}
floor = pins['FLOOR']
major, minor, _ = floor.split('.')
checks = 0


def check(condition, detail):
    global checks
    assert condition, detail
    checks += 1


readme = (ROOT / 'README.md').read_text()
advertised = re.findall(r'\*\*Git (\d+\.\d+)\+\*\*', readme)
check(advertised == [f'{major}.{minor}'], f'README.md advertises Git {advertised}; the tested floor is {floor}')
check('docs/git-compatibility.md' in readme, 'README.md does not link the Git compatibility evidence')

evidence = ROOT / 'docs/git-compatibility.md'
check(evidence.is_file(), 'docs/git-compatibility.md is missing')
text = evidence.read_text()
check(re.findall(r'minimum Git CLI is \*\*(\d+\.\d+\.\d+)\*\*', text) == [floor],
      f'docs/git-compatibility.md does not state the minimum {floor} exactly once')
for release, (digest, size, rejects, full) in pins['SOURCES'].items():
    check(f'git-{release}.tar.xz' in text and digest in text, f'evidence omits the pinned source of {release}')
# The 12 command families of docs/native-library-audit.md, each with the exact
# options lib/ passes.
for options in ('rev-parse --path-format=absolute --git-common-dir', 'config --get locks.store',
                'init -q --bare --object-format=sha1 --template=', 'rev-parse --is-bare-repository',
                "for-each-ref --format='%(refname) %(objectname) %(symref)'", 'symbolic-ref --quiet --no-recurse',
                'cat-file -t', 'cat-file --batch', 'hash-object --stdin', 'hash-object --no-filters --stdin-paths',
                'hash-object -w --stdin', 'ls-tree -r', 'read-tree --empty', 'update-index --index-info', 'write-tree',
                'update-ref --no-deref --stdin', '-c core.filesRefLockTimeout=0', '-c core.packedRefsTimeout=0'):
    check(f'`{options}' in text, f'evidence omits the exact options {options!r}')
check(re.search(r'reftable[^\n]*unsupported', text, re.IGNORECASE), 'evidence does not state reftable support')
print(f'Git floor documents: {checks} checks passed (floor {floor})', flush=True)
