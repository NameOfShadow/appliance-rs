#!/usr/bin/env bash
# Publish validated assets for a version tag; never replace a public release.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
TAG=${1:?Usage: publish-release.sh TAG ASSET_DIRECTORY}
ASSETS=${2:?Usage: publish-release.sh TAG ASSET_DIRECTORY}
python3 tools/check-version.py --tag "$TAG"
NOTES="docs/release-${TAG#v}.md"
if [[ ! -f "$NOTES" ]]; then
  echo "Release notes are missing: $NOTES" >&2
  exit 1
fi
(cd "$ASSETS" && sha256sum --check SHA256SUMS)
python3 - "$ASSETS/release.json" "$TAG" "$(git rev-parse HEAD)" <<'PY'
import json
import sys
from pathlib import Path

manifest = json.loads(Path(sys.argv[1]).read_text())
if manifest.get("version") != sys.argv[2][1:] or manifest.get("commit") != sys.argv[3]:
    raise SystemExit("Release manifest does not match the tag version and checked-out commit")
PY

if IS_DRAFT=$(gh release view "$TAG" --json isDraft --jq .isDraft); then
  if [[ "$IS_DRAFT" != true ]]; then
    echo 'Refusing to replace assets of an already published release' >&2
    exit 1
  fi
  gh release upload "$TAG" "$ASSETS"/* --clobber
  gh release edit "$TAG" --draft=false --title "appliance-rs $TAG" \
    --notes-file "$NOTES"
else
  gh release create "$TAG" "$ASSETS"/* --verify-tag \
    --title "appliance-rs $TAG" --notes-file "$NOTES"
fi
