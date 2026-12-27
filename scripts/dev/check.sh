#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
python3 tools/check-version.py
cargo fmt --all -- --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
python3 -m unittest discover -s tools/tests -v
while IFS= read -r -d '' script; do bash -n "$script"; done < <(find scripts -name '*.sh' -print0)
bash -n appliance
python3 - <<'PY'
import ast
from pathlib import Path
for directory in ['tools', 'crates/appliance-cli/src']:
    for path in Path(directory).glob('*.py'):
        ast.parse(path.read_text(), filename=str(path))
PY
