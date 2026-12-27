# Appliance CLI guide

Build an independent Linux x86_64 project on a Linux x86_64 host. Install
Rust 1.88+, the musl target, Python 3.11+, curl, tar, sha256sum, GRUB BIOS
tools, xorriso, cpio and mtools. Nix can supply image tools during the build.
See [host setup](../README.md#requirements).

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.0 --locked appliance-cli
appliance --version
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run
```

For the crates.io package use `cargo install appliance-cli --version 0.2.0`.
In a platform checkout use `cargo install --path crates/appliance-cli`.
The root `./appliance` launcher also exposes checkout maintenance commands.
For publication see the [crate guide](crates-io.md).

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
mke2fs or Nix, and the project backend. It exports a temporary powered-off VM
with the bootable ISO and a fresh 1 GiB ext4 disk, then unregisters it. Existing
VM data stays on the host. Use a new filename in an existing directory on a
filesystem supporting hard links. Choose a unique VM name on import.

VirtualBox uses `.appliance/data.vdi`. `appliance run --recreate` replaces
the VM while keeping this disk. The CLI retries a transient frontend lock
for up to ten seconds. `appliance stop --force` powers off immediately.
`appliance remove` removes the VM and preserves the disk. QEMU uses
`.appliance/qemu-data.raw`. Set `QEMU` to select its executable. The CLI's
stop and remove commands manage VirtualBox only.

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
