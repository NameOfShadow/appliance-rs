#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT/build/busybox-1.37.0"

JOBS=${JOBS:-2}
nice -n 15 ionice -c 3 make allnoconfig
python3 - "$PWD/.config" "$PROJECT_ROOT/config/busybox-appliance.config" <<'PY'
from pathlib import Path
import sys

config_path, profile_path = map(Path, sys.argv[1:])
config = config_path.read_text().splitlines()
settings = {}
for line in profile_path.read_text().splitlines():
    line = line.strip()
    if line.startswith("CONFIG_") and "=" in line:
        symbol = line.split("=", 1)[0][7:]
        settings[symbol] = line
seen = set()
for i, line in enumerate(config):
    for symbol, setting in settings.items():
        if line.startswith(f"# CONFIG_{symbol} is not set") or line.startswith(f"CONFIG_{symbol}="):
            config[i] = setting
            seen.add(symbol)
            break
missing = sorted(set(settings) - seen)
if missing:
    raise SystemExit("unknown BusyBox config symbols: " + ", ".join(missing))
config_path.write_text("\n".join(config) + "\n")
PY

set +o pipefail
yes '' | nice -n 15 ionice -c 3 make oldconfig
set -o pipefail
nice -n 15 ionice -c 3 make -j"$JOBS" \
  CROSS_COMPILE="${BUSYBOX_CROSS_COMPILE-x86_64-unknown-linux-musl-}" \
  CC="${BUSYBOX_CC:-x86_64-unknown-linux-musl-gcc}" busybox
OUT="$PROJECT_ROOT/dist/busybox-minimal"
install -m 0755 busybox "$OUT"
echo "Built $OUT"
"$OUT" --list | sort
