#!/usr/bin/env bash
# Verify the registry package and install it without the repository sources.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
VERSION=$(python3 tools/check-version.py)
CHECK_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/appliance-cargo-install.XXXXXXXX")
echo "Cargo install check directory: $CHECK_ROOT"
CARGO_TARGET_DIR="$CHECK_ROOT/package-target" \
  cargo package --locked --offline --allow-dirty -p appliance-cli
mkdir "$CHECK_ROOT/source"
tar -xzf "$CHECK_ROOT/package-target/package/appliance-cli-$VERSION.crate" \
  -C "$CHECK_ROOT/source"
test -s "$CHECK_ROOT/source/appliance-cli-$VERSION/src/backend_archive.py"
test -s "$CHECK_ROOT/source/appliance-cli-$VERSION/src/default-registry.txt"
test -s "$CHECK_ROOT/source/appliance-cli-$VERSION/LICENSE"
CARGO_TARGET_DIR="$CHECK_ROOT/install-target" \
  cargo install --locked --offline --path "$CHECK_ROOT/source/appliance-cli-$VERSION" \
    --root "$CHECK_ROOT/install"
rm -rf -- "$CHECK_ROOT/source"
CLI="$CHECK_ROOT/install/bin/appliance"
test "$("$CLI" --version)" = "appliance $VERSION"
"$CLI" --help >/dev/null
echo 'Cargo package and isolated installation passed; unpacked crate sources removed.'
echo "Installed CLI: $CLI"
printf './scripts/dev/check-standalone.sh %q %q\n' "$VERSION" "$CLI"
