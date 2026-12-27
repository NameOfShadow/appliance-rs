#!/usr/bin/env python3
"""Apply a Kconfig fragment and verify that dependency resolution retained it."""
from pathlib import Path
import re
import sys

def settings(path):
    result = {}
    for raw in Path(path).read_text().splitlines():
        line = raw.strip()
        if re.fullmatch(r"CONFIG_[A-Z0-9_]+=.+", line):
            key, value = line.split('=', 1)
            if key in result and result[key] != value:
                raise SystemExit(f"conflicting values for {key}")
            result[key] = value
        elif line.startswith('# CONFIG_') and line.endswith(' is not set'):
            result[line.split()[1]] = 'n'
        elif line and not line.startswith('#'):
            raise SystemExit(f"invalid fragment line: {line}")
    return result

mode, fragment, config = sys.argv[1:]
requested, actual = settings(fragment), settings(config)
if mode == 'apply':
    actual.update(requested)
    Path(config).write_text('\n'.join(f'{k}={v}' if v != 'n' else f'# {k} is not set' for k,v in actual.items()) + '\n')
elif mode == 'verify':
    failures = [f'{k}: requested {v}, resolved {actual.get(k, "missing")}' for k,v in requested.items() if actual.get(k) != v]
    if failures:
        raise SystemExit('\n'.join(failures))
else:
    raise SystemExit('expected apply or verify')
