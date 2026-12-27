#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE=${APPLIANCE_KERNEL_PROFILE:-minimal}
case "$PROFILE" in minimal|network|firewall|storage) ;; *) echo "unknown kernel profile: $PROFILE" >&2; exit 2 ;; esac
OUT="${APPLIANCE_KERNEL_OUTPUT:-$PROJECT_ROOT/dist/appliance-linux-7.3.11-bzImage}"
cd "$PROJECT_ROOT/build/linux-7.3.11"
# Serialize mutation of the shared kernel source/build tree.
exec 9>.appliance-build.lock
flock 9
FRAGMENT=${APPLIANCE_KERNEL_FRAGMENT:-}
if [[ -n "$FRAGMENT" && ! -f "$FRAGMENT" ]]; then echo "kernel fragment not found: $FRAGMENT" >&2; exit 2; fi
FINGERPRINT=$({ cat "$PROJECT_ROOT/scripts/build/build-kernel.sh" "$PROJECT_ROOT/tools/kernel-profile.py" "$PROJECT_ROOT/config/kernel/$PROFILE.config" "$PROJECT_ROOT/config/kernel/base.config" Makefile; printf '%s\n' "${APPLIANCE_KERNEL_LLVM:-1}"; if [[ -n "$FRAGMENT" ]]; then cat "$FRAGMENT"; fi; } | sha256sum | cut -d ' ' -f 1)
CONFIGURE=true
if [[ -f .appliance-config-key && "$(cat .appliance-config-key)" == "$FINGERPRINT" ]]; then CONFIGURE=false; fi

# Keep the host responsive: two workers, low CPU/I/O priority and a 3 GiB
# per-process virtual-memory ceiling. Override only if the compiler hits it.
ulimit -v "${MAX_VMEM_KB:-3145728}"
NICE=${NICE:-15}
JOBS=${JOBS:-2}
BINDGEN_EXTRA_CLANG_ARGS=${BINDGEN_EXTRA_CLANG_ARGS:--Wno-unused-command-line-argument}
export BINDGEN_EXTRA_CLANG_ARGS
KBUILD=()
if [[ "${APPLIANCE_KERNEL_LLVM:-1}" == 1 ]]; then KBUILD+=(LLVM=1); fi

if [[ "$CONFIGURE" == true ]]; then
nice -n "$NICE" ionice -c 3 make "${KBUILD[@]}" HOSTCC=gcc tinyconfig
scripts/config --enable 64BIT \
  --enable X86_64 \
  --enable SMP \
  --enable PCI \
  --enable NET \
  --enable UNIX \
  --enable MULTIUSER \
  --enable POSIX_TIMERS \
  --enable FUTEX \
  --enable EPOLL \
  --enable SIGNALFD \
  --enable TIMERFD \
  --enable EVENTFD \
  --enable FILE_LOCKING \
  --enable INOTIFY_USER \
  --enable ADVISE_SYSCALLS \
  --enable INET \
  --enable IPV6 \
  --enable PACKET \
  --enable NETDEVICES \
  --enable ETHERNET \
  --enable NET_CORE \
  --enable VIRTIO_MENU \
  --enable VIRTIO \
  --enable VIRTIO_PCI \
  --enable VIRTIO_NET \
  --enable VIRTIO_BLK \
  --enable BLOCK \
  --enable SCSI \
  --enable BLK_DEV_SD \
  --enable PARTITION_ADVANCED \
  --enable MSDOS_PARTITION \
  --enable EFI_PARTITION \
  --enable ATA \
  --enable ATA_PIIX \
  --enable SATA_AHCI \
  --enable E1000 \
  --enable E1000E \
  --enable BLK_DEV_INITRD \
  --enable RD_GZIP \
  --enable BINFMT_ELF \
  --enable BINFMT_SCRIPT \
  --enable EXT4_FS \
  --enable DEVTMPFS \
  --disable DEVTMPFS_MOUNT \
  --enable PROC_FS \
  --enable SYSFS \
  --enable SHMEM \
  --enable TMPFS \
  --enable PRINTK \
  --enable TTY \
  --enable SERIAL_8250 \
  --enable SERIAL_8250_CONSOLE \
  --enable ACPI \
  --enable ACPI_BUTTON \
  --enable INPUT \
  --enable INPUT_EVDEV \
  --enable ACPI_SYSTEM_POWER_STATES_SUPPORT \
  --enable SUSPEND \
  --enable ACPI_SLEEP \
  --disable RUST \
  --disable MODULES \
  --set-str LOCALVERSION -appliance
nice -n "$NICE" ionice -c 3 make "${KBUILD[@]}" HOSTCC=gcc olddefconfig
python3 "$PROJECT_ROOT/tools/kernel-profile.py" apply "$PROJECT_ROOT/config/kernel/$PROFILE.config" .config
if [[ -n "$FRAGMENT" ]]; then python3 "$PROJECT_ROOT/tools/kernel-profile.py" apply "$FRAGMENT" .config; fi
nice -n "$NICE" ionice -c 3 make "${KBUILD[@]}" HOSTCC=gcc olddefconfig
python3 "$PROJECT_ROOT/tools/kernel-profile.py" verify "$PROJECT_ROOT/config/kernel/base.config" .config
python3 "$PROJECT_ROOT/tools/kernel-profile.py" verify "$PROJECT_ROOT/config/kernel/$PROFILE.config" .config
if [[ -n "$FRAGMENT" ]]; then python3 "$PROJECT_ROOT/tools/kernel-profile.py" verify "$FRAGMENT" .config; fi
printf '%s' "$FINGERPRINT" > .appliance-config-key
fi
nice -n "$NICE" ionice -c 3 make "${KBUILD[@]}" HOSTCC=gcc -j"$JOBS" bzImage

mkdir -p "$(dirname "$OUT")"
install -m 0644 arch/x86/boot/bzImage "$OUT"
install -m 0644 .config "$OUT.config"
sha256sum "$OUT" | cut -d ' ' -f 1 > "$OUT.sha256"
echo "Built $OUT"
