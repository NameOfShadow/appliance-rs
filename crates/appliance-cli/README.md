<div align="center">

# Appliance CLI

**Create, build and run Linux appliances from your terminal.**

[![crates.io](https://img.shields.io/crates/v/appliance-cli?style=flat-square&logo=rust)](https://crates.io/crates/appliance-cli)
[![Downloads](https://img.shields.io/crates/d/appliance-cli?style=flat-square)](https://crates.io/crates/appliance-cli)
[![CI](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml)
[![GitHub release](https://img.shields.io/github/v/release/NameOfShadow/appliance-rs?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/releases)
[![License](https://img.shields.io/crates/l/appliance-cli?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/blob/main/LICENSE)

[Install](#install) | [Quick start](#quick-start) | [Commands](#commands) | [Documentation](#documentation)

</div>

The official host CLI for [Appliance RS](https://github.com/NameOfShadow/appliance-rs). Scaffold independent Rust projects, build bootable Linux images and test them in QEMU or VirtualBox — all with a single command-line tool.

## Install

~~~sh
cargo install appliance-cli --locked
appliance --version
~~~

The Cargo package is `appliance-cli`; the installed executable is `appliance`.

**Host requirements:** Linux x86_64, Rust/Cargo and standard image-building tools. Nix is optional. Use `appliance doctor` to check dependencies for the selected image format and VM provider.

> **Version note:** The public package installs the currently published CLI. The examples below use 0.3.0 and require its matching CLI and verified backend. The CI badge tracks the public `main` branch.

From a prepared 0.3 platform checkout, install the development CLI with `cargo install --path crates/appliance-cli --locked` and select the matching prepared source backend or an installed verified archive. See [backend cache](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/backend-cache.md).

## Quick start

Create a project, validate the host, build an ISO and boot the guest with QEMU.

~~~sh
appliance new my-app
cd my-app
appliance doctor --format iso --provider qemu
appliance build
appliance run --provider qemu --enroll admin
~~~

Complete enrollment in the trusted guest console. Subsequent boots use `appliance run --provider qemu`. The built appliance runs independently of the host CLI and SDK.

## Choose your build output

| Output | Command | Purpose |
| --- | --- | --- |
| ISO | `appliance build --format iso` | Bootable image |
| OVA | `appliance build --format ova` | VirtualBox appliance export |
| Both | `appliance build --format both` | Produce both artifacts in one build |

Artifacts are stored in `.appliance/`. OVA export requires VirtualBox's VBoxManage and disk image tools. To export from the previous build without recompiling the project:

~~~sh
appliance export candidate.ova
~~~

Run `appliance doctor --format both --provider virtualbox` to check the tools required for that workflow.

## Build your application

Add a custom command and a startup service:

~~~sh
appliance add command status
appliance add service worker --layout module
~~~

~~~text
my-app/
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

## Develop inside the guest

For short development diagnostics, start a guest with the command channel explicitly enabled:

~~~sh
appliance run --provider qemu --dev-exec
~~~

From a second terminal in the same project:

~~~sh
appliance exec -- mkdir -p /data/test
appliance exec -- ls -la /data
appliance exec --timeout 5 -- id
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
| `appliance backend list` | Inspect cached backends |
| `appliance backend install FILE --sha256 HASH` | Install a verified backend archive |

For the flags supported by your installed version, run:

~~~sh
appliance --help
appliance build --help
appliance run --help
~~~

## Backend and cache

Projects pin the platform version and backend checksum. Release artifacts are verified against their SHA-256 checksum, then reused from a local cache.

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

This is an excerpt, not a complete list of dependencies. See the [CLI guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/cli.md) for host setup and diagnostics. Include the CLI and backend versions, host environment, command and relevant output when [reporting an issue](https://github.com/NameOfShadow/appliance-rs/issues).

## Documentation

| Guide | Purpose |
| --- | --- |
| [Appliance RS](https://github.com/NameOfShadow/appliance-rs) | Platform overview and architecture |
| [CLI reference](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/cli.md) | Commands and host requirements |
| [Runtime SDK](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/runtime-sdk.md) | Guest services, control and metrics |
| [Development exec](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/development-exec.md) | Development-only command channel |
| [Guest access](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/guest-access.md) | Accounts, enrollment and permissions |
| [Backend cache](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/backend-cache.md) | Verification and offline builds |

## Project status

Version 0.3.0 passed native build and runtime acceptance in a clean Debian 13 VM, including isolated Cargo installation, project scaffolding, doctor checks, ISO build and export, QEMU guest authentication, development exec, service supervision, journals, metrics and reboot persistence. Targeted VirtualBox enrollment, development exec, password rotation and reboot persistence tests also passed, as did OVA export and import boot.

These are targeted acceptance results; see the project roadmap for release status.

[Project roadmap](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/roadmap.md) | [Releases](https://github.com/NameOfShadow/appliance-rs/releases) | [Report an issue](https://github.com/NameOfShadow/appliance-rs/issues)

## License

MIT. See [LICENSE](https://github.com/NameOfShadow/appliance-rs/blob/main/LICENSE).
