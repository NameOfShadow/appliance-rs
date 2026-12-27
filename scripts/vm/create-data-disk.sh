#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"

SIZE=${1:-1G}
OUTPUT=${2:-$PWD/dist/appliance-data.vdi}
if [[ "$OUTPUT" != /* ]]; then
  OUTPUT="$PWD/$OUTPUT"
fi

if ! command -v mke2fs >/dev/null 2>&1; then
  if ! command -v nix-shell >/dev/null 2>&1; then
    echo "mke2fs is required (or install Nix to provide e2fsprogs)" >&2
    exit 1
  fi
  APPLIANCE_DATA_PROJECT_DIR="$PWD"
  APPLIANCE_DATA_SIZE="$SIZE"
  APPLIANCE_DATA_OUTPUT="$OUTPUT"
  export APPLIANCE_DATA_PROJECT_DIR APPLIANCE_DATA_SIZE APPLIANCE_DATA_OUTPUT
  exec nix-shell -p e2fsprogs --run \
    'cd "$APPLIANCE_DATA_PROJECT_DIR" && exec ./scripts/vm/create-data-disk.sh "$APPLIANCE_DATA_SIZE" "$APPLIANCE_DATA_OUTPUT"'
fi

command -v VBoxManage >/dev/null || { echo "VBoxManage is required" >&2; exit 1; }
mkdir -p "$(dirname "$OUTPUT")"
RAW=$(mktemp "$PWD/dist/appliance-data.raw.XXXXXX")
trap 'rm -f "$RAW"' EXIT
truncate -s "$SIZE" "$RAW"
mke2fs -q -t ext4 -F -L APPLIANCE_DATA "$RAW"
VBoxManage convertfromraw "$RAW" "$OUTPUT" --format VDI
echo "Built $OUTPUT"
