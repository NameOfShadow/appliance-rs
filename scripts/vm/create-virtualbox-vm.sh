#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"

NIC_COUNT=${APPLIANCE_VM_NICS:-1}
if [[ ! "$NIC_COUNT" =~ ^[1-8]$ ]]; then echo "adapter count must be between 1 and 8" >&2; exit 2; fi

VM_NAME="ApplianceOS"
NETWORK_MODE="nat"
BRIDGE_IF=""
START_VM=true
FORCE_REBUILD_ISO=false
ISO="${APPLIANCE_VM_ISO:-$PWD/dist/appliance-os-$(python3 tools/check-version.py).iso}"
KERNEL="$PWD/dist/appliance-linux-7.3.11-bzImage"
DATA_DISK="${APPLIANCE_VM_DATA:-$PWD/dist/appliance-data.vdi}"

usage() {
  cat <<'EOF'
Usage: ./appliance vm create [options]

Options:
  --bridge IFACE  Bridge the guest to this host interface (default: NAT)
  --nat           Use VirtualBox NAT (default)
  --name NAME     Set the VirtualBox VM name (default: ApplianceOS)
  --rebuild-iso   Rebuild the ISO even when it appears current
  --no-start      Register and configure the VM without opening its window
EOF
}

while (($#)); do
  case "$1" in
    --bridge)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      NETWORK_MODE="bridged"
      BRIDGE_IF="$2"
      shift 2
      ;;
    --nat)
      NETWORK_MODE="nat"
      shift
      ;;
    --name)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      VM_NAME="$2"
      shift 2
      ;;
    --no-start)
      START_VM=false
      shift
      ;;
    --rebuild-iso)
      FORCE_REBUILD_ISO=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

command -v VBoxManage >/dev/null || { echo "VBoxManage is required" >&2; exit 1; }
if [[ -z "$VM_NAME" || "$VM_NAME" == -* || "$VM_NAME" == */* || "$VM_NAME" == "." || "$VM_NAME" == ".." ]]; then
  echo "invalid VM name" >&2
  exit 2
fi

VM_BASE="${APPLIANCE_VM_BASE:-$PWD/dist/virtualbox}"
EXISTING_VM=false
if INFO=$(VBoxManage showvminfo "$VM_NAME" --machinereadable 2>/dev/null); then
  CFG_FILE=$(printf '%s\n' "$INFO" | sed -n 's/^CfgFile="\(.*\)"$/\1/p')
  if [[ -z "$CFG_FILE" || ! -f "$CFG_FILE" || ! -d "$VM_BASE" ]]; then
    echo "cannot safely replace VM '$VM_NAME'" >&2
    exit 1
  fi
  VM_DIR=$(cd "$(dirname "$CFG_FILE")" && pwd -P)
  VM_BASE=$(cd "$VM_BASE" && pwd -P)
  if [[ "$(dirname "$VM_DIR")" != "$VM_BASE" ]]; then
    echo "VM '$VM_NAME' is outside $VM_BASE; refusing to replace it" >&2
    exit 1
  fi
  EXISTING_VM=true
elif [[ -e "$VM_BASE/$VM_NAME" ]]; then
  VM_CANDIDATE="$VM_BASE/$VM_NAME"
  if [[ ! -d "$VM_CANDIDATE" || -L "$VM_CANDIDATE" || ! -f "$VM_CANDIDATE/$VM_NAME.vbox" ]]; then
    echo "unexpected files exist at $VM_CANDIDATE; refusing to replace them" >&2
    exit 1
  fi
  EXISTING_VM=true
fi

read_vm_state() {
  local info
  info=$(VBoxManage showvminfo "$VM_NAME" --machinereadable 2>/dev/null) || return 1
  printf '%s\n' "$info" | sed -n 's/^VMState="\([^"]*\)"$/\1/p'
}

wait_until_off() {
  local attempt state
  for ((attempt = 0; attempt < 10; attempt++)); do
    state=$(read_vm_state) || return 1
    if [[ "$state" == "poweroff" || "$state" == "aborted" ]]; then
      return 0
    fi
    sleep 1
  done
  return 1
}

stop_existing_vm() {
  local state
  state=$(read_vm_state) || {
    echo "cannot read the state of VM '$VM_NAME'" >&2
    return 1
  }
  case "$state" in
    poweroff|aborted)
      return 0
      ;;
    saved)
      echo "Discarding saved state for '$VM_NAME'..."
      VBoxManage discardstate "$VM_NAME"
      ;;
    running|paused)
      if [[ "$state" == "paused" ]]; then
        VBoxManage controlvm "$VM_NAME" resume || true
      fi
      echo "Requesting shutdown of '$VM_NAME'..."
      VBoxManage controlvm "$VM_NAME" acpipowerbutton || true
      if wait_until_off; then
        return 0
      fi
      echo "Guest did not shut down; forcing '$VM_NAME' off."
      VBoxManage controlvm "$VM_NAME" poweroff
      if wait_until_off; then
        return 0
      fi
      echo "VM '$VM_NAME' did not reach a powered-off state" >&2
      return 1
      ;;
    *)
      echo "VM '$VM_NAME' is in unsupported state '$state'; refusing to replace it" >&2
      return 1
      ;;
  esac
}

if [[ "$EXISTING_VM" == true ]] && VBoxManage showvminfo "$VM_NAME" >/dev/null 2>&1; then
  stop_existing_vm
fi

if [[ "$NETWORK_MODE" == "bridged" && -z "$BRIDGE_IF" ]]; then
  BRIDGE_IF=$(ip -o route show default 2>/dev/null | awk 'NR == 1 { for (i = 1; i <= NF; i++) if ($i == "dev") { print $(i + 1); exit } }')
  if [[ -z "$BRIDGE_IF" ]]; then
    echo "cannot find host interface for bridging; use --nat or --bridge IFACE" >&2
    exit 1
  fi
fi

if [[ "${APPLIANCE_VM_EXTERNAL_IMAGE:-0}" != 1 ]] && { [[ "$FORCE_REBUILD_ISO" == true ]] || [[ ! -f "$ISO" ]] \
  || [[ scripts/build/build-iso.sh -nt "$ISO" ]] || [[ scripts/build/build-kernel.sh -nt "$ISO" ]] \
  || [[ scripts/build/build-initramfs.sh -nt "$ISO" ]] || [[ scripts/build/build-busybox.sh -nt "$ISO" ]] \
  || [[ tools/pack-initramfs.py -nt "$ISO" ]] || [[ Cargo.toml -nt "$ISO" ]] \
  || [[ Cargo.lock -nt "$ISO" ]] || [[ .cargo/config.toml -nt "$ISO" ]] \
  || { [[ -n "${APPLIANCE_ROOTFS_HOOK:-}" ]] && [[ "$APPLIANCE_ROOTFS_HOOK" -nt "$ISO" ]]; } \
  || find src crates config examples -type f ! -path '*/target/*' ! -path '*/.appliance/*' -newer "$ISO" -print -quit | grep -q . \
  || find build/linux-7.3.11 build/busybox-1.37.0 -type f -newer "$ISO" -print -quit | grep -q .; }; then
  echo "Building ISO and refreshing stale components..."
  ./scripts/build/build-iso.sh "$KERNEL"
fi

if [[ ! -f "$DATA_DISK" ]]; then
  echo "Creating 1 GiB ext4 data disk..."
  ./scripts/vm/create-data-disk.sh 1G "$DATA_DISK"
fi

if [[ "$EXISTING_VM" == true ]]; then
  ./scripts/vm/remove-virtualbox-vm.sh "$VM_NAME"
fi

mkdir -p "$VM_BASE"
VBoxManage createvm --name "$VM_NAME" --ostype Linux_64 --basefolder "$VM_BASE" --register
VBoxManage modifyvm "$VM_NAME" \
  --memory "${APPLIANCE_VM_MEMORY:-256}" \
  --cpus "${APPLIANCE_VM_CPUS:-2}" \
  --ioapic on \
  --firmware bios \
  --boot1 dvd \
  --boot2 disk \
  --boot3 none \
  --boot4 none \
  --vram 16 \
  --graphicscontroller vmsvga \
  --nictype1 82540EM \
  --cableconnected1 on

if [[ "$NETWORK_MODE" == "bridged" ]]; then
  VBoxManage modifyvm "$VM_NAME" --nic1 bridged --bridgeadapter1 "$BRIDGE_IF"
else
  VBoxManage modifyvm "$VM_NAME" --nic1 nat
fi

for ((nic = 2; nic <= NIC_COUNT; nic++)); do
  VBoxManage modifyvm "$VM_NAME" "--nic$nic" intnet "--intnet$nic" "$VM_NAME-lan$nic" "--nictype$nic" 82540EM "--cableconnected$nic" on
done

VBoxManage storagectl "$VM_NAME" --name SATA --add sata --controller IntelAhci --portcount 2 --bootable on
VBoxManage storageattach "$VM_NAME" --storagectl SATA --port 0 --device 0 --type hdd --medium "$DATA_DISK"
VBoxManage storageattach "$VM_NAME" --storagectl SATA --port 1 --device 0 --type dvddrive --medium "$ISO"

echo "Registered '$VM_NAME' (2 CPUs, 256 MiB, $NETWORK_MODE network, ext4 data disk)."
if [[ "$START_VM" == true ]]; then
  VBoxManage startvm "$VM_NAME" --type gui
else
  echo "Start it with: VBoxManage startvm '$VM_NAME' --type gui"
fi
