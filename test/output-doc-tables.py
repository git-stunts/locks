#!/usr/bin/env python3
"""Check the documented output tables against the public JSON Schema."""
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = ROOT / 'schema/git-locks.schema.json'
USAGE = ROOT / 'docs/usage.md'
EXIT_HEADER = '| Exit | Meaning |'
EVENT_HEADER = '| Event or shape | Command, stream and exit status |'
FENCE = re.compile(r' {0,3}(`{3,}|~{3,})(.*)')
INLINE_MARKUP = re.compile(
    r'(?<!`)(?P<ticks>`+)(?!`).*?(?<!`)(?P=ticks)(?!`)|(?P<comment><!--.*?(?:-->|$))'
)


def expected_rows(schema: dict) -> tuple[set[str], dict[str, str]]:
    """Keep each schema shape's command, stream and status association intact."""
    exit_statuses = set()
    events = {}
    for entry in schema['oneOf']:
        name = entry['$ref'].rsplit('/', 1)[1]
        definition = schema['$defs'][name]
        for shape in definition.get('oneOf', [definition]):
            title = shape['title']
            event = shape['properties'].get('event', {}).get('const', title)
            streams = shape['x-stream']
            statuses = shape['x-exit']
            if not streams or streams.keys() != statuses.keys():
                raise ValueError(f'{event} ({title}): x-stream and x-exit must name the same commands')
            routes = {}
            for command, stream in streams.items():
                values = statuses[command]
                if not values:
                    raise ValueError(f'{event} ({title}): x-exit for {command!r} is empty')
                exit_statuses.update(str(value) for value in values if isinstance(value, int))
                routes.setdefault((stream, tuple(values)), []).append(f'`{command}`')
            descriptions = [
                f'{", ".join(commands)}: {stream} ({", ".join(map(str, values))})'
                for (stream, values), commands in routes.items()
            ]
            events.setdefault(event, []).append((title, '; '.join(descriptions)))

    return exit_statuses, {
        f'`{event}`': '<br>'.join(
            f'`{title}` — {routes}' if len(shapes) > 1 or title != event else routes
            for title, routes in shapes
        )
        for event, shapes in events.items()
    }


def visible_lines(document: str) -> list[str]:
    """Mask Markdown fences and HTML comments while retaining line numbers."""
    lines = document.splitlines()
    fence = ''
    in_comment = False
    for index, line in enumerate(lines):
        marker = FENCE.fullmatch(line)
        if fence:
            if marker and marker[1].startswith(fence) and not marker[2].strip():
                fence = ''
            lines[index] = ''
            continue
        if not in_comment and marker and (marker[1][0] == '~' or '`' not in marker[2]):
            fence = marker[1]
            lines[index] = ''
            continue
        if in_comment:
            _, closing, line = line.partition('-->')
            if not closing:
                lines[index] = ''
                continue
            in_comment = False
        parts = []
        cursor = 0
        for markup in INLINE_MARKUP.finditer(line):
            if comment := markup['comment']:
                parts.append(line[cursor:markup.start()])
                cursor = markup.end()
                in_comment = not comment.endswith('-->')
        parts.append(line[cursor:])
        lines[index] = ''.join(parts)
    return lines


def header_cells(line: str) -> list[str]:
    """Read header labels independently of spacing and outer pipes."""
    return [cell.strip() for cell in line.strip().removeprefix('|').removesuffix('|').split('|')]


def read_table(lines: list[str], header: str) -> tuple[dict[str, tuple[int, str]], list[str]]:
    """Read one complete Markdown table and report physical line numbers."""
    expected_header = header_cells(header)
    starts = [index for index, line in enumerate(lines) if header_cells(line) == expected_header]
    if len(starts) != 1:
        return {}, [f'expected one table with header {header}, found {len(starts)}']
    start = starts[0]
    if lines[start + 1:start + 2] != ['| --- | --- |']:
        return {}, [f'row {start + 2}: expected the table separator below {header}']
    rows = {}
    errors = []
    for index in range(start + 2, len(lines)):
        line = lines[index]
        if not line.strip():
            break
        cells = line.split('|')
        if len(cells) != 4 or cells[0] or cells[-1] or not all(cell.strip() for cell in cells[1:3]):
            errors.append(f'row {index + 1}: malformed table row {line!r}')
            continue
        key, value = (cell.strip() for cell in cells[1:3])
        if key in rows:
            errors.append(f'row {index + 1}: duplicate entry {key}')
            continue
        rows[key] = (index + 1, value)
    if not rows:
        errors.append(f'expected data rows below {header}')
    return rows, errors


def drift(schema: dict, document: str) -> list[str]:
    """Name absent, extra, malformed or changed rows in either output table."""
    lines = visible_lines(document)
    section = '## Output and errors'
    if lines.count(section) != 1:
        return [f'expected one {section} section']
    start = lines.index(section)
    end = next((index for index in range(start + 1, len(lines)) if lines[index].startswith('## ')), len(lines))
    # Keep the physical line numbers for diagnostics while searching only this section.
    output_lines = [''] * start + lines[start:end]
    expected_exits, expected_events = expected_rows(schema)
    exits, exit_errors = read_table(output_lines, EXIT_HEADER)
    events, event_errors = read_table(output_lines, EVENT_HEADER)
    errors = exit_errors + event_errors
    errors.extend(f'exit table: missing status {code}' for code in sorted(expected_exits - exits.keys()))
    errors.extend(f'row {exits[code][0]}: unexpected exit status {code}' for code in sorted(exits.keys() - expected_exits))
    errors.extend(f'event table: missing row for {event}' for event in sorted(expected_events.keys() - events.keys()))
    errors.extend(f'row {events[event][0]}: unexpected event or shape {event}' for event in sorted(events.keys() - expected_events))
    for event, expected in expected_events.items():
        if event in events:
            row, actual = events[event]
            if actual != expected:
                errors.append(f'row {row}: {event}: expected {expected!r}, found {actual!r}')
    return errors


def main() -> int:
    subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)
    schema = json.loads(SCHEMA.read_text(encoding='utf-8'))
    errors = drift(schema, USAGE.read_text(encoding='utf-8'))
    if errors:
        for error in errors:
            print(f'docs/usage.md: {error}', file=sys.stderr)
        return 1
    expected_exits, expected_events = expected_rows(schema)
    print(f'output tables match schema: {len(expected_exits)} exit statuses, {len(expected_events)} event or shape rows')
    return 0


if __name__ == '__main__':
    sys.exit(main())
