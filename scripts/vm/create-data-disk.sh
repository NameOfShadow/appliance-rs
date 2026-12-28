#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$PROJECT_ROOT/scripts/build/host-tools.sh"
cd "$PROJECT_ROOT"

SIZE=${1:-1G}
OUTPUT=${2:-$PWD/dist/appliance-data.vdi}
if [[ "$OUTPUT" != /* ]]; then
  OUTPUT="$PWD/$OUTPUT"
fi

MKE2FS=$(command -v mke2fs || command -v /usr/sbin/mke2fs || command -v /sbin/mke2fs || :)
if [[ -z "$MKE2FS" ]]; then
  if [[ "${APPLIANCE_DISK_SHELL:-0}" == 1 ]] || ! allow_image_shell; then
    echo "mke2fs is required. Install e2fsprogs and check PATH." >&2
    exit 1
  fi
  APPLIANCE_DATA_PROJECT_DIR="$PWD"
  APPLIANCE_DATA_SIZE="$SIZE"
  APPLIANCE_DATA_OUTPUT="$OUTPUT"
  export APPLIANCE_DATA_PROJECT_DIR APPLIANCE_DATA_SIZE APPLIANCE_DATA_OUTPUT
  export APPLIANCE_DISK_SHELL=1
  exec nix-shell -p e2fsprogs --run \
    'cd "$APPLIANCE_DATA_PROJECT_DIR" && exec ./scripts/vm/create-data-disk.sh "$APPLIANCE_DATA_SIZE" "$APPLIANCE_DATA_OUTPUT"'
fi

command -v VBoxManage >/dev/null || { echo "VBoxManage is required" >&2; exit 1; }
mkdir -p "$(dirname "$OUTPUT")"
RAW=$(mktemp "$PWD/dist/appliance-data.raw.XXXXXX")
trap 'rm -f "$RAW"' EXIT
truncate -s "$SIZE" "$RAW"
"$MKE2FS" -q -t ext4 -F -L APPLIANCE_DATA "$RAW"
VBoxManage convertfromraw "$RAW" "$OUTPUT" --format VDI
echo "Built $OUTPUT"
