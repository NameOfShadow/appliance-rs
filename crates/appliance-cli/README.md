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
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.0 --locked appliance-cli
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

[Full CLI guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.2.0/docs/cli.md)

## Export ISO and OVA images

Run these commands in your project after rebuilding any changed sources.

```sh
appliance build
appliance export my-app.iso
appliance export my-app.ova
```

Use new filenames on a filesystem supporting hard links. ISO export copies
the last build. OVA export additionally requires VBoxManage (tested with
VirtualBox 7.2), mke2fs or Nix, and the project backend. It packages the
bootable ISO and a fresh 1 GiB ext4 disk using a temporary powered-off VM
with your CPU, memory and network settings. Existing VM data stays private.

## Host requirements

Linux x86_64, Rust 1.88 or newer, Python 3.11 or newer, curl, tar and sha256sum are
required. Building images also needs GRUB BIOS tools, mtools, cpio and xorriso; with Nix
installed, the CLI provides image tools automatically. With rustup, `build`
installs the guest musl target when missing. VirtualBox or QEMU is required
to run a VM. `doctor` reports missing tools; the CLI does not install system
packages through sudo.

See the [project documentation](https://github.com/NameOfShadow/appliance-rs)
for SDK examples, offline backends, kernel profiles and release information.

## License

The CLI is MIT licensed. Downloaded backends include Linux, BusyBox and other
components with their own licenses and corresponding notices.
