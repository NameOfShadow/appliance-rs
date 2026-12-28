#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$PROJECT_ROOT/scripts/build/host-tools.sh"
select_busybox_compiler
JOBS=${JOBS:-2}
# musl-gcc on Ubuntu does not search the host's Linux UAPI headers. Export
# sanitised headers from our pinned kernel, keeping glibc headers out of the
# guest compiler's search path. Do not pass raw kernel include directories.
UAPI="$PROJECT_ROOT/build/linux-uapi"
nice -n 15 ionice -c 3 make -C "$PROJECT_ROOT/build/linux-7.3.11" \
  -j"$JOBS" ARCH=x86 HOSTCC=gcc INSTALL_HDR_PATH="$UAPI" headers_install
cd "$PROJECT_ROOT/build/busybox-1.37.0"

EXCLUDED=${APPLIANCE_BUSYBOX_EXCLUDE:-}
PROFILE=$(mktemp)
trap 'rm -f "$PROFILE"' EXIT
python3 - "$PROJECT_ROOT/config/busybox-appliance.config" "$PROFILE" "$EXCLUDED" <<'PYTHON'
import sys
from pathlib import Path
# These optional applets have reviewed, independent top-level Kconfig switches.
mapping = {"vi": "VI", "ping": "PING", "nslookup": "NSLOOKUP"}
requested = sys.argv[3].split(",") if sys.argv[3] else []
if len(set(requested)) != len(requested) or any(n not in mapping for n in requested):
    raise SystemExit("BusyBox exclusions support only distinct vi,ping,nslookup")
text = Path(sys.argv[1]).read_text()
for name in requested:
    text = text.replace(f"CONFIG_{mapping[name]}=y", f"CONFIG_{mapping[name]}=n")
Path(sys.argv[2]).write_text(text)
PYTHON
nice -n 15 ionice -c 3 make allnoconfig
python3 - "$PWD/.config" "$PROFILE" <<'PY'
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
  CC="${BUSYBOX_CC:-x86_64-unknown-linux-musl-gcc}" \
  CONFIG_EXTRA_CFLAGS="-idirafter $UAPI/include" busybox
for applet in ${EXCLUDED//,/ }; do
  if ./busybox --list | grep -Fx "$applet"; then
    echo "excluded applet is still compiled: $applet" >&2
    exit 1
  fi
done
OUT="${APPLIANCE_BUSYBOX_OUTPUT:-$PROJECT_ROOT/dist/busybox-minimal}"
mkdir -p "$(dirname "$OUT")"
install -m 0755 busybox "$OUT"
echo "Built $OUT"
"$OUT" --list | sort
