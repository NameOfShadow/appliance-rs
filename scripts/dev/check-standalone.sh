#!/usr/bin/env bash
# Exercise the public release outside the platform checkout with a fresh cache.
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION=${1:-$(python3 "$PROJECT_ROOT/tools/check-version.py")}
CLI_SOURCE=${2:-}
if [[ $# -gt 2 || ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo 'Usage: check-standalone.sh [VERSION] [CLI_BINARY]' >&2
  exit 2
fi
if [[ "$(uname -s)" != Linux || "$(uname -m)" != x86_64 ]]; then
  echo 'Standalone release check requires Linux x86_64' >&2
  exit 1
fi
for tool in curl python3 tar sha256sum cargo; do
  command -v "$tool" >/dev/null || { echo "$tool is required" >&2; exit 1; }
done
if [[ -n "$CLI_SOURCE" ]]; then
  CLI_SOURCE=$(python3 - "$CLI_SOURCE" <<'PY'
from pathlib import Path
import sys
print(Path(sys.argv[1]).resolve(strict=True))
PY
)
fi

CHECK_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/appliance-standalone.XXXXXXXX")
echo "Standalone check directory: $CHECK_ROOT"
exec > >(tee "$CHECK_ROOT/check.log") 2>&1
cd "$CHECK_ROOT"
RELEASE_URL="https://github.com/NameOfShadow/appliance-rs/releases/download/v$VERSION"
mkdir package bin
if [[ -z "$CLI_SOURCE" ]]; then
  for asset in appliance-x86_64-linux-musl.tar.gz SHA256SUMS; do
    curl --disable --fail --location --proto '=https' --proto-redir '=https' \
      --connect-timeout 10 --max-time 120 --retry 2 --output "$asset" "$RELEASE_URL/$asset"
  done
  sha256sum --ignore-missing --check SHA256SUMS
  tar -xzf appliance-x86_64-linux-musl.tar.gz -C package
  CLI_SOURCE="$CHECK_ROOT/package/appliance-x86_64-linux-musl"
else
  echo "Checking supplied CLI binary: $CLI_SOURCE"
fi
install -m 0755 "$CLI_SOURCE" bin/appliance
CLI="$CHECK_ROOT/bin/appliance"
"$CLI" --version

# Do not inherit the development launcher or a manually installed backend.
unset APPLIANCE_BACKEND APPLIANCE_REGISTRY APPLIANCE_IMAGE_SHELL
unset APPLIANCE_ROOTFS_HOOK APPLIANCE_OUTPUT_DIR CARGO_TARGET_DIR BUSYBOX
export APPLIANCE_CACHE_DIR="$CHECK_ROOT/cache"
export PATH="$CHECK_ROOT/bin:$PATH"
PROJECT_NAME="standalone-$(date +%s)-$$"
"$CLI" new "$PROJECT_NAME"
cd "$PROJECT_NAME"
"$CLI" backend list
python3 - "$VERSION" "$APPLIANCE_CACHE_DIR" <<'PY'
from pathlib import Path
import sys
import tomllib

manifest = tomllib.loads(Path('appliance.toml').read_text())
if manifest.get('backend') != 'cache:' + sys.argv[1]:
    raise SystemExit('Project used a source checkout instead of the release cache')
pin = manifest.get('backend-sha256', '')
if len(pin) != 64 or any(c not in '0123456789abcdef' for c in pin):
    raise SystemExit('Project did not pin the downloaded backend')
expected = Path(sys.argv[2]) / 'backends' / sys.argv[1] / pin / 'crates/appliance-sdk'
if Path('.appliance/sdk').resolve() != expected.resolve():
    raise SystemExit('SDK points outside the selected release backend')
backend = expected.parent.parent
if (backend / 'build/linux-7.3.11').exists() or (backend / 'build/busybox-1.37.0').exists():
    raise SystemExit('Standalone check unexpectedly received upstream source trees')
print('Verified: downloaded backend, SHA-256 pin and cache-local SDK')
PY
"$CLI" doctor --build
"$CLI" build
test -s .appliance/image.iso

# Restore the generated SDK link after moving the project, without a registry.
cd "$CHECK_ROOT"
mv "$PROJECT_NAME" portable-project
cd portable-project
test -L .appliance/sdk
rm .appliance/sdk
APPLIANCE_REGISTRY=https://offline.invalid "$CLI" prepare
APPLIANCE_REGISTRY=https://offline.invalid CARGO_NET_OFFLINE=true "$CLI" build
test -s .appliance/image.iso

echo 'Standalone CLI check passed: automatic backend download, ISO build and portable cached project.'
echo "Project: $CHECK_ROOT/portable-project"
echo "Log: $CHECK_ROOT/check.log"
echo 'To install the tested CLI:'
printf 'install -Dm755 %q "$HOME/.local/bin/appliance"\n' "$CLI"
echo 'export PATH="$HOME/.local/bin:$PATH"'
echo 'unset APPLIANCE_BACKEND APPLIANCE_REGISTRY APPLIANCE_CACHE_DIR'
