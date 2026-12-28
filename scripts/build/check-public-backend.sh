#!/usr/bin/env bash
# Check anonymous release downloads before requesting a publishing credential.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
TAG=${1:?Usage: check-public-backend.sh TAG}
python3 tools/check-version.py --tag "$TAG"
CHECK=$(mktemp -d)
trap 'rm -rf "$CHECK"' EXIT
BASE="https://github.com/NameOfShadow/appliance-rs/releases/download/$TAG"
for asset in backend.tar.gz backend.sha256 release.json; do
  curl --disable --fail --location --silent --show-error \
    --proto '=https' --proto-redir '=https' --retry 2 \
    --connect-timeout 10 --max-time 120 "$BASE/$asset" -o "$CHECK/$asset"
done
python3 - "$CHECK" "${TAG#v}" "$(git rev-parse HEAD)" <<'PY'
import hashlib
import json
from pathlib import Path
import sys
root = Path(sys.argv[1])
release = json.loads((root / "release.json").read_text())
if release.get("version") != sys.argv[2] or release.get("commit") != sys.argv[3]:
    raise SystemExit("Public backend release does not match this tag and commit")
expected = (root / "backend.sha256").read_text().strip()
actual = hashlib.sha256((root / "backend.tar.gz").read_bytes()).hexdigest()
if expected != actual:
    raise SystemExit("Public backend checksum mismatch")
print("Public backend version, commit and checksum verified")
PY
