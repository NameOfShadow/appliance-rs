# appliance-rs

[![CI](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/appliance-cli.svg)](https://crates.io/crates/appliance-cli)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Build specialized Linux virtual appliances with Rust.**

appliance-rs combines a standalone CLI, a Rust SDK and a small Linux runtime.
Describe your application's binaries, files, services, network and persistent
storage in Rust, then build a bootable x86_64 image for VirtualBox or QEMU.

Use it as a foundation for a network service, a TUI appliance or a custom
router or firewall. Your application defines the product and its interface;
appliance-rs provides the image build and guest runtime.

## Features

- **Independent projects.** Create an appliance with `appliance new`, keep its
  code in its own repository and build it without editing platform sources.
- **Rust SDK.** Declare commands, assets, network interfaces, storage and
  services in a typed build specification.
- **Service supervision.** Configure dependencies, readiness checks, restart
  policies, environment variables, working directories, UID/GID and logs.
- **Persistent storage.** Keep application data on a separate ext4 disk, with
  persistent directories and explicit startup migrations.
- **Kernel profiles.** Choose `minimal`, `network`, `firewall` or `storage`,
  and extend a source build with validated Kconfig fragments.
- **Versioned backends.** Reuse packaged kernels and BusyBox through a local
  cache, with SHA-256 verification and project pins.
- **VM workflows.** Build an ISO, run it in VirtualBox or QEMU, and recreate
  a VirtualBox VM while preserving its data disk.

## Requirements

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

The packaged backend supplies kernels and BusyBox. Rebuilding them requires
additional tools listed in the [build guide](docs/releasing.md).

## Installation

### Cargo

Install [appliance-cli on crates.io](https://crates.io/crates/appliance-cli) with `cargo install appliance-cli`. See the
[CLI guide](docs/cli.md) for an example Rust service, networking and exports.

To install directly from the release tag:

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.2 --locked appliance-cli
```

This installs the `appliance` command in Cargo's bin directory, normally
`$HOME/.cargo/bin`. The first `appliance new` downloads the matching backend,
including the SDK, prebuilt kernels and BusyBox. Subsequent projects reuse
the cache. You can create projects in any directory.

For instructions on publishing the CLI, see the
[maintainer guide](docs/crates-io.md).

### Prebuilt binary

Download the Linux CLI archive and `SHA256SUMS` from
[Releases](https://github.com/NameOfShadow/appliance-rs/releases).
For version 0.2.2:

```sh
curl -fLO https://github.com/NameOfShadow/appliance-rs/releases/download/v0.2.2/appliance-x86_64-linux-musl.tar.gz
curl -fLO https://github.com/NameOfShadow/appliance-rs/releases/download/v0.2.2/SHA256SUMS
sha256sum --ignore-missing --check SHA256SUMS
tar -xzf appliance-x86_64-linux-musl.tar.gz
install -Dm755 appliance-x86_64-linux-musl "$HOME/.local/bin/appliance"
export PATH="$HOME/.local/bin:$PATH"
appliance --version
```

Add `$HOME/.local/bin` to your shell's `PATH` to keep the command available
in new terminals. The CLI downloads its matching backend when needed.
For offline installation, see [backend packages and cache](docs/backend-cache.md).

### Install from source

Use this path to develop the platform or work before release assets are available.
The repository uses the toolchain pinned in `rust-toolchain.toml`.

```sh
git clone https://github.com/NameOfShadow/appliance-rs.git
cd appliance-rs
cargo install --locked --path crates/appliance-cli
export APPLIANCE_BACKEND="$PWD"
```

Keep `APPLIANCE_BACKEND` set when creating and building projects against this
checkout. A source backend needs built kernels and BusyBox; see the
[build guide](docs/releasing.md) for dependencies and build commands.

## Quick start

```sh
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run --provider virtualbox
```

The generated project includes a guest command, an asset and a Rust build
specification. In the guest console, try:

```sh
appliance-hello
cat /etc/appliance/banner.txt
```

To use QEMU instead:

```sh
appliance run --provider qemu
```

The providers use separate data disks. VirtualBox stores data in
`.appliance/data.vdi`; QEMU uses `.appliance/qemu-data.raw`.

For VirtualBox, stop or recreate the VM from the host:

```sh
appliance stop --timeout 20
appliance run --recreate
```

Recreation preserves the data disk. `stop` requests an ACPI shutdown and falls
back to a forced power-off if the guest does not respond before the timeout.
For QEMU, run `poweroff` in the guest; host `stop` and `remove` manage VirtualBox.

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

## Your appliance project

```text
my-app/
├── appliance.toml                  # Platform, build and VM settings
├── Cargo.toml
├── src/bin/
│   ├── build-spec.rs               # Host-side image specification
│   └── appliance-hello.rs          # Guest application
└── assets/
    └── banner.txt
```

Edit `src/bin/build-spec.rs` to declare what goes into the image. Add guest
Cargo binary names to `binaries` in `appliance.toml`. The CLI builds the host
specification and guest programs separately, applies the specification to the
root filesystem, and writes the ISO to `.appliance/image.iso`.

Generated files live in `.appliance/` and `target/`, both ignored by Git.
Application source code and assets stay in your project.

Start with a network template when you need two interfaces:

```sh
appliance new my-router --template router
appliance new my-firewall --template firewall
```

These templates configure WAN/LAN interfaces and select a kernel profile.
Implement forwarding, firewall rules and application services in your project.
See the [CLI reference](docs/cli.md) and
[SDK example](examples/user-appliance/src/bin/build-spec.rs) for details.

## Version 0.2 scope

appliance-rs 0.2 is an early development platform. The guest console runs as
root; application authentication and access control belong to the appliance
author. Read the [security model](SECURITY.md) before deploying an image.

The current release supports a restricted project manifest format, explicit
application migrations and local ISO release activation. Automatic guest
updates, A/B boot, data rollback and an AF_XDP/UMEM packet engine are planned.
See the [roadmap](docs/roadmap.md) for the development direction.

## Documentation

| Guide | Contents |
| --- | --- |
| [CLI and project manifest](docs/cli.md) | Templates, build settings and VM commands |
| [Runtime SDK](docs/runtime-sdk.md) | Services, control API, persistence and migrations |
| [Backend cache](docs/backend-cache.md) | Packages, offline use and version pins |
| [Guest utilities](docs/utilities.md) | BusyBox applets and runtime tools |
| [Build and release](docs/releasing.md) | Source builds, CI and release acceptance |
| [Changelog](CHANGELOG.md) | Changes by version |

## Development

```sh
git clone https://github.com/NameOfShadow/appliance-rs.git
cd appliance-rs
./scripts/dev/check.sh
```

The check runs version validation, Rust formatting, tests, Clippy, Python tests
and script syntax checks. CI also builds the release packages and boots a
runtime workload in QEMU using the packaged backend.
Pushing a version tag reuses the successful main-branch CI packages for that
exact commit and automatically publishes them to
[GitHub Releases](https://github.com/NameOfShadow/appliance-rs/releases).
If CI is still running, publication waits for it. A full release build is used
when no reusable CI package is available.

| Path | Purpose |
| --- | --- |
| `src/` | Rust PID 1, networking and shutdown |
| `crates/appliance-cli/` | Host CLI and backend cache |
| `crates/appliance-sdk/` | Image specification and guest APIs |
| `config/` | Kernel profiles, BusyBox and runtime defaults |
| `scripts/`, `tools/` | Build, packaging and validation tools |
| `examples/` | Application template and runtime checks |
| `docs/` | User and contributor documentation |

`build/` and `dist/` are local, ignored output directories.
Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
[AGENTS.md](AGENTS.md) provides repository guidance for AI coding assistants.

## License

Original appliance-rs code is licensed under the [MIT License](LICENSE).
Linux, BusyBox and other bundled components retain their respective licenses;
see [THIRD_PARTY.md](THIRD_PARTY.md) and [licenses/](licenses/).
