#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$PROJECT_ROOT/scripts/build/host-tools.sh"
select_busybox_compiler
cd "$PROJECT_ROOT"
KERNEL=${1:-$PWD/dist/appliance-linux-7.3.11-bzImage}
if [[ -n "${APPLIANCE_ROOTFS_HOOK:-}" ]]; then
  if [[ "$APPLIANCE_ROOTFS_HOOK" != /* ]]; then
    APPLIANCE_ROOTFS_HOOK="$PWD/$APPLIANCE_ROOTFS_HOOK"
  fi
  if [[ ! -x "$APPLIANCE_ROOTFS_HOOK" ]]; then
    echo "APPLIANCE_ROOTFS_HOOK is not executable: $APPLIANCE_ROOTFS_HOOK" >&2
    exit 1
  fi
  export APPLIANCE_ROOTFS_HOOK
fi
if [[ "$KERNEL" == /* ]]; then
  KERNEL="$(cd "$(dirname "$KERNEL")" 2>/dev/null && pwd)/$(basename "$KERNEL")"
else
  KERNEL="$PWD/$KERNEL"
fi
PROJECT_KERNEL="$PWD/dist/appliance-linux-7.3.11-bzImage"
NEEDS_KERNEL_BUILD=false
if [[ "$KERNEL" == "$PROJECT_KERNEL" ]]; then
  if [[ ! -s "$KERNEL" || scripts/build/build-kernel.sh -nt "$KERNEL" ]] \
    || find build/linux-7.3.11 -type f -newer "$KERNEL" -print -quit | grep -q .; then
    NEEDS_KERNEL_BUILD=true
  fi
elif [[ ! -f "$KERNEL" ]]; then
  echo "kernel not found: $KERNEL" >&2
  exit 2
fi
BUSYBOX="$PWD/dist/busybox-minimal"
NEEDS_BUSYBOX_BUILD=false
if [[ ! -x "$BUSYBOX" || config/busybox-appliance.config -nt "$BUSYBOX" \
  || scripts/build/build-busybox.sh -nt "$BUSYBOX" ]]; then
  NEEDS_BUSYBOX_BUILD=true
elif find build/busybox-1.37.0 -type f -newer "$BUSYBOX" -print -quit | grep -q .; then
  NEEDS_BUSYBOX_BUILD=true
fi

NEEDS_NIX=false
GRUB=grub-mkrescue
if ! command -v "$GRUB" >/dev/null && command -v grub2-mkrescue >/dev/null; then GRUB=grub2-mkrescue; fi
for tool in "$GRUB" xorriso mcopy mformat cargo rustc python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    NEEDS_NIX=true
  fi
done
if [[ "$NEEDS_KERNEL_BUILD" == true ]]; then
  KERNEL_TOOLS=(make flex bison bc gcc perl nice ionice)
  if [[ "${APPLIANCE_KERNEL_LLVM:-1}" == 1 ]]; then KERNEL_TOOLS+=(clang ld.lld llvm-ar); fi
  for tool in "${KERNEL_TOOLS[@]}"; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      NEEDS_NIX=true
    fi
  done
fi
if [[ "$NEEDS_BUSYBOX_BUILD" == true ]] && ! command -v "${BUSYBOX_CC:-x86_64-unknown-linux-musl-gcc}" >/dev/null 2>&1; then
  NEEDS_NIX=true
fi

if [[ "$NEEDS_NIX" == true ]]; then
  if [[ "${APPLIANCE_ISO_SHELL:-0}" == 1 ]] || ! allow_image_shell; then
    echo "missing image build tools. Check the build guide and PATH." >&2
    exit 1
  fi
  APPLIANCE_BUILD_PROJECT_DIR="$PWD"
  APPLIANCE_BUILD_KERNEL="$KERNEL"
  APPLIANCE_BUILD_ROOTFS_HOOK="${APPLIANCE_ROOTFS_HOOK:-}"
  export APPLIANCE_BUILD_PROJECT_DIR APPLIANCE_BUILD_KERNEL APPLIANCE_BUILD_ROOTFS_HOOK
  export APPLIANCE_ISO_SHELL=1
  exec nix-shell --keep APPLIANCE_BUILD_ROOTFS_HOOK \
    -p grub2 xorriso mtools python3 pkgsCross.musl64.stdenv.cc gnumake gcc binutils flex bison bc perl elfutils \
    llvmPackages_21.clang-unwrapped llvmPackages_21.llvm llvmPackages_21.lld rust-bindgen --run \
    'cd "$APPLIANCE_BUILD_PROJECT_DIR" && APPLIANCE_ROOTFS_HOOK="$APPLIANCE_BUILD_ROOTFS_HOOK" exec ./scripts/build/build-iso.sh "$APPLIANCE_BUILD_KERNEL"'
fi

if [[ "$NEEDS_KERNEL_BUILD" == true ]]; then
  (rustup target list --installed | grep -Fxq x86_64-unknown-linux-musl || rustup target add x86_64-unknown-linux-musl)
  ./scripts/build/build-kernel.sh
  KERNEL="$PROJECT_KERNEL"
fi

./scripts/build/build-initramfs.sh
ISO="$PWD/dist/iso-root"
rm -rf "$ISO"
mkdir -p "$ISO/boot/grub"
install -m 0644 "$KERNEL" "$ISO/boot/vmlinuz"
install -m 0644 dist/initramfs.cpio.gz "$ISO/boot/initramfs.cpio.gz"
cat > "$ISO/boot/grub/grub.cfg" <<'EOF'
set timeout_style=hidden
set timeout=0
set default=0

menuentry "Appliance OS" {
    linux /boot/vmlinuz console=ttyS0,115200 console=tty0 tsc=nowatchdog rdinit=/init loglevel=5 panic=10
    initrd /boot/initramfs.cpio.gz
}
EOF
VERSION=$(python3 tools/check-version.py)
"$GRUB" -o "dist/appliance-os-$VERSION.iso" "$ISO"
echo "Built $PWD/dist/appliance-os-$VERSION.iso"
