#!/usr/bin/env bash
set -euo pipefail
exec 9>evidence/capture.lock
flock -n 9
export PATH="$PWD/bin:$PATH"
test ! -e workbench/edge
test ! -e evidence/contrast/edge-qmp.sock
if pgrep -x 'VBoxHeadless|VirtualBoxVM|qemu-system-x86|[.]qemu-system-x8' >/dev/null; then
    printf '%s\n' 'A VM is already running.' >&2
    exit 1
fi
if command -v VBoxManage >/dev/null; then
    test -z "$(VBoxManage list runningvms)"
fi
for tool in appliance vhs ttyd ffmpeg qemu-system-x86_64 grub-mkrescue xorriso; do
    command -v "$tool"
done
vhs --version
ttyd --version
ffmpeg -version | head -n 1
appliance --version
qemu-system-x86_64 --version | head -n 1
exec env -u DISPLAY -u WAYLAND_DISPLAY vhs appliance-v0.3.0-contrast.tape
