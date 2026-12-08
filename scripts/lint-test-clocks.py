#!/usr/bin/env python3
"""Report wall-clock operations in test sources, including comments and strings."""

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TIME_FUNCTIONS = r'monotonic|time|sleep|perf_counter'
FROM_IMPORT = re.compile(r'\bfrom\s+(?P<module>time|datetime)\s+import\s*(?P<names>\([^)]*\)|[^;\n]+)')
IMPORTED_MEMBER = re.compile(
    r'(?:\A|,)\s*\(?(?:[ \t\r\n]|#[^\n]*\n)*'
    r'(?P<name>\w+)(?:[ \t]+as[ \t]+(?P<alias>\w+))?'
)
IMPORT_LIST = re.compile(r'\bimport[ \t]+(?P<names>[^;\n]+)')
MODULE_ALIAS = re.compile(r'(?:\A|,)[ \t]*(?P<module>time|datetime)[ \t]+as[ \t]+(?P<alias>\w+)')
SHELL_SPACE = r'(?:[ \t]|\\\r?\n)+'  # Shell continuations are whitespace between command words.
SOURCE_SPACE = r'(?:\s|\\\r?\n)*'
OPERATIONS = (
    (re.compile(rf'\btimeout{SOURCE_SPACE}=(?!=)'), 'timeout='),
    (re.compile(rf'''(?<![\w./-])(?:[\w./-]*/)?sleep["']?{SHELL_SPACE}(?=[+0-9.$"'\-]|infinity\b)'''), 'sleep'),
    (re.compile(r'''[\[,(]\s*["'](?:[\w./-]*/)?sleep["']\s*,'''), 'sleep'),
    (re.compile(rf'''(?<![\w./-])(?:[\w./-]*/)?date["']?(?:{SHELL_SPACE}["']?-[\w-]+["']?)*{SHELL_SPACE}["']?\+%s\b'''), 'date +%s'),
    (re.compile(r'''[\[,(]\s*["'](?:[\w./-]*/)?date["'](?:\s*,\s*["']-[\w-]+["'])*\s*,\s*["']\+%s\b'''), 'date +%s'),
)


def violations(source):
    # Match source text deliberately. Test fixtures often embed executable
    # Python or shell in string literals, and comments follow the same rule.
    modules = {'time': {'time'}, 'datetime': {'datetime'}}
    for imports in IMPORT_LIST.finditer(source):
        for match in MODULE_ALIAS.finditer(imports['names']):
            modules[match['module']].add(match['alias'])
    datetime_classes = {'datetime'}
    results = set()
    for imports in FROM_IMPORT.finditer(source):
        for member in IMPORTED_MEMBER.finditer(imports['names']):
            name = member['name']
            if imports['module'] == 'time' and name in TIME_FUNCTIONS.split('|'):
                position = imports.start('names') + member.start('name')
                results.add((source.count('\n', 0, position) + 1, f'time.{name}'))
            if imports['module'] == 'datetime' and name == 'datetime' and member['alias']:
                datetime_classes.add(member['alias'])
    time_module = '|'.join(map(re.escape, sorted(modules['time'])))
    datetime_module = '|'.join(map(re.escape, sorted(modules['datetime'])))
    datetime_class = '|'.join(map(re.escape, sorted(datetime_classes)))

    for pattern, label in OPERATIONS:
        for match in pattern.finditer(source):
            results.add((source.count('\n', 0, match.start()) + 1, label))
    for match in re.finditer(rf'\b(?:{time_module})\s*\.\s*(?P<function>{TIME_FUNCTIONS})\b', source):
        results.add((source.count('\n', 0, match.start()) + 1, f'time.{match["function"]}'))
    for match in re.finditer(rf'\b(?:(?:{datetime_module})\s*\.\s*datetime|{datetime_class})\s*\.\s*now\b', source):
        results.add((source.count('\n', 0, match.start()) + 1, 'datetime.now'))
    return sorted(results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tree', nargs='?', type=Path, default=ROOT / 'test')
    tree = parser.parse_args().tree
    if not tree.is_dir():
        parser.error(f'{tree} is not a test directory')
    failed = False
    for path in sorted(tree.rglob('*')):
        relative = path.relative_to(tree)
        # The observation studies measure time by design and are outside the
        # test clock policy. Cache files are generated, not source files.
        if relative.parts[0] == 'observation' or '__pycache__' in relative.parts or not path.is_file():
            continue
        for line, operation in violations(path.read_text(encoding='utf-8')):
            print(f'{tree.name}/{relative.as_posix()}:{line}: {operation}', file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == '__main__':
    sys.exit(main())
