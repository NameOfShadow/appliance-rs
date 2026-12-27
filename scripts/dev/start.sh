#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"

if ! command -v nix-shell >/dev/null 2>&1; then
  echo "nix-shell is required to provide QEMU, static BusyBox and kernel build tools" >&2
  exit 1
fi

PROJECT_DIR="$PWD"
exec nix-shell -p qemu pkgsCross.musl64.stdenv.cc gnumake gcc binutils flex bison bc perl rsync elfutils llvmPackages_21.clang-unwrapped llvmPackages_21.llvm llvmPackages_21.lld rust-bindgen \
  --run "cd '$PROJECT_DIR' && \
    (rustup target list --installed | grep -Fxq x86_64-unknown-linux-musl || rustup target add x86_64-unknown-linux-musl) && \
    (rustup component list --installed | grep -Fxq rust-src || rustup component add rust-src) && \
    if [[ ! -x dist/busybox-minimal || config/busybox-appliance.config -nt dist/busybox-minimal ]] || find build/busybox-1.37.0 -type f -newer dist/busybox-minimal -print -quit | grep -q .; then ./scripts/build/build-busybox.sh; fi && \
    ./scripts/build/build-initramfs.sh && \
    if [[ ! -s dist/appliance-linux-7.3.11-bzImage || scripts/build/build-kernel.sh -nt dist/appliance-linux-7.3.11-bzImage ]] || find build/linux-7.3.11 -type f -newer dist/appliance-linux-7.3.11-bzImage -print -quit | grep -q .; then ./scripts/build/build-kernel.sh; fi && \
    exec ./scripts/dev/run-qemu.sh"
