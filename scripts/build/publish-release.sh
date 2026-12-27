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
