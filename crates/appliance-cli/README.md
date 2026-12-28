<div align="center">

# Appliance CLI

**From a Rust project to a bootable Linux appliance.**

[![crates.io](https://img.shields.io/crates/v/appliance-cli?style=flat-square&logo=rust)](https://crates.io/crates/appliance-cli)
[![Downloads](https://img.shields.io/crates/d/appliance-cli?style=flat-square)](https://crates.io/crates/appliance-cli)
[![GitHub release](https://img.shields.io/github/v/release/NameOfShadow/appliance-rs?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/releases)
[![License](https://img.shields.io/crates/l/appliance-cli?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/blob/main/LICENSE)

[Install](#install) | [Quick start](#quick-start) | [Commands](#commands) | [Documentation](#documentation)

</div>

The official host CLI for [Appliance RS](https://github.com/NameOfShadow/appliance-rs). Create an independent project, compose its Linux system with the Rust SDK, build an ISO or OVA, and run it in a virtual machine.

## Built for appliance development

- **Independent projects.** Work in your own repository, not a platform checkout.
- **Reproducible backends.** Pin the backend version and checksum; cache verified release artifacts locally.
- **Native Linux builds.** Use standard tools with actionable dependency checks, without requiring Nix.
- **One system specification.** Package Rust programs, compatible binaries, assets, networking, storage and startup services.
- **Development workflow.** Build, boot and diagnose the guest from the same CLI.

## Install

~~~sh
cargo install appliance-cli --locked
appliance --version
~~~

The Cargo package is `appliance-cli`; the installed executable is `appliance`.

**Requirements:** Linux x86_64, Rust/Cargo and image-building tools. The doctor command checks the dependencies needed by the selected format and VM provider.

The public package is the currently published version. Examples for the new project structure and guest exec below target the 0.3 development branch and require its matching CLI and backend. From a prepared platform checkout, use `cargo install --path crates/appliance-cli --locked` and select the matching prepared source backend or an installed verified archive.

## Quick start

Create a project, build an ISO and boot it with QEMU.

~~~sh
appliance new my-app
cd my-app
appliance doctor --format iso --provider qemu
appliance build
appliance run --provider qemu --enroll admin
~~~

The first build prepares the matching backend and SDK. Complete enrollment in the trusted guest console; later boots use `appliance run --provider qemu`. The exported image runs independently of the host.

| Output | Command |
| --- | --- |
| ISO | `appliance build --format iso` |
| OVA | `appliance build --format ova` |
| Both | `appliance build --format both` |

OVA export requires VirtualBox's VBoxManage and disk image tools. Build artifacts live in `.appliance/`. Export a previously built image with `appliance export candidate.ova`.

## Build your application

Add a command and a service without creating a large template project:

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

The CLI creates the sources and prints the required Cargo and SDK registrations. Define service dependencies, users, network, storage and assets in the Rust system specification. Existing sources are preserved.

## Development guest

Start the guest with development exec explicitly enabled:

~~~sh
appliance run --provider qemu --dev-exec
~~~

Use a second terminal in the project:

~~~sh
appliance exec -- mkdir -p /data/test
appliance exec -- ls -la /data
appliance exec --timeout 5 -- id
~~~

The development channel passes arguments directly, runs with an unprivileged guest identity and returns stdout, stderr and the exit status. It is not enabled on normal boots and is not a production remote shell.

For secure initial console setup, start a QEMU guest with an enrollment account:

~~~sh
appliance run --provider qemu --enroll admin
~~~

Once enrolled, authorized users can inspect the guest's journal and metrics using the guest SDK and observability utility. See the [guest access guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/guest-access.md) for security and enrollment details.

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

Run `appliance --help` or the command's help option for flags and the exact options supported by your installed version.

## Backend and cache

Artifacts are downloaded from the platform release and verified against their SHA-256 checksum. Subsequent projects reuse the local cache.

~~~sh
appliance backend list
appliance backend install /path/to/backend.tar.gz --sha256 HASH
~~~

The cache uses `$XDG_CACHE_HOME/appliance` or `$HOME/.cache/appliance`. Set `APPLIANCE_CACHE_DIR` to choose another location. Commit the generated backend pins alongside your project sources. Restore the SDK link with `appliance prepare` after cloning or moving a project.

## Documentation

| Guide | Purpose |
| --- | --- |
| [Appliance RS](https://github.com/NameOfShadow/appliance-rs) | Project overview |
| [CLI reference](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/cli.md) | Commands and host requirements |
| [Runtime SDK](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/runtime-sdk.md) | Guest services, control and metrics |
| [Development exec](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/development-exec.md) | Development-only command channel |
| [Guest access](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/guest-access.md) | Accounts, enrollment and permissions |
| [Backend cache](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/backend-cache.md) | Verification and offline builds |

## Roadmap

<div align="center">
<img src="https://raw.githubusercontent.com/NameOfShadow/appliance-rs/v0.3.0/docs/assets/roadmap.svg" alt="Project roadmap" width="680">
</div>

[Full roadmap](https://github.com/NameOfShadow/appliance-rs/blob/v0.3.0/docs/roadmap.md) | [Releases](https://github.com/NameOfShadow/appliance-rs/releases) | [Report an issue](https://github.com/NameOfShadow/appliance-rs/issues)

The 0.3 candidate passed native build and runtime acceptance in a clean Debian 13 VM. The isolated Cargo installation passed version, scaffolding, doctor, build, ISO export and QEMU checks. Guest tests covered authentication, password rotation, development exec, service supervision, journals, metrics and reboot persistence. Targeted VirtualBox tests passed enrollment, development exec, password rotation and reboot persistence. The Debian-built ISO also booted after OVA export and VirtualBox import.

## License

MIT. See [LICENSE](https://github.com/NameOfShadow/appliance-rs/blob/main/LICENSE).
