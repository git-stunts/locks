#!/usr/bin/env python3
"""Run the input contract catalogue against bin/git-locks and check docs/contract.md against it (#169).

Each fixture in test/input-contract.json states the contract's outcome. Where the Bash reference departs,
the fixture names the deliberate-difference rows that permit each departing key, and this test checks the
merged outcome instead. A departure with no register row fails, and so does a register row that no longer
describes a departure. The lease clock comes from GIT_LOCKS_NOW; no fixture waits (every --wait is 0 or refused
before admission), and nothing here sleeps, polls or measures time.

With LOCKS_TEST_CANDIDATE set (test/candidate.py), the catalogue runs against that candidate, such as the Rust
preview (#68), and every fixture must meet its contract outcome: register rows describe the Bash reference only.
Fixture setup still runs bin/git-locks. A fixture whose contract outcome is success may instead get the
preview's "not available in this preview" usage error, with no store effect, for a command whose port has
not merged; the run counts those. Every refused fixture without setup also runs once more with no
GIT_LOCKS_STORE and GIT_LOCKS_HOME naming a directory that does not exist, which must still not exist after.
"""
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import copy
import json
import os
import re
import tempfile

import jsonschema
from candidate import CANDIDATE, CLI, REFERENCE, common_with_help

CATALOGUE = json.loads((ROOT / 'test/input-contract.json').read_text())
CONTRACT_DOC = ROOT / 'docs/contract.md'
SCHEMA = json.loads((ROOT / 'schema/git-locks.schema.json').read_text())
VALIDATOR = jsonschema.Draft202012Validator(SCHEMA)
BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
KINDS = {'ok', 'usage-error', 'usage-object', 'help', 'store-write', 'command-not-found'}
OUTCOME_KEYS = {'kind', 'names', 'store', 'fields', 'stdout_lines'}
DIAGNOSTIC_LIMIT = 512  # bytes, besides any argument value the diagnostic quotes
# Acceptance of #169: the catalogue must keep these boundary names and argument errors.
REQUIRED = ['F-job-dotdot', 'F-job-dot-lock', 'F-job-trailing-dot', 'F-job-256-bytes', 'F-job-case-distinct',
            'F-sem-name-dot-lock', 'F-sem-name-dotdot', 'F-claim-no-paths', 'F-sem-no-subcommand', 'F-with-no-dashdash']
COMMANDS = ['claim', 'batch', 'release', 'check', 'list', 'sweep', 'store', 'show', 'ttl', 'extend', 'with',
            'sem', 'doctor', 'migrate', 'recover', 'gc', 'version', 'schema', 'help']
POLICY_CHANGES = ['a new optional flag', 'a new event', 'a new field on an existing event', 'removing an event',
                  'narrowing the name grammar', 'changing an exit status']

failures = []
checks = 0


def check(label, condition):
    global checks
    checks += 1
    print(('PASS ' if condition else 'FAIL ') + label)
    if not condition:
        failures.append(label)


def lines(data):
    return [line for line in data.decode('utf-8', 'surrogateescape').split('\n') if line]


def store_state(store):
    """None when no store exists, else every ref with its object ID."""
    if not store.exists():
        return None
    return subprocess.run(['git', '--git-dir=' + str(store), 'for-each-ref', '--format=%(refname) %(objectname)'],
                          check=True, capture_output=True).stdout


def run_fixture(fixture, full_usage, home_only=False):
    """Run one fixture in a fresh scratch store and return what happened. With home_only, the store is not
    selected by GIT_LOCKS_STORE but would be the default under a GIT_LOCKS_HOME that does not exist."""
    with tempfile.TemporaryDirectory(prefix='git-locks-contract-') as tmp:
        base = Path(tmp)
        subject = base / 'subject'
        subject.mkdir()
        store_name = fixture.get('store_name', 'store.git')
        if not store_name or store_name in ('.', '..') or Path(store_name).name != store_name:
            raise ValueError(f'invalid fixture store name: {store_name!r}')
        store = base / store_name
        locks_home = base / 'locks-home'
        env = dict(BASE, HOME=str(base), GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS='1',
                   GIT_LOCKS_NOW='1000000', LC_ALL='C')
        if home_only:
            del env['GIT_LOCKS_STORE']
            env['GIT_LOCKS_HOME'] = str(locks_home)
        for step in fixture.get('setup', []):
            done = subprocess.run([REFERENCE, *step], env=env, cwd=subject, capture_output=True,
                                  stdin=subprocess.DEVNULL, check=False)
            if done.returncode != 0:
                return {'setup_failed': step, 'detail': done.stderr.decode('utf-8', 'replace')}
        before = store_state(store)
        stdin = fixture.get('stdin')
        done = subprocess.run([CLI, *fixture['args']], env=env, cwd=subject, capture_output=True,
                              input=None if stdin is None else stdin.encode(),
                              stdin=subprocess.DEVNULL if stdin is None else None, check=False)
        after = store_state(store)
        if home_only:
            return {'home_created': locks_home.exists(), 'rc': done.returncode}
    if before is None and after is not None:
        store_effect = 'created'
    elif before == after:
        store_effect = 'unchanged'
    else:
        store_effect = 'changed'
    return {'rc': done.returncode, 'stdout': lines(done.stdout), 'stderr': lines(done.stderr),
            'store': store_effect, 'full_usage': full_usage}


def parse(line):
    try:
        value = json.loads(line)
    except ValueError:
        return None
    return value if isinstance(value, dict) else None


def matches(want, row):
    return row is not None and all((key not in row) if value is None else row.get(key) == value
                                   for key, value in want.items())


def escaped_argument(argument):
    """The reference's JSON spelling of an argument inside its diagnostic."""
    escapes = {'"': r'\"', '\\': r'\\', '\n': r'\n', '\r': r'\r', '\t': r'\t'}
    return ''.join(escapes[char] if char in escapes else
                   f'\\u{ord(char):04x}' if char < ' ' or char == '\x7f' else char
                   for char in argument)


def diagnostic_fits(line, args):
    # Count the value inside either literal apostrophes or JSON-escaped double quotes.
    match = re.search(r'"detail"\s*:\s*"((?:[^"\\]|\\.)*)"', line)
    detail = match[1] if match else ''
    encoded_args = map(escaped_argument, args)
    quoted = max((len(value.encode()) for value in encoded_args
                  if f"'{value}'" in detail or rf'\"{value}\"' in detail), default=0)
    return len(line.encode()) < DIAGNOSTIC_LIMIT + quoted


def problems(expected, observed, args):
    """Every way the observed run departs from the expected outcome; empty when it matches."""
    if 'setup_failed' in observed:
        return [f"setup {observed['setup_failed']} failed: {observed['detail']}"]
    found = []
    rc, out, err = observed['rc'], observed['stdout'], observed['stderr']
    kind = expected['kind']
    if kind == 'command-not-found':
        diagnostics = [line for line in err if parse(line) is None]
        if len(diagnostics) != 1:
            found.append(f'{len(diagnostics)} launcher diagnostics, expected 1 on stderr')
        err = [line for line in err if parse(line) is not None]
    rows = [parse(line) for line in out + err]
    if any(row is None for row in rows):
        found.append('an output line is not a JSON object')
    for row in rows:
        if row is not None and '$schema' in row:  # `schema` prints the schema itself, not an output line
            if row != SCHEMA:
                found.append('schema output differs from schema/git-locks.schema.json')
        elif row is not None:
            try:
                VALIDATOR.validate(row)
            except jsonschema.ValidationError as error:
                found.append(f'schema: {error.message}')
    if kind == 'ok':
        if rc != 0:
            found.append(f'exit {rc}, expected 0')
        if any(row and row.get('event') in ('error', 'usage') for row in rows):
            found.append('an error or usage line')
    elif kind == 'store-write':
        if rc != 2 or out or len(err) != 1 or not matches({'event': 'error', 'reason': kind}, parse(err[0])):
            found.append('expected exit 2 and one store-write error on stderr')
    elif kind == 'command-not-found':
        if rc != 127 or out:
            found.append('expected exit 127 and empty stdout')
    elif kind in ('usage-error', 'usage-object'):
        if rc != 2:
            found.append(f'exit {rc}, expected 2')
        if out:
            found.append('stdout is not empty')
        if len(err) != 1:
            found.append(f'{len(err)} stderr lines, expected 1')
        else:
            row = parse(err[0])
            if kind == 'usage-object':
                if not (row and row.get('event') == 'usage' and row.get('usage') == observed['full_usage']):
                    found.append('stderr is not the whole usage object')
            elif not (row and row.get('event') == 'error' and row.get('reason') == 'usage'):
                found.append('stderr is not one error line with reason usage')
            else:
                if expected.get('names', '') not in row.get('detail', ''):
                    found.append(f"detail does not name {expected.get('names')!r}")
                if not diagnostic_fits(err[0], args):
                    found.append(f'diagnostic is {len(err[0].encode())} bytes')
    elif kind == 'help':
        if rc != 0:
            found.append(f'exit {rc}, expected 0')
        if err:
            found.append('stderr is not empty')
        row = parse(out[0]) if len(out) == 1 else None
        if not (row and row.get('event') == 'usage' and expected.get('names', '') in row.get('usage', '')):
            found.append(f"stdout is not one usage object naming {expected.get('names')!r}")
    store = expected.get('store', None if kind == 'ok' else 'unchanged')
    if store is not None and observed['store'] != store:
        found.append(f"store {observed['store']}, expected {store}")
    if 'stdout_lines' in expected and len(out) != expected['stdout_lines']:
        found.append(f"{len(out)} stdout lines, expected {expected['stdout_lines']}")
    for want in expected.get('fields', []):
        if not any(matches(want, row) for row in rows):
            found.append(f'no line matches {want}')
    return found


def bash_outcome(fixture):
    """The contract outcome merged with the fixture's registered Bash departures."""
    merged = dict(fixture['contract'])
    merged.update({k: v for k, v in fixture.get('bash', {}).items() if k != 'differences'})
    return merged


def not_available(observed):
    """The preview's refusal of a command whose port has not merged: one usage error line naming that, exit 2,
    nothing on stdout and no store effect."""
    rows = [parse(line) for line in observed.get('stderr', [])]
    return (observed.get('rc') == 2 and not observed.get('stdout') and len(rows) == 1 and rows[0] is not None
            and rows[0].get('event') == 'error' and rows[0].get('reason') == 'usage'
            and 'is not available in this preview' in rows[0].get('detail', '')
            and observed.get('store') == 'unchanged')


def verdict(fixture, observed):
    """Problems for one fixture, each prefixed with its ID so a failure names the fixture. A candidate must meet
    the contract outcome; the Bash reference must meet it except where a register row permits a departure."""
    if CANDIDATE:
        if fixture['contract']['kind'] == 'ok' and not fixture.get('required_in_preview') and not_available(observed):
            return []
        found = problems(fixture['contract'], observed, fixture['args'])
    else:
        found = problems(bash_outcome(fixture), observed, fixture['args'])
        if 'bash' in fixture and not problems(fixture['contract'], observed, fixture['args']):
            found.append('the Bash reference now meets the contract; remove the registered difference')
    return [f"{fixture['id']}: {problem}" for problem in found]


def catalogue_shape(fixtures, register):
    """Structural problems in the catalogue itself."""
    found = []
    ids = [f['id'] for f in fixtures]
    found += [f'duplicate fixture {i}' for i in sorted({i for i in ids if ids.count(i) > 1})]
    for fixture in fixtures:
        fid = fixture['id']
        if not re.fullmatch(r'F-[a-z0-9-]+', fid):
            found.append(f'{fid}: malformed fixture ID')
        contract = fixture['contract']
        if contract.get('kind') not in KINDS or set(contract) - OUTCOME_KEYS:
            found.append(f'{fid}: malformed contract outcome')
        bash = fixture.get('bash')
        if bash is None:
            continue
        rows = bash.get('differences', [])
        departing = set(bash) - {'differences'}
        if not rows or not departing:
            found.append(f'{fid}: a Bash departure needs both register rows and departing keys')
        for row in rows:
            if row not in register:
                found.append(f'{fid}: unregistered difference {row}')
        permitted = {key for row in rows for key in register.get(row, [])}
        for key in sorted(departing - permitted):
            found.append(f'{fid}: departing key {key} is not permitted by {rows}')
        for row in rows:
            if row in register and not departing & set(register[row]):
                found.append(f'{fid}: {row} is cited but permits none of its departing keys')
        default_store = None if contract.get('kind') == 'ok' else 'unchanged'
        for key in sorted(departing):
            if bash[key] == contract.get(key, default_store if key == 'store' else None):
                found.append(f'{fid}: departing key {key} equals the contract')
    for row in register:
        if not any(row in f.get('bash', {}).get('differences', []) for f in fixtures):
            found.append(f'register row {row} is used by no fixture')
    return found


def section(text, heading):
    parts = re.split(r'^## ', text, flags=re.MULTILINE)
    for part in parts[1:]:
        title, _, body = part.partition('\n')
        if title.strip() == heading:
            return body
    return None


def table_rows(body):
    """Body rows of every table in a section, without each table's header and separator."""
    rows, position = [], 0
    for line in body.splitlines():
        position = position + 1 if line.startswith('|') else 0
        if position > 2:
            rows.append(line)
    return rows


def document_checks(fixtures, register, synopses):
    if not CONTRACT_DOC.exists():
        check('docs/contract.md exists', False)
        return
    text = CONTRACT_DOC.read_text()
    headings = ['Synopses', 'Key grammar', 'Argument diagnostics', 'Version and upgrade policy',
                'Deliberate differences from the Bash reference']
    bodies = {h: section(text, h) for h in headings}
    for heading, body in bodies.items():
        check(f'contract has section {heading}', body is not None)
    if any(body is None for body in bodies.values()):
        return
    cited = set(re.findall(r'`(F-[a-z0-9-]+)`', text))
    ids = {f['id'] for f in fixtures}
    for fid in sorted(cited - ids):
        check(f'contract cites existing fixture {fid}', False)
    for fid in sorted(ids - cited):
        check(f'contract cites fixture {fid}', False)
    check('every contract citation names a catalogue fixture', cited <= ids)
    check('the contract cites every catalogue fixture', ids <= cited)
    for heading in ('Key grammar', 'Argument diagnostics'):
        rows = table_rows(bodies[heading])
        check(f'{heading} has rule rows', bool(rows))
        for row in rows:
            check(f'{heading} rule cites a fixture: {row[:60]}', bool(re.search(r'`F-[a-z0-9-]+`', row)))
    documented = {re.match(r'\| ([DX]\d+) \|', row).group(1)
                  for row in table_rows(bodies['Deliberate differences from the Bash reference'])
                  if re.match(r'\| ([DX]\d+) \|', row)}
    check('the register table lists exactly the catalogue rows', documented == set(register))
    for row in table_rows(bodies['Deliberate differences from the Bash reference']):
        cells = [cell.strip() for cell in row.strip('|').split('|')]
        check(f'register row {cells[0]} states a reason', len(cells) >= 4 and all(cells))
    policy = table_rows(bodies['Version and upgrade policy'])
    for change in POLICY_CHANGES:
        row = next((r for r in policy if change in r.lower()), '')
        check(f'version policy classifies {change}', bool(re.search(r'\b(Additive|Breaking)\b', row)))
    block = re.search(r'```text\n(.*?)```', bodies['Synopses'], flags=re.DOTALL)
    listed = [line for line in (block.group(1).splitlines() if block else []) if line.strip()]
    if CANDIDATE:
        listed = [line.replace(' [--existing-store <path>]', '', 1) if line.startswith('git locks with ')
                  else line for line in listed]
    check('contract lists synopses', bool(listed))
    for line in listed:
        check(f'synopsis equals sub_usage_text: {line[:60]}', line in synopses)
    check('contract lists every synopsis', set(synopses) <= set(listed))


def help_line(*args):
    done = subprocess.run([CLI, *args], capture_output=True, stdin=subprocess.DEVNULL,
                          env=dict(BASE, HOME=tempfile.gettempdir()), check=False)
    assert done.returncode == 0 and not done.stderr, done
    return json.loads(done.stdout)['usage']


full_usage = help_line('help')
# The full usage opens with every synopsis from sub_usage_text, one per line (scripts/generate-help.py).
synopses = [line.strip().removeprefix('usage: ') for line in full_usage.split('\n\n', 1)[0].splitlines()]
check('full usage lists one synopsis per command', len(synopses) == len(COMMANDS))
with_reference, = (line for line in synopses if line.startswith('git locks with '))
# version and schema have no command help in the Bash reference (D5); a candidate meets the contract.
for command in COMMANDS[:-1] if CANDIDATE else COMMANDS[:-3]:
    short = help_line(command, '--help').removeprefix('usage: ')
    if command == 'with':
        short = common_with_help(short, with_reference, candidate=bool(CANDIDATE))
    check(f'{command} --help prints its synopsis', short in synopses)
if CANDIDATE:
    # `git locks schema` is byte for byte the repository schema on one line, as `jq -c .` prints it.
    schema_line = subprocess.run([CLI, 'schema'], capture_output=True, stdin=subprocess.DEVNULL, env=BASE, check=False).stdout
    compact = json.dumps(SCHEMA, separators=(',', ':'), ensure_ascii=False) + '\n'
    check('schema prints the repository schema on one line', schema_line == compact.encode())
fixtures = CATALOGUE['fixtures']
register = CATALOGUE['register']
by_id = {f['id']: f for f in fixtures}

for problem in catalogue_shape(fixtures, register):
    check(problem, False)
check('catalogue is well formed', not catalogue_shape(fixtures, register))
for fid in REQUIRED:
    check(f'catalogue has {fid}', fid in by_id)
check('F-job-256-bytes uses a 256-byte name', len(by_id['F-job-256-bytes']['args'][-1].encode()) == 256)
for fid, difference in [('F-gc-store-dot-lock', 'X20'), ('F-with-shell-builtin', 'X43')]:
    check(f'{fid} exercises {difference}', difference in by_id.get(fid, {}).get('bash', {}).get('differences', []))
for command in ('claim', 'release', 'show', 'ttl', 'extend', 'with', 'sem'):
    check(f'catalogue has a missing value for {command}', any(
        f['id'].startswith(f'F-{command}-') and f['id'].endswith('-missing-value') for f in fixtures))
for command in ('claim', 'batch', 'release', 'check', 'list', 'sweep', 'store', 'show', 'ttl', 'extend', 'with',
                'doctor', 'migrate', 'version', 'schema', 'sem-create', 'sem-acquire', 'sem-release', 'sem-show',
                'sem-list', 'sem-delete'):
    check(f'catalogue has an unknown option for {command}', f'F-{command}-unknown-option' in by_id)

observed = {}
unavailable = []
mode = sys.argv[1:]
if mode not in ([], ['--shared'], ['--renewal']):
    raise SystemExit('usage: test/input-contract.py [--shared | --renewal]')
for fixture in fixtures:
    renewal = 'D7' in fixture.get('bash', {}).get('differences', [])
    if (mode == ['--shared'] and renewal) or (mode == ['--renewal'] and not renewal):
        continue
    observed[fixture['id']] = run_fixture(fixture, full_usage)
    found = verdict(fixture, observed[fixture['id']])
    for problem in found:
        print('  ' + problem)
    check(fixture['id'], not found)
    if CANDIDATE and not_available(observed[fixture['id']]):
        unavailable.append(fixture['id'])
    if CANDIDATE and 'setup' not in fixture and (fixture['contract']['kind'] not in ('ok', 'command-not-found') or not_available(
            observed[fixture['id']])):
        home = run_fixture(fixture, full_usage, home_only=True)
        check(f"{fixture['id']} leaves an absent GIT_LOCKS_HOME absent", not home['home_created'])
if CANDIDATE:
    refused_gc = {'rc': 2, 'stdout': [], 'store': 'unchanged', 'stderr': [
        json.dumps({'event': 'error', 'reason': 'usage', 'detail': 'gc is not available in this preview'})]}
    x20 = by_id['F-gc-store-dot-lock']
    check('an unavailable gc fails the X20 witness', bool(verdict(x20, refused_gc)))
    print(f'{len(unavailable)} success fixtures are not available in this candidate yet: {" ".join(unavailable)}')

# Keep the oversized argument in the invocation but omit it from the observed line.
if escaped := observed.get('F-job-escaped-diagnostic'):
    escaped_case = by_id['F-job-escaped-diagnostic']
    unquoted = dict(escaped, stderr=[
        json.dumps({'event': 'error', 'reason': 'usage', 'detail': 'job id ' + 'x' * 1400}),
    ])
    check('an oversized unquoted diagnostic is rejected',
          any('diagnostic is ' in problem for problem in verdict(escaped_case, unquoted)))
    double_quoted = dict(escaped, stderr=[
        json.dumps({'event': 'error', 'reason': 'usage',
                    'detail': f'job id "{escaped_case["args"][2]}" must match the name grammar'}),
    ])
    check('a double-quoted escaped argument contributes its byte length',
          not verdict(escaped_case, double_quoted))

# A scratch copy with one expected outcome edited must fail, naming the fixture: once for a parity fixture
# (no registered difference), once for a fixture whose registered difference is dropped (for a candidate,
# which ignores the register, whose named argument is changed).
check('F-sem-count-zero is a parity fixture', 'bash' not in by_id['F-sem-count-zero'])
check('F-claim-no-paths is a registered fixture', 'bash' in by_id['F-claim-no-paths'])
for fid, edit in (('F-sem-count-zero', lambda f: f['contract'].update(kind='ok')),
                  ('F-claim-no-paths', (lambda f: f['contract'].update(names='--no-such-option')) if CANDIDATE
                   else (lambda f: f.pop('bash')))):
    if fid not in observed:
        continue
    scratch = copy.deepcopy(by_id[fid])
    edit(scratch)
    found = verdict(scratch, observed[fid])
    check(f'an edited {fid} fails naming it', bool(found) and all(p.startswith(fid + ': ') for p in found))

document_checks(fixtures, register, synopses)
print(f'{checks - len(failures)} passed; {len(failures)} failed')
raise SystemExit(bool(failures))
