# Appliance CLI guide

Build an independent Linux x86_64 project on a Linux x86_64 host. See
[host setup](../README.md#requirements) for the required tools.

```sh
cargo install appliance-cli --locked
appliance --version
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run --provider qemu --enroll admin
```

The 0.3 examples require a matching CLI and backend. For a development checkout,
use `cargo install --path crates/appliance-cli --locked` from its root and a
prepared source backend. See [backend cache](backend-cache.md) for local and
offline workflows.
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

## Start a Rust project

Use `appliance new` in a terminal to enter a project name. Press Enter to
use `my-appliance`. For scripts, supply a name and directory explicitly or
use `--non-interactive` to accept defaults. New projects include a root
[AGENTS.md](https://agents.md/) with layout, build, test and guest access
guidance. You can edit it with your project conventions.

```sh
appliance new --name lab-router --directory lab-router --template router --sdk rust --non-interactive
cd lab-router
```

`appliance.toml` holds project metadata, backend pins, and VM and kernel
settings. `system.rs` is the host Rust entry point. It describes networking,
storage, services, and files using the same SDK types that guest init reads.
Split it into ordinary Rust modules as the specification grows. Create
`assets/` when you have files to include. The CLI restores the SDK at
`.appliance/sdk` through `appliance prepare` or `appliance build`.

During a build, the CLI compiles the Rust system spec, reads its plan, and
cross-compiles the declared Cargo binaries for Linux x86_64 musl. The SDK
applies the spec to the guest filesystem. The CLI assembles the bootable
image and handles export. Keep the spec deterministic because the CLI
evaluates it for planning and again for installation. Use standard error for
diagnostic output from the spec. Standard output carries the build plan.

Existing projects with `builder` and `binaries` keep that workflow and their
current files. When an older backend is selected, `appliance new NAME` can
still generate the legacy project for it. Explicit `--sdk rust` requires a
backend with the typed system-spec entry point.

## Add a Rust tool and a startup service

Run these commands from a Rust SDK project.

```sh
appliance add command labtool
appliance add service worker --layout module
```

The command creates `commands/labtool.rs`. The service creates
`services/worker/main.rs` and `services/worker/implementation.rs`. Either
component accepts `--layout file` or `--layout module`. The CLI creates
component directories on first use and reports the registrations to add.
Existing files are preserved.

Give each component a Cargo binary target in `Cargo.toml`.

```toml
[[bin]]
name = "labtool"
path = "commands/labtool.rs"

[[bin]]
name = "worker"
path = "services/worker/main.rs"
```

Add these declarations to the `ApplianceSpec` chain in `system.rs`.

```rust
.command(CommandSpec::rust_binary("labtool", "labtool"))
.command(CommandSpec::rust_binary("worker", "worker"))
.service(ServiceSpec::restart("worker", "/usr/bin/worker"))
```

The first argument to `rust_binary` is the installed command under
`/usr/bin`. The second is the Cargo binary target. For a guest-compatible
prebuilt executable, use `CommandSpec::new("helper", "assets/helper")`.
Relative source paths resolve from the `source_root` set in the spec.
Dynamic binaries need their guest loader and shared libraries.

```sh
appliance build
appliance export lab-router.iso
appliance run --provider qemu
```

The router template starts with DHCP on `eth0` and a static address on
`eth1`. Configure forwarding and firewall rules for your deployment.
Use `appliance-access poweroff` from an enrolled administrator session to end
the QEMU session. See the [guest access guide](guest-access.md) for first boot.

## Backend and cache

The first HTTPS download shows the transferred size and average speed.
When the server reports a total, the CLI adds a percentage and estimated
time remaining. It verifies SHA-256 before unpacking, prints the cache
location and reports a cache hit on reuse. A terminal displays live updates.
Pipes and CI logs get a plain summary. Set `NO_COLOR=1` to disable color.

Projects pin their platform version and backend checksum. Keep a matching CLI
for existing projects or migrate your code and settings into a fresh project.
Legacy format-1 build specs are supported; preserve persistent data separately.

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
Declare application files and commands in the Rust spec. Scripts need a
guest interpreter.

The v1 manifest accepts integer `format = 1` and plain double-quoted string
values without escapes. Tables, arrays, duplicate keys and unknown keys fail.
`sdk = "rust"` reads target declarations from the Rust system spec. Legacy
manifests use `builder` for the host binary and `binaries` for a
comma-separated guest target list. Keep `target = "x86_64-unknown-linux-musl"`.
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

Start QEMU or VirtualBox with `appliance run --provider qemu --dev-exec` or
`appliance run --provider virtualbox --dev-exec` to opt in to
`appliance exec -- COMMAND [ARG ...]` from the same project. VirtualBox access
boot options require xorriso. See the [development exec guide](development-exec.md)
for access and process limits and the [guest access guide](guest-access.md)
for secure enrollment and password rotation.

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
required-commands = "ping,labtool"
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
