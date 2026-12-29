<div align="center">

# Appliance CLI

**Create, build and run Linux appliances from your terminal.**

[![crates.io](https://img.shields.io/crates/v/appliance-cli?style=flat-square&logo=rust)](https://crates.io/crates/appliance-cli)
[![Downloads](https://img.shields.io/crates/d/appliance-cli?style=flat-square)](https://crates.io/crates/appliance-cli)
[![CI](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml)
[![GitHub release](https://img.shields.io/github/v/release/NameOfShadow/appliance-rs?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/releases)
[![License](https://img.shields.io/crates/l/appliance-cli?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/blob/main/LICENSE)

[Install](#install) | [Quick start](#quick-start) | [Export](#iso-and-ova-export) | [Guest diagnostics](#guest-diagnostics) | [Commands](#commands) | [Documentation](#documentation)

</div>

The host CLI for [Appliance RS](https://github.com/NameOfShadow/appliance-rs) creates Rust projects, checks build dependencies and boots images in QEMU or VirtualBox.

## Why Appliance RS?

Build and run purpose-built Linux appliances with your Rust application, its dependencies and system configuration in one project.

## Install

Install the published CLI from crates.io on Linux x86_64 with Rust and Cargo.

~~~sh
cargo install appliance-cli --locked
appliance --version
~~~

The first `appliance new` checks the local cache for a matching backend. If needed, it downloads the archive and checksum from the corresponding GitHub release. Use the CLI and backend from the same release.

<details>
<summary>Develop against a source checkout</summary>

From a prepared platform checkout, install the local CLI and select the checkout as its backend.

~~~sh
cargo install --path crates/appliance-cli --locked
export APPLIANCE_BACKEND="$PWD"
appliance --version
~~~

Create the project outside the checkout. Unset `APPLIANCE_BACKEND` to return to normal backend selection for new projects.

</details>

## Quick start

[![Create a Rust project and add a command and a service](https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.4.0/docs/assets/demo/scaffold.gif)](https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.4.0/docs/assets/demo/scaffold.gif)

The CLI creates `commands/` and `services/` when you add the first component of each kind. Follow the printed instructions to register the new binaries in `Cargo.toml` and `system.rs`.

Create a project, validate the host, build an ISO and boot the guest with QEMU.

~~~sh
appliance new edge
cd edge
appliance doctor --format iso --provider qemu
appliance build
appliance run --provider qemu --enroll admin
~~~

Complete enrollment in the trusted guest console. Subsequent boots use `appliance run --provider qemu`. The built appliance runs independently of the host CLI and SDK.

### Check the host before booting

Run `appliance doctor --run --provider qemu` in the project to check the tools needed to start QEMU. Use `--build` for image dependencies.

## ISO and OVA export

[![Export the same build as ISO and OVA and inspect the file sizes](https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.4.0/docs/assets/demo/export.gif)](https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.4.0/docs/assets/demo/export.gif)

Export an existing build without recompiling it. The example shows two export runs from the same image. The CLI checks that the OVA contains the original ISO.

~~~sh
appliance export ../candidate.iso
appliance export ../candidate.ova
~~~

OVA export requires VirtualBox and disk image tools.

### Build formats

| Output | Command | Purpose |
| --- | --- | --- |
| ISO | `appliance build --format iso` | Bootable image |
| OVA | `appliance build --format ova` | VirtualBox appliance export |
| Both | `appliance build --format both` | Produce both artifacts in one build |

Build artifacts are stored in `.appliance/`.

Run `appliance doctor --format both --provider virtualbox` to check the tools required for that workflow.

## Build your application

Add a custom command and a startup service:

~~~sh
appliance add command status
appliance add service worker --layout module
~~~

~~~text
edge/
├── appliance.toml
├── Cargo.toml
├── system.rs
├── commands/
│   └── status.rs
└── services/
    └── worker/
        ├── main.rs
        └── implementation.rs
~~~

The CLI scaffolds the sources and prints the required Cargo and SDK registrations. Define service dependencies, users, network, storage and assets in the Rust system specification. Existing sources are preserved.

## Guest diagnostics

[![Check the guest kernel and read the worker log from the host](https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.4.0/docs/assets/demo/guest.gif)](https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.4.0/docs/assets/demo/guest.gif)

The runtime example runs a worker that logs to `/var/log/worker.log`. To inspect it, start the guest with the development channel enabled.

~~~sh
appliance run --provider qemu --dev-exec
~~~

In a second terminal, open the same project and run the following commands. Substitute your service’s log path if you use a different project.

~~~sh
appliance exec -- uname -sr
appliance exec -- cat /var/log/worker.log
~~~

The development channel passes arguments directly, runs with an unprivileged guest identity and returns stdout, stderr and the exit status. It is absent on normal boots and is not a production remote shell. VirtualBox supports the same opt-in workflow.

For regular administration, enroll a user through the trusted guest console. Authorized users can inspect guest metrics and journals using the runtime SDK and observability utility.

## Commands

| Command | Purpose |
| --- | --- |
| `appliance new [NAME]` | Create an independent project |
| `appliance add command NAME` | Scaffold a Rust command |
| `appliance add service NAME` | Scaffold a startup service |
| `appliance doctor` | Diagnose required host tools |
| `appliance prepare` | Restore the backend and SDK |
| `appliance build` | Build an appliance image |
| `appliance export FILE` | Export a previously built image |
| `appliance run` | Boot a development VM |
| `appliance exec -- COMMAND` | Execute a command inside an opted-in guest |
| `appliance release NAME` | Save a local image release |
| `appliance activate NAME` | Select a saved release |
| `appliance backend list` | Inspect cached backends |
| `appliance backend install FILE --sha256 HASH` | Install a verified backend archive |

For the flags supported by your installed version, run:

~~~sh
appliance --help
appliance build --help
appliance run --help
~~~

## Backend and cache

Projects that use a cached release backend pin its platform version and checksum. A source backend points to a local checkout. Release artifacts are verified against their SHA-256 checksum, then reused from a local cache.

~~~sh
appliance backend list
appliance backend install /path/to/backend.tar.gz --sha256 HASH
~~~

Replace `HASH` with the trusted digest for that archive. The cache uses `$XDG_CACHE_HOME/appliance` or `$HOME/.cache/appliance`; set `APPLIANCE_CACHE_DIR` to use a different location. Commit the generated backend pins alongside your project sources.

After cloning or moving a project, restore its SDK link with:

~~~sh
appliance prepare
~~~

## Troubleshooting

Start with `appliance doctor` and choose the format and provider that match your workflow. In the diagnostic output, `MISSING` means a required tool is absent; `WARN` identifies optional tools or fallback paths.

For example, the CLI guide shows these checks from a real Debian 13 host validation:

~~~text
Host
  OK       Debian GNU/Linux 13 (trixie) / x86_64
Image tools
  OK       grub-mkrescue
  OK       xorriso
  OK       mcopy
  OK       mformat
~~~

This is an excerpt, not a complete list of dependencies. See the [CLI guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/cli.md) for host setup and diagnostics. Include the CLI and backend versions, host environment, command and relevant output when [reporting an issue](https://github.com/NameOfShadow/appliance-rs/issues).

## Documentation

| Guide | Purpose |
| --- | --- |
| [Appliance RS](https://github.com/NameOfShadow/appliance-rs) | Platform overview and architecture |
| [CLI reference](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/cli.md) | Commands and host requirements |
| [Runtime SDK](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/runtime-sdk.md) | Guest services, control and metrics |
| [Development exec](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/development-exec.md) | Development-only command channel |
| [Guest access](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/guest-access.md) | Accounts, enrollment and permissions |
| [Build lifecycle](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/build-lifecycle.md) | Build steps, first boot and reconciliation |
| [Signed updates](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/signed-updates.md) | Installed systems, trial boots and recovery |
| [Backend cache](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/backend-cache.md) | Verification and offline builds |

## Project status

The 0.4.0 CLI package was installed offline in a Debian 13 container. The matching SDK package compiled in release mode. The runtime example built on NixOS booted in QEMU and VirtualBox.

[Project roadmap](https://github.com/NameOfShadow/appliance-rs/blob/v0.4.0/docs/roadmap.md) | [Releases](https://github.com/NameOfShadow/appliance-rs/releases) | [Report an issue](https://github.com/NameOfShadow/appliance-rs/issues)

## License

MIT. See [LICENSE](https://github.com/NameOfShadow/appliance-rs/blob/main/LICENSE).
