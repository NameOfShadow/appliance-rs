# Appliance RS v0.3.0 terminal demo

On Linux x86_64, work as a regular user in a fresh directory outside
`/tmp`. The tape mounts that directory over `/tmp` during capture.
VHS is only needed to record the demo.

Copy `appliance-v0.3.0-contrast.tape`, `capture-contrast.sh`,
`demo-shell-contrast.sh`, `demo-qemu-contrast.py`, and
`optimize-contrast.sh`. The recording uses a 1300 × 650 terminal, 22 px
type, and a custom high-contrast VHS theme.

Install Rust with the `x86_64-unknown-linux-musl` target, a C linker, Bash,
Python 3, Bubblewrap, pgrep, util-linux `script` and `flock`, QEMU with BIOS firmware, GRUB,
xorriso, mtools, cpio, mke2fs, and headless Chrome or Chromium. This capture
uses Nix `qemu_kvm` 10.2.2, VHS 0.10.0, ttyd 1.7.7, and FFmpeg 8.0.1.

Get the CLI and backend from the official [Appliance RS release] and verify
their SHA-256 digests against the release metadata. Install the pinned VHS
and ttyd binaries under `bin/` with the released CLI named `bin/appliance`.
Save the backend archive as `downloads/backend.tar.gz`. Verify [VHS] and [ttyd] against their release checksums.

```sh
mkdir -p workbench evidence/contrast
chmod +x demo-qemu-contrast.py
APPLIANCE_CACHE_DIR="$PWD/cache" bin/appliance backend install downloads/backend.tar.gz \
  --sha256 ff19d70b4ceccffbc372f89fc53c1c881bdbeade696e93c3a29258c32a707e5b
bash capture-contrast.sh
```

The tape starts a plain Bash prompt in the isolated `workbench`
directory and creates the `edge` project there. The QEMU helper passes
through real serial output and requests ACPI shutdown after the guest
login prompt. The guest log records the login prompt, the persistent
storage remount, and kernel power-down. The terminal transcript records
the CLI's successful QEMU exit.

The raw recording goes to `evidence/appliance-v0.3.0-contrast-raw.mp4`.
Run `bash optimize-contrast.sh` with zero or more pairs of start and end
timestamps for idle intervals. The GIF uses chronological frames from the
actual capture. Use the original and optimized copies together to review
any cuts. The delivered take used these intervals in seconds.

```sh
bash optimize-contrast.sh 16.65 19.75 21.20 23.60 35.30 37.35
```

[Appliance RS release]: https://github.com/NameOfShadow/appliance-rs/releases/tag/v0.3.0
[VHS]: https://github.com/charmbracelet/vhs/releases/tag/v0.10.0
[ttyd]: https://github.com/tsl0922/ttyd/releases/tag/1.7.7
