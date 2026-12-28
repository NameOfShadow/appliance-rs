<div align="center">

<img src="docs/assets/appliance-banner.png" alt="appliance" width="100%">

**Build your own Linux appliance.**

[![crates.io](https://img.shields.io/crates/v/appliance-cli?style=flat-square)](https://crates.io/crates/appliance-cli)
[![GitHub release](https://img.shields.io/github/v/release/NameOfShadow/appliance-rs?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/releases)
[![Rust](https://img.shields.io/badge/built%20with-Rust-dea584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Linux](https://img.shields.io/badge/host-Linux%20x86__64-444?style=flat-square&logo=linux)](#requirements)

[Quick start](#quick-start) | [Architecture](#architecture) | [Documentation](#documentation) | [Roadmap](#roadmap)

</div>

Appliance RS is a Rust-first toolkit for creating self-contained Linux virtual appliances. Write your application, describe the system it needs, and build a bootable appliance without maintaining a Linux distribution.

## What you can build

Package network services, storage appliances, internal web applications and dedicated infrastructure products. The toolkit supplies a Linux kernel, configurable BusyBox, Rust init, persistent storage, supervised services and a repeatable image build.

The 0.3 development branch adds modular Rust projects, authenticated guest consoles, development-only command execution and typed runtime observability. Public release is pending.

## Quick start

### Requirements

- Linux x86_64 host with Rust and Cargo.
- Standard image-building tools, checked by appliance doctor.
- QEMU for VM testing; VirtualBox for OVA export and VirtualBox workflows.

### Install

~~~sh
cargo install appliance-cli --locked
appliance --version
~~~

This installs the published CLI. The examples below target the 0.3 development branch; use its matching development CLI and prepared backend until 0.3 is published.

From a prepared platform checkout, install the development CLI with `cargo install --path crates/appliance-cli --locked` and set `APPLIANCE_BACKEND` to that checkout or use its verified backend archive. See [backend cache](docs/backend-cache.md).

### Create and build

~~~sh
appliance new edge
cd edge
appliance doctor --format iso --provider qemu
appliance build
appliance run --provider qemu --enroll admin
~~~

Complete the initial administrator enrollment in the trusted guest console. Later boots use `appliance run --provider qemu`. Use `appliance build --format both` to produce ISO and OVA outputs when the required export tools are available. Artifacts live in `.appliance/`.

## Projects and components

The Rust system specification is the entry point for configuring the guest. Keep the project small and add modules as the application grows.

~~~sh
appliance add command status
appliance add service worker --layout module
~~~

The CLI creates the component source files and prints the registrations to add to your Cargo configuration and system specification. It preserves existing files.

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

## Guest development

To execute short development diagnostics without opening a guest console, opt in explicitly:

~~~sh
appliance run --provider qemu --dev-exec
~~~

From another terminal in the same project:

~~~sh
appliance exec -- mkdir -p /data/test
appliance exec -- ls -la /data
appliance exec --timeout 5 -- id
~~~

The development channel runs as an unprivileged user, passes arguments directly, returns stdout, stderr and the exit status, and is absent on normal boots. VirtualBox supports the same opt-in workflow. See [development exec](docs/development-exec.md) for provider-specific options, its trust boundary and resource limits.

## Runtime

The system specification describes applications, users, network, storage and services. The Rust init process starts independent services concurrently, waits for declared readiness, handles bounded retries and stops services in dependency order.

Guest consoles require authentication. Initial administrators are enrolled explicitly; root is locked by default. Users can change their passwords through the authenticated guest console. Local control and observability use kernel peer authorization.

Inside an enrolled administrator's guest session:

~~~sh
appliance-observe metrics system
appliance-observe metrics service worker
~~~

The SDK provides typed system and service snapshots and a bounded journal with severity, time and service filters. External monitoring collectors are optional, not part of the base image.

## Architecture

~~~text
+--------------------------------------+
|         Application project          |
| Rust specification, binaries, assets |
+--------------------------------------+
                   |
                   v
+--------------------------------------+
|   appliance CLI + verified backend   |
+--------------------------------------+
                   |
                   v
+--------------------------------------+
|         Bootable ISO or OVA          |
+--------------------------------------+
                   |
                   v
+--------------------------------------+
|           Linux appliance            |
|   Rust init + application services   |
+--------------------------------------+
~~~

The CLI and build tools run on the host. The generated system runs independently in the guest; the host SDK and build dependencies are not required there.

## Documentation

| Guide | Purpose |
| --- | --- |
| [CLI reference](docs/cli.md) | Build, export, run and troubleshoot |
| [Runtime SDK](docs/runtime-sdk.md) | Service lifecycle, control and metrics |
| [Guest access](docs/guest-access.md) | Accounts, enrollment and permissions |
| [Development exec](docs/development-exec.md) | Opt-in command channel |
| [Backend cache](docs/backend-cache.md) | Backend verification and reuse |
| [CLI crate](https://crates.io/crates/appliance-cli) | Published Cargo package |
| [Releases](https://github.com/NameOfShadow/appliance-rs/releases) | Published versions and artifacts |

## Roadmap

<div align="center">
<picture>
  <source media="(max-width: 600px)" srcset="docs/assets/roadmap-mobile.svg">
  <img src="docs/assets/roadmap.svg" alt="Project roadmap" width="680">
</picture>
</div>

[Full project roadmap](docs/roadmap.md)

## Project status

The 0.3 candidate passed native build and runtime acceptance in a clean Debian 13 VM. The packaged CLI created a fresh Rust project, built and exported its ISO, and booted it in QEMU. Guest tests covered authentication, password rotation, development exec, service supervision, journal filters, metrics and reboot persistence. Targeted VirtualBox tests passed enrollment, development exec, password rotation and reboot persistence. The Debian-built ISO also booted after OVA export and VirtualBox import.

## Contributing

Issues, reproducible bug reports, documentation improvements and focused pull requests are welcome. Include the CLI and backend versions, host environment, command, expected behavior and relevant output.

## License

MIT. Bundled Linux, BusyBox and other components retain their respective licenses. See [LICENSE](LICENSE) and [THIRD_PARTY.md](THIRD_PARTY.md).
