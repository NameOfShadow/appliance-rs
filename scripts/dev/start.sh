#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"

source "$PROJECT_ROOT/scripts/build/host-tools.sh"
select_busybox_compiler
tools=("${QEMU:-qemu-system-x86_64}" cargo rustc python3)
if [[ ! -x dist/busybox-minimal || -d build/busybox-1.37.0 ]]; then
  tools+=("${BUSYBOX_CC:-x86_64-unknown-linux-musl-gcc}" make rsync)
fi
for tool in "${tools[@]}"; do
  if ! command -v "$tool" >/dev/null; then
    if [[ "${APPLIANCE_DEV_SHELL:-0}" == 1 ]] || ! allow_image_shell; then
      echo "Missing $tool. See docs/releasing.md for source build tools." >&2
      exit 1
    fi
    export APPLIANCE_DEV_SHELL=1 APPLIANCE_DEV_ROOT="$PWD"
    exec nix-shell -p qemu pkgsCross.musl64.stdenv.cc gnumake gcc binutils flex bison bc perl rsync elfutils \
      --run 'exec "$APPLIANCE_DEV_ROOT/scripts/dev/start.sh"'
  fi
done
if command -v rustup >/dev/null; then
  rustup target list --installed | grep -Fxq x86_64-unknown-linux-musl || rustup target add x86_64-unknown-linux-musl
fi
./scripts/build/build-initramfs.sh
kernel=dist/appliance-linux-7.3.11-bzImage
if [[ ! -s "$kernel" || scripts/build/build-kernel.sh -nt "$kernel" ]] || find build/linux-7.3.11 -type f -newer "$kernel" -print -quit | grep -q .; then
  ./scripts/build/kernel-env.sh
fi
exec ./scripts/dev/run-qemu.sh
