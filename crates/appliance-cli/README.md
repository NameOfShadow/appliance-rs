# appliance-cli

Build Linux x86_64 virtual appliances with a standalone `appliance` command.
The CLI downloads the matching platform backend from GitHub Releases and
keeps it in a checksum-verified local cache. No platform checkout is required.

## Install

```sh
cargo install appliance-cli --locked
```

The crate is named `appliance-cli`; the installed executable is `appliance`.
You can also install a released GitHub tag directly:

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.1.1 --locked appliance-cli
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

## Export images with the crates.io CLI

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
The original GitHub v0.1.1 binary predates these export commands.

## Host requirements

Linux x86_64, Rust 1.88 or newer, Python 3.11 or newer, curl and sha256sum are
required. Building images also needs GRUB BIOS tools and xorriso; with Nix
installed, the CLI provides image tools automatically. With rustup, `build`
installs the guest musl target when missing. VirtualBox or QEMU is required
to run a VM. `doctor` reports missing tools; the CLI does not install system
packages through sudo.

See the [project documentation](https://github.com/NameOfShadow/appliance-rs)
for SDK examples, offline backends, kernel profiles and release information.

## License

The CLI is MIT licensed. Downloaded backends include Linux, BusyBox and other
components with their own licenses and corresponding notices.
