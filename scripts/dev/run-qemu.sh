#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"
KERNEL=${KERNEL:-$PWD/dist/appliance-linux-7.3.11-bzImage}
QEMU=${QEMU:-qemu-system-x86_64}
CPUS=${CPUS:-2}
ACCEL=${ACCEL:-auto}
if [[ ! -f "$KERNEL" ]]; then
  echo "kernel not found: $KERNEL (set KERNEL=/path/to/bzImage)" >&2
  exit 1
fi
if [[ "$ACCEL" == "auto" ]]; then
  if [[ -r /dev/kvm && -w /dev/kvm ]]; then
    ACCEL="kvm"
  else
    ACCEL="tcg"
  fi
fi
if [[ "$ACCEL" != "kvm" && "$ACCEL" != "tcg" ]]; then
  echo "ACCEL must be auto, kvm or tcg" >&2
  exit 2
fi
if [[ ! -f dist/initramfs.cpio.gz ]]; then
  echo "initramfs missing; run './appliance build initramfs' first" >&2
  exit 1
fi
echo "QEMU acceleration: $ACCEL"
exec "$QEMU" -machine "accel=$ACCEL" -m 256 -smp "$CPUS" \
  -netdev user,id=net0 -device virtio-net-pci,netdev=net0 \
  -kernel "$KERNEL" \
  -initrd dist/initramfs.cpio.gz \
  -append 'console=ttyS0,115200 tsc=nowatchdog rdinit=/init loglevel=5' \
  -nographic -monitor none -no-reboot
