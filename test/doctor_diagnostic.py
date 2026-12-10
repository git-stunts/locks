"""Record assertions shared by the Doctor fixtures."""
import json
import re


def names_other(detail):
    return 'other' in re.findall(r'[A-Za-z0-9._-]+', detail)


def matches(kind, line):
    try:
        record = json.loads(line)
    except json.JSONDecodeError:
        return False
    if not isinstance(record, dict) or not isinstance(record.get('detail'), str):
        return False
    if kind == 'store-read':
        return record.get('event') == 'error' and record.get('reason') == 'store-read'
    if kind == 'misnamed':
        return names_other(record['detail'])
    raise ValueError(kind)


if __name__ == '__main__':
    raise SystemExit('HOST EXECUTION PROHIBITED: import this fixture helper from a test suite')
