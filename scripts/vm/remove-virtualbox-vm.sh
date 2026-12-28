#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"

VM_NAME="ApplianceOS"
NAME_SET=false
while (($#)); do
  case "$1" in
    --yes)
      shift
      ;;
    -h|--help)
      echo "Usage: ./appliance vm remove [VM_NAME]"
      exit 0
      ;;
    -*)
      echo "unknown option: $1" >&2
      exit 2
      ;;
    *)
      if [[ "$NAME_SET" == true ]]; then
        echo "only one VM name may be supplied" >&2
        exit 2
      fi
      VM_NAME="$1"
      NAME_SET=true
      shift
      ;;
  esac
done

command -v VBoxManage >/dev/null || { echo "VBoxManage is required" >&2; exit 1; }
if [[ -z "$VM_NAME" || "$VM_NAME" == -* || "$VM_NAME" == */* || "$VM_NAME" == "." || "$VM_NAME" == ".." ]]; then
  echo "invalid VM name" >&2
  exit 2
fi

VM_BASE="${APPLIANCE_VM_BASE:-$PWD/dist/virtualbox}"
if [[ ! -d "$VM_BASE" ]]; then
  echo "VirtualBox VM '$VM_NAME' and its files were not found" >&2
  exit 1
fi
VM_BASE=$(cd "$VM_BASE" && pwd -P)

REGISTERED=true
if INFO=$(VBoxManage showvminfo "$VM_NAME" --machinereadable 2>/dev/null); then
  VM_STATE=$(printf '%s\n' "$INFO" | sed -n 's/^VMState="\([^"]*\)"$/\1/p')
  CFG_FILE=$(printf '%s\n' "$INFO" | sed -n 's/^CfgFile="\(.*\)"$/\1/p')
  if [[ "$VM_STATE" != "poweroff" && "$VM_STATE" != "aborted" ]]; then
    echo "VM '$VM_NAME' is $VM_STATE; shut it down before removing it" >&2
    exit 1
  fi
  if [[ -z "$CFG_FILE" || ! -f "$CFG_FILE" ]]; then
    echo "cannot safely locate this VM's files; refusing to remove them" >&2
    exit 1
  fi
  VM_DIR=$(cd "$(dirname "$CFG_FILE")" && pwd -P)
else
  REGISTERED_VMS=$(VBoxManage list vms 2>/dev/null) || {
    echo "cannot inspect the VirtualBox registry; refusing to remove files" >&2
    exit 1
  }
  IS_REGISTERED=false
  while IFS= read -r registered_vm; do
    if [[ "$registered_vm" == "\"$VM_NAME\" "* ]]; then
      IS_REGISTERED=true
    fi
  done <<< "$REGISTERED_VMS"
  if [[ "$IS_REGISTERED" == true ]]; then
    echo "VM '$VM_NAME' is registered but its details could not be read; refusing to remove files" >&2
    exit 1
  fi

  VM_CANDIDATE="$VM_BASE/$VM_NAME"
  if [[ ! -d "$VM_CANDIDATE" || -L "$VM_CANDIDATE" || ! -f "$VM_CANDIDATE/$VM_NAME.vbox" ]]; then
    echo "VirtualBox VM '$VM_NAME' and its files were not found" >&2
    exit 1
  fi
  VM_DIR=$(cd "$VM_CANDIDATE" && pwd -P)
  REGISTERED=false
  echo "Removing leftover files for unregistered VM '$VM_NAME'."
fi

case "$VM_DIR/" in
  "$VM_BASE"/*) ;;
  *)
    echo "VM files are outside $VM_BASE; refusing to remove them" >&2
    exit 1
    ;;
esac
if [[ "$(dirname "$VM_DIR")" != "$VM_BASE" ]]; then
  echo "VM files are not in a dedicated directory under $VM_BASE; refusing to remove them" >&2
  exit 1
fi

if [[ "$REGISTERED" == true ]]; then
  # A powered-off guest may still have a frontend session releasing its lock.
  # Retry that specific failure; never remove files until unregister succeeds.
  for ((attempt = 0; attempt < 50; attempt++)); do
    if UNREGISTER_OUTPUT=$(VBoxManage unregistervm "$VM_NAME" 2>&1); then
      break
    fi
    if [[ "$UNREGISTER_OUTPUT" != *VBOX_E_INVALID_OBJECT_STATE* ]] || ((attempt == 49)); then
      printf '%s\n' "$UNREGISTER_OUTPUT" >&2
      exit 1
    fi
    INFO=$(VBoxManage showvminfo "$VM_NAME" --machinereadable) || exit 1
    VM_STATE=$(printf '%s\n' "$INFO" | sed -n 's/^VMState="\([^"]*\)"$/\1/p')
    CURRENT_CFG=$(printf '%s\n' "$INFO" | sed -n 's/^CfgFile="\(.*\)"$/\1/p')
    if [[ "$VM_STATE" != "poweroff" && "$VM_STATE" != "aborted" ]] || [[ "$CURRENT_CFG" != "$CFG_FILE" ]]; then
      echo "VM '$VM_NAME' changed state or configuration; refusing to remove it" >&2
      exit 1
    fi
    if ((attempt == 0)); then
      echo "Waiting for VirtualBox to release VM '$VM_NAME'..."
    fi
    sleep 0.2
  done
fi
rm -rf -- "$VM_DIR"
echo "Removed VM '$VM_NAME'. Kept the ISO and data disk at ${APPLIANCE_VM_DATA:-$PWD/dist/appliance-data.vdi}."
