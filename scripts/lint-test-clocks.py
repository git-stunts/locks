#!/usr/bin/env python3
"""Report wall-clock operations in test sources, including comments and strings."""

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TIME_FUNCTIONS = r'monotonic|time|sleep|perf_counter'
TIME_IMPORT = re.compile(r'\bfrom\s+time\s+import\s*(?P<names>\([^)]*\)|[^;\n]+)')
TIME_MEMBER = re.compile(rf'(?:\A|,)\s*\(?\s*(?P<function>{TIME_FUNCTIONS})\b')
MODULE_ALIAS = re.compile(
    r'\bimport[ \t]+(?:[\w.]+(?:[ \t]+as[ \t]+\w+)?[ \t]*,[ \t]*)*'
    r'(?P<module>time|datetime)[ \t]+as[ \t]+(?P<alias>\w+)'
)
DATETIME_CLASS_ALIAS = re.compile(r'\bfrom\s+datetime\s+import\s*\(?\s*datetime\s+as\s+(?P<alias>\w+)')
OPERATIONS = (
    (re.compile(r'\btimeout[ \t]*=(?!=)'), 'timeout='),
    (re.compile(r'''(?<![\w./-])(?:[\w./-]*/)?sleep["']?[ \t]+(?=[+0-9.$"'\-]|infinity\b)'''), 'sleep'),
    (re.compile(r'''[\[,(][ \t]*["'](?:[\w./-]*/)?sleep["'][ \t]*,'''), 'sleep'),
    (re.compile(r'''(?<![\w./-])(?:[\w./-]*/)?date["']?(?:[ \t]+-[\w-]+)*[ \t]+["']?\+%s\b'''), 'date +%s'),
    (re.compile(r'''[\[,(][ \t]*["'](?:[\w./-]*/)?date["'][ \t]*,[ \t]*["']\+%s\b'''), 'date +%s'),
)


def violations(source):
    # Match source text deliberately. Test fixtures often embed executable
    # Python or shell in string literals, and comments follow the same rule.
    modules = {'time': {'time'}, 'datetime': {'datetime'}}
    for match in MODULE_ALIAS.finditer(source):
        modules[match['module']].add(match['alias'])
    datetime_classes = {'datetime'} | {match['alias'] for match in DATETIME_CLASS_ALIAS.finditer(source)}
    time_module = '|'.join(map(re.escape, sorted(modules['time'])))
    datetime_module = '|'.join(map(re.escape, sorted(modules['datetime'])))
    datetime_class = '|'.join(map(re.escape, sorted(datetime_classes)))

    results = set()
    for pattern, label in OPERATIONS:
        for match in pattern.finditer(source):
            results.add((source.count('\n', 0, match.start()) + 1, label))
    for match in re.finditer(rf'\b(?:{time_module})\s*\.\s*(?P<function>{TIME_FUNCTIONS})\b', source):
        results.add((source.count('\n', 0, match.start()) + 1, f'time.{match["function"]}'))
    for match in re.finditer(rf'\b(?:(?:{datetime_module})\s*\.\s*datetime|{datetime_class})\s*\.\s*now\b', source):
        results.add((source.count('\n', 0, match.start()) + 1, 'datetime.now'))
    for match in TIME_IMPORT.finditer(source):
        for member in TIME_MEMBER.finditer(match['names']):
            position = match.start('names') + member.start('function')
            results.add((source.count('\n', 0, position) + 1, f'time.{member["function"]}'))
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
