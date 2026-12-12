import re
import tomllib

def ruff_policy_errors(source):
    """Check explicit ignores, path exclusions, and overrides of default rule or file selection."""
    config = tomllib.loads(source)
    comments = []
    # In valid TOML, a hash is either inside a string or starts a comment.
    # Inserting text after it changes the parsed value only in the former case.
    for line in re.finditer(r'[^\n]+', source):
        for mark in re.finditer('#', line.group()):
            offset = line.start() + mark.end()
            try:
                marked = tomllib.loads(source[:offset] + 'marker' + source[offset:])
            except tomllib.TOMLDecodeError:
                # Changing a quoted key can create a duplicate. Changing comment text cannot.
                continue
            if marked == config:
                comments.append(line.group()[mark.end():].strip())
                break

    required = {}
    def require(subject, setting):
        required.setdefault(subject, set()).add(setting)

    for key in ('include', 'extend', 'select'):
        if key in config:
            require(key, key)
    if 'select' in config.get('lint', {}):
        require('lint.select', 'lint.select')
    for prefix, settings in (('', config), ('lint.', config.get('lint', {}))):
        for key in ('ignore', 'extend-ignore', 'exclude', 'extend-exclude'):
            for value in settings.get(key, []):
                require(value, prefix + key)
        for key in ('per-file-ignores', 'extend-per-file-ignores'):
            for pattern, rules in settings.get(key, {}).items():
                for rule in rules:
                    require(f'{pattern} {rule}', prefix + key)
    labels = {}
    preferred = {}
    for subject, settings in required.items():
        for setting in settings:
            entry = (setting, subject)
            label = f'[{setting}] {subject}'
            labels[label] = entry
            preferred[entry] = label
    for subject, settings in required.items():
        if len(settings) == 1 and subject not in labels:
            entry = (next(iter(settings)), subject)
            labels[subject] = entry
            preferred[entry] = subject

    # A path can contain the delimiter. Credit only the longest matching label.
    unexplained = set(preferred)
    ordered = sorted(labels, key=len, reverse=True)
    for comment in comments:
        for label in ordered:
            prefix = label + ': '
            if comment.startswith(prefix) and comment[len(prefix):].strip():
                unexplained.discard(labels[label])
                break
    return [f'ruff.toml needs a comment: # {label}: reason'
            for label in sorted(preferred[entry] for entry in unexplained)]

