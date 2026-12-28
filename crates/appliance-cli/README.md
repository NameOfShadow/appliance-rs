# appliance-cli

Build Linux x86_64 virtual appliances with a standalone `appliance` command.
The CLI downloads the matching platform backend from GitHub Releases and
keeps it in a checksum-verified local cache. No platform checkout is required.

## Install

```sh
cargo install appliance-cli
```

The crate is named `appliance-cli`; the installed executable is `appliance`.
You can also install a released GitHub tag directly:

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.2 --locked appliance-cli
```

## Create an appliance

```sh
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run --provider virtualbox
```

The first `new` downloads the backend, including the Rust SDK, prebuilt kernels
and BusyBox. Each project pins the backend version and SHA-256 checksum.
Subsequent projects reuse the cache. `prepare` restores the SDK link after
cloning a project; `build` does this automatically.

Edit `src/bin/build-spec.rs` to define application files, commands, services,
network interfaces and persistent storage. Build outputs live in `.appliance/`
and `target/` inside the application project.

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

[Full CLI guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.2.2/docs/cli.md)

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

## Export ISO and OVA images

Run these commands in your project after rebuilding any changed sources.

```sh
appliance build
appliance export my-app.iso
appliance export my-app.ova
```

Use new filenames on a filesystem supporting hard links. ISO export copies
the last build. OVA export additionally requires VBoxManage (tested with
VirtualBox 7.2), mke2fs, and the project backend. It packages the
bootable ISO and a fresh 1 GiB ext4 disk using a temporary powered-off VM
with your CPU, memory and network settings. Existing VM data stays private.

## Host requirements

Linux x86_64 hosts need Cargo and Rust 1.88+ with the
`x86_64-unknown-linux-musl` standard library. Keep a C linker (`cc`),
Bash, Python 3.11+, sha256sum, curl and CA certificates on `PATH` or
available to the system. Image builds use `grub-mkrescue` or
`grub2-mkrescue` with GRUB i386-pc modules, xorriso and mtools.
A VM provider is optional for ISO builds.

On Ubuntu 24.04 and Debian 13, install the host tools with your package
manager. Run the package command with administrative privileges and the
rustup command as the developer.

```sh
apt-get install build-essential python3 curl ca-certificates grub-common grub-pc-bin xorriso mtools e2fsprogs
rustup target add x86_64-unknown-linux-musl
```

For QEMU, add `qemu-system-x86`. For VirtualBox and OVA export, install
VirtualBox separately and check that `VBoxManage` is on `PATH`.
Disk creation uses `mke2fs` from e2fsprogs.

The CLI looks for host tools on `PATH` first. On NixOS, missing image
tools can come from `nix-shell`. Set `APPLIANCE_USE_NIX=0` to disable
this fallback or `APPLIANCE_USE_NIX=1` to opt in on another distribution.
The CLI never runs a system package manager.

See the [project documentation](https://github.com/NameOfShadow/appliance-rs)
for SDK examples, offline backends, kernel profiles and release information.

## License

The CLI is MIT licensed. Downloaded backends include Linux, BusyBox and other
components with their own licenses and corresponding notices.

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
