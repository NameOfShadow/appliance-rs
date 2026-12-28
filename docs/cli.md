# Appliance CLI guide

Build an independent Linux x86_64 project on a Linux x86_64 host. See
[host setup](../README.md#requirements) for the required tools.

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.2 --locked appliance-cli
appliance --version
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run
```

For the crates.io package use `cargo install appliance-cli --version 0.2.2`.
In a platform checkout use `cargo install --path crates/appliance-cli`.
The root `./appliance` launcher also exposes checkout maintenance commands.
For publication see the [crate guide](crates-io.md).

## Choose an image format

| Command | Output in `.appliance/` | Additional requirements |
| --- | --- | --- |
| `appliance build` or `appliance build --format iso` | `image.iso` | None beyond the image build tools |
| `appliance build --format ova` | `image.ova` and its intermediate boot ISO | VBoxManage and mke2fs |
| `appliance build --format both` | `image.iso` and `image.ova` | VBoxManage and mke2fs |

Both formats share one build. The OVA contains the same ISO and a fresh
data disk. Move an existing `image.ova` before rebuilding it. To keep the
old OVA and use a new filename, build an ISO and run `appliance export
candidate.ova`. Export uses the last build without recompiling your project.

```sh
appliance doctor --format iso --provider qemu
appliance doctor --format both --provider virtualbox
appliance build --format both
```

Choose the doctor command that matches your workflow. `--format` selects
build checks and `--provider` selects runtime checks. `--build` checks the
default ISO build. A missing required tool results in `MISSING` and a
nonzero exit status. `WARN` identifies optional tools or fallback paths.

An excerpt from `appliance doctor --format iso --provider qemu` on Debian 13
shows the native build tools.

```text
Host
  OK       Debian GNU/Linux 13 (trixie) / x86_64
Toolchain
  OK       cargo 1.96.0
  OK       rustc 1.96.0
  OK       cc
  OK       bash
  OK       sha256sum
  OK       python3 >= 3.11
  OK       x86_64-unknown-linux-musl
Image tools
  OK       grub-mkrescue
  OK       xorriso
  OK       mcopy
  OK       mformat
```

The CLI detects tools on `PATH`. It uses `/etc/os-release` for the host
label and package hints. The native ISO and QEMU path was tested on
Ubuntu 24.04 and Debian 13. Fedora and Arch package suggestions have
not been validated end to end. NixOS can use `nix-shell` for missing
image tools. Set `APPLIANCE_USE_NIX=0` to disable fallback or `1` to
allow it on another Linux distribution. QEMU needs xorriso and mke2fs
on the host.

## How the CLI builds your appliance

`appliance` runs on the host. It reads `appliance.toml`, links the cached SDK
at `.appliance/sdk`, compiles the host program `src/bin/build-spec.rs` and
cross-compiles your guest binaries for Linux x86_64 musl. The builder uses the
SDK to populate a root filesystem. The backend packages it with BusyBox,
the Rust init process and a kernel into a GRUB ISO. At boot, init configures
networking, mounts storage and starts services.

## Add a Rust tool and a startup service

Create a separate example with two network adapters.

```sh
appliance new lab-router --template router
cd lab-router
```

Create `src/bin/labtool.rs` in the generated project.

```rust
fn main() {
    let host = std::fs::read_to_string("/etc/hostname").unwrap();
    println!("LABTOOL-OK {}", host.trim());
}
```

In `appliance.toml`, replace the existing values of these keys. Keep the
generated platform and backend pins. The project name identifies the VM.
The string passed to `ApplianceSpec::new` sets the guest name.

```toml
binaries = "appliance-hello,labtool"
memory = "384"
cpus = "1"
adapters = "2"
```

In `src/bin/build-spec.rs`, insert the following calls immediately after
`.source_root(...)` in the existing builder chain.

```rust
.command(CommandSpec::cargo_release("labtool", "labtool"))
.service(ServiceSpec::once("labtest", "/usr/bin/labtool"))
```

Keep DHCP on `eth0`. Replace the existing `eth1` call with this line.

```rust
.interface(NetworkInterface::static_ipv4("eth1", "192.168.46.1/24")?)
```

```sh
appliance doctor --build
appliance build
appliance export lab-router.iso
appliance export lab-router.ova
appliance run --provider virtualbox
```

Look for `LABTOOL-OK lab-router` on the guest console. Use
`appliance stop --timeout 20` from the project directory to request shutdown.
The CLI can force power off after the timeout, so save guest data first.
The router template configures interfaces. Supply forwarding and firewall
policy yourself. Choose `appliance run --provider qemu` for QEMU instead.
Use guest `poweroff` to end a QEMU session.

## Backend and cache

The first HTTPS download shows the transferred size and average speed.
When the server reports a total, the CLI adds a percentage and estimated
time remaining. It verifies SHA-256 before unpacking, prints the cache
location and reports a cache hit on reuse. A terminal displays live updates.
Pipes and CI logs get a plain summary. Set `NO_COLOR=1` to disable color.

Projects pin their platform version and backend checksum. For a 0.2.0
project, keep the matching CLI or port your code and settings into a fresh
0.2.2 project. Preserve any persistent data separately.

The first `appliance new` fetches `backend.sha256` and `backend.tar.gz` from
the matching GitHub release. The cache lives under `$XDG_CACHE_HOME/appliance`
or `$HOME/.cache/appliance`. Set `APPLIANCE_CACHE_DIR` to use another location.
Commit the generated checksum pin alongside your sources. Run `appliance prepare`
after moving a project to restore its SDK link.

```sh
appliance backend list
appliance backend install /path/to/backend.tar.gz --sha256 HASH
```

For offline use, replace `HASH` with a trusted digest and install the matching
archive before creating the project. Cache Rust dependencies and host build
tools separately. A checksum detects changed bytes. Only use backends from
publishers you trust because the build runs their code.

## Project settings and outputs

`appliance new NAME [DIRECTORY]` accepts `--template minimal`, `router` or
`firewall`. The latter two set DHCP on eth0 and 192.168.20.1/24 on eth1,
with a second internal VirtualBox network or a separate QEMU user network.
Application files belong under `assets/`. The builder installs selected files
and commands. For dynamic ELF binaries, supply the shared libraries as well
as the loader. Scripts need a guest interpreter.

The v1 manifest accepts integer `format = 1` and plain double-quoted string
values without escapes. Tables, arrays, duplicate keys and unknown keys fail.
`builder` names a host binary. `binaries` lists comma-separated guest targets
or an empty string. Keep `target = "x86_64-unknown-linux-musl"`.
CPU count ranges from 1 to 64 and memory from 64 to 1048576 MiB.
`adapters` selects 1 to 8 NICs.

With `kernel = "auto"`, a verified kernel meeting the minimum requirements
of `minimal`, `network`, `firewall` or `storage` may include additional
features. Use a source backend and `appliance build --rebuild-kernel` for a
fresh kernel configuration. `fragment = "kernel-extra.config"` adds Kconfig
settings checked after olddefconfig. Conflicting settings fail. Kernel builds
share a source tree and use flock. See [backend options](backend-cache.md).

Cargo writes to `target/`. The rootfs, initramfs, image, checksum, manifest
snapshot and VM files live under `.appliance/`. Only remove a stale
`build.lock` after confirming that no build is running.

## Export and run

Rebuild after source changes. `appliance export FILE.iso` copies the last
build. `appliance export FILE.ova` needs VBoxManage (tested on VirtualBox 7.2),
mke2fs, and the project backend. It exports a temporary powered-off VM
with the bootable ISO and a fresh 1 GiB ext4 disk, then unregisters it. Existing
VM data stays on the host. Use a new filename in an existing directory on a
filesystem supporting hard links. Choose a unique VM name on import.

VirtualBox uses `.appliance/data.vdi`. `appliance run --recreate` replaces
the VM while keeping this disk. The CLI retries a transient frontend lock
for up to ten seconds. `appliance stop --force` powers off immediately.
`appliance remove` removes the VM and preserves the disk. QEMU uses
`.appliance/qemu-data.raw`. Set `QEMU` to select its executable. The CLI's
stop and remove commands manage VirtualBox only.

Start QEMU with `appliance run --provider qemu --dev-exec` to opt in to
`appliance exec -- COMMAND [ARG ...]` from the same project. See the
[development exec guide](development-exec.md) for access and process limits.

## Local releases and signatures

```sh
appliance release baseline
# Edit your project and rebuild.
appliance build
appliance release candidate --sign-key /path/to/private.pem
appliance activate baseline
appliance activate candidate --verify-key /path/to/trusted-public.pem
appliance run --recreate
```

Shut down the project's VirtualBox VM before activation. A release saves the
ISO and manifest. Activation checks integrity and atomically replaces the
active image. Guest data is preserved without rollback. For optional OpenSSL
pkeyutl signatures, supply your own keys. The signature covers the release
name, platform version and hashes of both files. With `--verify-key`, an
absent or invalid signature prevents activation. This workflow operates on
host images. See [service control and migrations](runtime-sdk.md).

## Select guest commands

Set the following optional keys in appliance.toml.

```toml
command-set = "custom"
busybox-applets = "ping,uname"
required-commands = "ping,appliance-hello"
```

The default command set is standard. It links every applet compiled into the
backend's BusyBox. The minimal set retains the shell, console, network and
shutdown tools, with basic inspection commands. The custom set adds named
BusyBox applets to that protected minimum. Run appliance commands to see the
selected links and the compiled applet inventory.

busybox-applets accepts a comma-separated list only with the custom set.
Unavailable applets and duplicate names fail before compilation.
required-commands checks for executable commands in /bin or /usr/bin after
the project builder runs. It can name your own Rust utilities.

Command selection controls links in the generated filesystem. The BusyBox
binary still contains its compiled applets, which remain accessible through
/bin/busybox APPLET. Changing links provides no security isolation and does
not reduce the compiled binary. To remove compiled applets, rebuild BusyBox
with a reviewed configuration and retain the boot dependencies. The CLI does
not modify shared cached backends or existing VM data for this selection.

The build checks boot and service executables, script interpreters and the
transitive ELF shared-library graph without running guest programs on the
host. Dynamic programs require readelf from binutils. Install their loaders
and libraries in the guest. The checker searches absolute dependency names,
object-local RPATH/RUNPATH entries including ORIGIN, and common Linux library
directories. It does not model custom loader caches, inherited RPATH,
environment-based library search or runtime dlopen calls. Test dynamic
applications inside the VM.

## Image reuse and export checks

Each build runs Cargo and the project filesystem builder so source and asset
changes are reflected in the rootfs. The CLI reuses an ISO only when the
kernel, initramfs, boot configuration and recorded host tools match, its
checksum is intact and its BIOS boot entry validates. A forced kernel rebuild
bypasses ISO reuse. QEMU extraction checks the cached kernel and initramfs
hashes before using them.

OVA export also needs tar. Before exposing the output, export checks the
source ISO checksum and verifies that the OVA contains an OVF descriptor,
disk, manifest and the same ISO. Existing output files are preserved.

## Compiled BusyBox exclusions

The optional manifest key `busybox-exclude = "vi"` requires the selected
BusyBox binary to omit that applet entirely. The build rejects it if the
applet is still compiled, even when its symlink is absent. Essential boot
and recovery applets cannot be excluded.

For a source backend, the build recipe accepts
`APPLIANCE_BUSYBOX_EXCLUDE=vi,ping,nslookup` and
`APPLIANCE_BUSYBOX_OUTPUT=/absolute/path/busybox`. The supported exclusions
have reviewed top-level Kconfig switches. Supply the resulting binary with
`BUSYBOX=/absolute/path/busybox appliance build`. The recipe checks the final
applet list before installation. The CLI does not automatically rebuild a
downloaded backend to satisfy exclusions.

Guest loader symlinks resolve relative to the guest root. Absolute symlinks
cannot select the host's loader or libraries.
