#!/usr/bin/env bash
# Build the trusted installed coordinator and its GRUB media from assembled artifacts.
set -euo pipefail

if [[ $# != 4 ]]; then
  echo "Usage: $0 KERNEL ASSEMBLED_ROOT COORDINATOR.json OUTPUT.iso" >&2
  exit 2
fi
project="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
kernel="$1"
root="$2"
config="$3"
output="$4"
grub="${APPLIANCE_GRUB_MKRESCUE:-grub-mkrescue}"
if ! command -v "$grub" >/dev/null; then
  if [[ "$grub" == grub-mkrescue ]] && command -v grub2-mkrescue >/dev/null; then
    grub=grub2-mkrescue
  else
    echo "Missing grub-mkrescue (or grub2-mkrescue)" >&2
    exit 1
  fi
fi
schema="$("$root/init" --validate-installed-coordinator "$config")"
work="$(mktemp -d -- "$(dirname "$output")/.installed-media.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/coordinator/"{bin,data,dev,etc/appliance,proc,sys,run,newroot,.appliance-system}
mkdir -p "$work/iso/boot/grub"
install -m 0755 "$root/init" "$work/coordinator/init"
install -m 0755 "$root/bin/busybox" "$work/coordinator/bin/busybox"
if ! "$root/bin/busybox" --list | grep -Fxq tar; then
  echo "Trusted BusyBox lacks tar" >&2
  exit 1
fi
install -m 0400 "$config" "$work/coordinator/etc/appliance/boot-coordinator.json"
python3 "$project/tools/pack-initramfs.py" "$root" "$work/coordinator/factory.img" --installed-schema "$schema"
install -m 0644 "$kernel" "$work/iso/boot/vmlinuz"
python3 "$project/tools/pack-initramfs.py" "$work/coordinator" "$work/iso/boot/installed.cpio.gz"
install -m 0644 "$project/config/installed-grub.cfg" "$work/iso/boot/grub/grub.cfg"
"$grub" -o "$work/installed.iso" "$work/iso"
mv -fT -- "$work/installed.iso" "$output"
