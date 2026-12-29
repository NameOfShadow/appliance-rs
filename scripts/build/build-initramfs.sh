#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$PROJECT_ROOT"

OUTPUT="${APPLIANCE_OUTPUT_DIR:-$PWD/dist}"
mkdir -p "$OUTPUT"
TARGET=x86_64-unknown-linux-musl
BUSYBOX=${BUSYBOX:-$PWD/dist/busybox-minimal}
if [[ "$BUSYBOX" == "$PWD/dist/busybox-minimal" && -d build/busybox-1.37.0 ]]; then
  rebuild_busybox=false
  if [[ ! -x "$BUSYBOX" || config/busybox-appliance.config -nt "$BUSYBOX" \
    || scripts/build/build-busybox.sh -nt "$BUSYBOX" ]]; then
    rebuild_busybox=true
  elif [[ -d build/busybox-1.37.0 ]] && find build/busybox-1.37.0 -type f -newer "$BUSYBOX" -print -quit | grep -q .; then
    rebuild_busybox=true
  fi
  if [[ "$rebuild_busybox" == true ]]; then
    ./scripts/build/build-busybox.sh
  fi
fi
if [[ ! -x "$BUSYBOX" ]]; then
  echo "BusyBox not found; install a backend with prebuilt BusyBox or build it from a source checkout" >&2
  exit 1
fi

cargo build --release -p appliance-init --target "$TARGET"
ROOT="$OUTPUT/rootfs"
rm -rf "$ROOT"
mkdir -p "$ROOT"/{bin,data,dev,etc/appliance,home,proc,root,srv,sys,run,tmp,usr/bin,var}
mkdir -p "$ROOT/run/lock"
ln -s /run "$ROOT/var/run"
ln -s /run/lock "$ROOT/var/lock"
install -m 0755 "build/cargo/$TARGET/release/appliance-init" "$ROOT/init"
install -m 0755 "$BUSYBOX" "$ROOT/bin/busybox"
ln -s ../init "$ROOT/bin/appliance-net"
for entry in appliance-access appliance-login appliance-session appliance-observe appliance-update-control; do
  ln -s ../init "$ROOT/bin/$entry"
done
# Select links only from the compiled applets, before installing project files.
applets=$("$BUSYBOX" --list)
for applet in login getty mkpasswd; do
  if ! grep -Fxq "$applet" <<< "$applets"; then
    echo "BusyBox lacks $applet for secure console access; rebuild BusyBox or install the matching backend" >&2
    exit 1
  fi
done
while IFS= read -r applet; do
  [[ -n "$applet" && "$applet" != */* && "$applet" != . && "$applet" != .. ]] || exit 1
  if [[ "$applet" == login || -z "${APPLIANCE_APPLETS:-}" || " $APPLIANCE_APPLETS " == *" $applet "* ]]; then
    ln -s busybox "$ROOT/bin/$applet"
  fi
done <<< "$applets"
printf 'appliance-os\n' > "$ROOT/etc/hostname"
printf 'root:!:0:0:root:/root:/bin/false\n' > "$ROOT/etc/passwd"
printf 'root:!:0:0:99999:7:::\n' > "$ROOT/etc/shadow"
chmod 0600 "$ROOT/etc/shadow"
install -m 0644 config/services.conf "$ROOT/etc/appliance/services.conf"
install -m 0644 config/network.conf "$ROOT/etc/appliance/network.conf"
install -m 0644 config/storage.conf "$ROOT/etc/appliance/storage.conf"
touch "$ROOT/etc/resolv.conf" "$ROOT/etc/appliance/service-options.conf" "$ROOT/etc/appliance/persistent.conf"
if [[ -f LICENSE ]]; then
  mkdir -p "$ROOT/usr/share/licenses/appliance"
  install -m 0644 LICENSE "$ROOT/usr/share/licenses/appliance/LICENSE"
  if [[ -d licenses ]]; then cp -R licenses/. "$ROOT/usr/share/licenses/appliance/"; fi
  if [[ -f THIRD_PARTY.md ]]; then
    install -m 0644 THIRD_PARTY.md "$ROOT/usr/share/licenses/appliance/THIRD_PARTY.md"
  fi
fi

if [[ -n "${APPLIANCE_ROOTFS_HOOK:-}" ]]; then
  if [[ ! -x "$APPLIANCE_ROOTFS_HOOK" ]]; then
    echo "APPLIANCE_ROOTFS_HOOK is not executable: $APPLIANCE_ROOTFS_HOOK" >&2
    exit 1
  fi
  echo "Applying appliance SDK spec: $APPLIANCE_ROOTFS_HOOK"
  if [[ -n "${APPLIANCE_SYSTEM_SPEC_DIR:-}" ]]; then
    (cd -- "$APPLIANCE_SYSTEM_SPEC_DIR" && "$APPLIANCE_ROOTFS_HOOK" "$ROOT")
  else
    "$APPLIANCE_ROOTFS_HOOK" "$ROOT"
  fi
fi

# Validate final service files even when a project uses a legacy rootfs builder.
"build/cargo/$TARGET/release/appliance-init" --validate-services "$ROOT/etc/appliance"

# The host CLI supplies normalized declarations; resolve against the final rootfs.
if [[ -n "${APPLIANCE_GUEST_LIFECYCLE_MANIFEST:-}" ]]; then
  if [[ -L "$ROOT/usr" || -L "$ROOT/usr/lib" || -L "$ROOT/usr/lib/appliance" ]]; then
    echo "guest lifecycle manifest requires real directories under /usr/lib/appliance" >&2
    exit 1
  fi
  install -d -m 0755 "$ROOT/usr/lib/appliance"
  install -m 0444 -T "$APPLIANCE_GUEST_LIFECYCLE_MANIFEST" "$ROOT/usr/lib/appliance/guest-lifecycle.json"
  "build/cargo/$TARGET/release/appliance-init" --validate-guest-lifecycle "$ROOT"
elif [[ -e "$ROOT/usr/lib/appliance/guest-lifecycle.json" || -L "$ROOT/usr/lib/appliance/guest-lifecycle.json" ]]; then
  echo "guest lifecycle manifest path is reserved for appliance build" >&2
  exit 1
fi

if [[ -n "${APPLIANCE_RUNTIME_PERMISSIONS:-}" ]]; then
  policy="$ROOT/usr/lib/appliance/runtime-permissions.json"
  if [[ -L "$ROOT/usr" || -L "$ROOT/usr/lib" || -L "$ROOT/usr/lib/appliance" ]]; then
    echo "runtime permissions require real directories under /usr/lib/appliance" >&2
    exit 1
  fi
  if [[ -e "$policy" || -L "$policy" ]]; then
    echo "runtime-permissions conflicts with a rootfs policy asset" >&2
    exit 1
  fi
  install -d -m 0755 "$ROOT/usr/lib/appliance"
  install -m 0444 -T "$APPLIANCE_RUNTIME_PERMISSIONS" "$policy"
fi
"build/cargo/$TARGET/release/appliance-init" --validate-runtime-permissions "$ROOT"

# Preserve baked defaults for explicit application/config migrations after bind mounts.
mkdir -p "$ROOT/usr/lib/appliance/defaults"
cp "$ROOT/etc/appliance/"*.conf "$ROOT/usr/lib/appliance/defaults/"

mkdir -p dist
(
  python3 tools/pack-initramfs.py "$ROOT" "$OUTPUT/initramfs.cpio.gz"
)
echo "Built $OUTPUT/initramfs.cpio.gz"
