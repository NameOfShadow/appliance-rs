#!/usr/bin/env bash
# Same entry point locally and in GitHub Actions. Never publishes anything.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
ROOT=$PWD
CI_KERNELS=
if [[ ${1:-} == --ci-kernels ]]; then
  CI_KERNELS=${2:?--ci-kernels requires the downloaded artifact directory}
  shift 2
fi
VERSION=$(python3 tools/check-version.py "${@}")
RELEASE_TOOLCHAIN=$(python3 -c 'import pathlib,tomllib; print(tomllib.loads(pathlib.Path("rust-toolchain.toml").read_text())["toolchain"]["channel"])')
# Keep the selected toolchain when cargo runs in temporary projects/cache paths.
export RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-$RELEASE_TOOLCHAIN}
python3 - <<'PY'
import subprocess, tomllib
from pathlib import Path
expected = tomllib.loads(Path('rust-toolchain.toml').read_text())['toolchain']['channel']
actual = subprocess.check_output(['rustc', '--version'], text=True).split()[1]
if actual != expected:
    raise SystemExit(f'Release requires rustc {expected}, found {actual}')
PY
if [[ -s SOURCE_COMMIT && -s SOURCE_DATE_EPOCH ]]; then
  : # Published source archive; do not accidentally use a parent Git repository.
elif git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  if [[ -n "$(git status --porcelain)" ]]; then
    echo "Commit the source changes before building a release" >&2
    exit 1
  fi
else
  echo "Release builds require a Git checkout or the published source archive" >&2
  exit 1
fi
OUTPUT="$ROOT/dist/releases/$VERSION"
if [[ -e "$OUTPUT" ]]; then
  echo "Release output already exists: $OUTPUT (move it aside before rebuilding)" >&2
  exit 1
fi
if [[ -z "$CI_KERNELS" ]]; then
  ./scripts/dev/check.sh
  ./scripts/dev/check-cargo-install.sh
fi
export JOBS=${JOBS:-2}
if [[ -z "${SOURCE_DATE_EPOCH:-}" ]]; then
  if [[ -f SOURCE_DATE_EPOCH ]]; then SOURCE_DATE_EPOCH=$(cat SOURCE_DATE_EPOCH);
  else SOURCE_DATE_EPOCH=$(git log -1 --format=%ct); fi
fi
export SOURCE_DATE_EPOCH
KBUILD_BUILD_TIMESTAMP=$(date -u -d "@$SOURCE_DATE_EPOCH" '+%Y-%m-%d %H:%M:%S UTC')
export KBUILD_BUILD_TIMESTAMP
export KBUILD_BUILD_USER=appliance KBUILD_BUILD_HOST=builder KBUILD_BUILD_VERSION=1
if [[ -n "$CI_KERNELS" ]]; then
  # The workflow requires the separate quality job before calling this path.
  python3 tools/ci-kernels.py install "$CI_KERNELS"
fi
python3 tools/fetch-sources.py
./scripts/build/build-busybox.sh
python3 tools/collect-notices.py
python3 tools/collect-cargo-notices.py
if [[ -z "$CI_KERNELS" ]]; then
  for profile in minimal network firewall storage; do
    APPLIANCE_KERNEL_PROFILE="$profile" \
      APPLIANCE_KERNEL_OUTPUT="$ROOT/dist/appliance-linux-7.3.11-$profile-bzImage" \
      ./scripts/build/kernel-env.sh
  done
fi
cargo build --locked --release -p appliance-cli --target x86_64-unknown-linux-musl
CLI="$ROOT/build/cargo/x86_64-unknown-linux-musl/release/appliance"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/appliance-release.XXXXXXXX")
trap 'rm -rf "$WORK"' EXIT
export APPLIANCE_CACHE_DIR="$WORK/cache"
mkdir -p "$WORK/assets"
APPLIANCE_BACKEND="$ROOT" "$CLI" backend export "$WORK/backend"
# Exclude unrelated/stale developer kernels from the release payload.
python3 - "$WORK/backend/dist" <<'PY'
import sys
from pathlib import Path
keep = {'busybox-minimal'}
for profile in ['minimal', 'network', 'firewall', 'storage']:
    name = f'appliance-linux-7.3.11-{profile}-bzImage'
    keep.update([name, name + '.config', name + '.sha256'])
for path in Path(sys.argv[1]).iterdir():
    if path.name not in keep:
        path.unlink()
PY
APPLIANCE_BACKEND="$WORK/backend" "$CLI" backend pack "$WORK/assets/backend.tar.gz"
install -m 0755 "$CLI" "$WORK/appliance-x86_64-linux-musl"
tar -czf "$WORK/assets/appliance-x86_64-linux-musl.tar.gz" \
  --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
  -C "$WORK" appliance-x86_64-linux-musl -C "$ROOT" LICENSE THIRD_PARTY.md licenses
python3 tools/release-sources.py "$WORK/assets" "$SOURCE_DATE_EPOCH"
cp LICENSE THIRD_PARTY.md "$WORK/assets/"
# Validate the exact packaged backend and installed CLI without a source backend.
APPLIANCE_CACHE_DIR="$WORK/cache" "$CLI" backend install "$WORK/assets/backend.tar.gz"
BACKEND_HASH=$(cat "$WORK/assets/backend.sha256")
INSTALLED_BACKEND="$APPLIANCE_CACHE_DIR/backends/$VERSION/$BACKEND_HASH"
env -u APPLIANCE_BACKEND APPLIANCE_CACHE_DIR="$WORK/cache" \
  "$CLI" new release-check "$WORK/release-check"
(
  cd "$WORK/release-check"
  unset APPLIANCE_BACKEND
  export APPLIANCE_USE_NIX=0
  "$CLI" doctor --build
  "$CLI" build --format iso
  "$CLI" export "$WORK/standalone.iso"
  cmp .appliance/image.iso "$WORK/standalone.iso"
)
# A built project must survive relocation without stale embedded source paths.
mv "$WORK/release-check" "$WORK/release-check-moved"
test -L "$WORK/release-check-moved/.appliance/sdk"
rm "$WORK/release-check-moved/.appliance/sdk"
(
  cd "$WORK/release-check-moved"
  env -u APPLIANCE_BACKEND APPLIANCE_REGISTRY=https://offline.invalid \
    CARGO_NET_OFFLINE=true APPLIANCE_CACHE_DIR="$WORK/cache" "$CLI" build
)
# Runtime workload uses the exported archive too, never the source backend.
cp -R examples/runtime-check "$WORK/runtime-check"
rm -rf "$WORK/runtime-check/.appliance" "$WORK/runtime-check/target"
python3 tools/prepare-runtime.py "$WORK/runtime-check" "$VERSION" "$BACKEND_HASH"
(
  cd "$WORK/runtime-check"
  env -u APPLIANCE_BACKEND APPLIANCE_CACHE_DIR="$WORK/cache" "$CLI" build
)
DIAGNOSTICS="${APPLIANCE_RELEASE_DIAGNOSTICS_DIR:-$ROOT/dist/release-diagnostics/$VERSION}"
mkdir -p "$DIAGNOSTICS"
: > "$DIAGNOSTICS/qemu-summary.txt"
if ! python3 tools/check-qemu.py --project "$WORK/runtime-check" \
  --log "$DIAGNOSTICS/qemu-check.log" \
  --summary "$DIAGNOSTICS/qemu-summary.txt" \
  --kernel "$INSTALLED_BACKEND/dist/appliance-linux-7.3.11-firewall-bzImage" \
  --extra-kernel "$INSTALLED_BACKEND/dist/appliance-linux-7.3.11-minimal-bzImage" \
  --extra-kernel "$INSTALLED_BACKEND/dist/appliance-linux-7.3.11-network-bzImage" \
  --extra-kernel "$INSTALLED_BACKEND/dist/appliance-linux-7.3.11-storage-bzImage" \
  > "$DIAGNOSTICS/qemu-check-output.log" 2>&1; then
  echo "QEMU validation failed." >> "$DIAGNOSTICS/qemu-summary.txt"
  echo "QEMU validation failed. See the QEMU validation summary." >&2
  exit 1
fi
echo "QEMU validation passed." >> "$DIAGNOSTICS/qemu-summary.txt"
echo "QEMU validation passed. Diagnostics: $DIAGNOSTICS"
python3 tools/release-manifest.py "$WORK/assets"
mkdir -p "$(dirname "$OUTPUT")"
mv "$WORK/assets" "$OUTPUT"
echo "Validated release artifacts: $OUTPUT"
