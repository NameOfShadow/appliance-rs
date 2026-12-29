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
python3 tools/release-manifest.py "$ASSETS" --verify "${TAG#v}" "$(git rev-parse HEAD)"

if EXISTING=$(gh release view "$TAG" --json isDraft,assets); then
  python3 - "$ASSETS" "$EXISTING" <<'PYTHON'
import json
import sys
from pathlib import Path

existing = json.loads(sys.argv[2])
if existing["isDraft"] is not True:
    raise SystemExit("Refusing to replace assets of an already published release")
unexpected = {asset["name"] for asset in existing["assets"]} - {p.name for p in Path(sys.argv[1]).iterdir()}
if unexpected:
    raise SystemExit(f"Draft contains unexpected attachments: {', '.join(sorted(unexpected))}")
PYTHON
  gh release upload "$TAG" "$ASSETS"/* --clobber
  gh release edit "$TAG" --draft=false --title "appliance-rs $TAG" \
    --notes-file "$NOTES"
else
  gh release create "$TAG" "$ASSETS"/* --verify-tag \
    --title "appliance-rs $TAG" --notes-file "$NOTES"
fi
