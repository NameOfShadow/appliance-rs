<div align="center">

<img src="docs/assets/appliance-banner.png" alt="Appliance RS" width="100%">

**From Rust application to a bootable Linux appliance.**

[![crates.io](https://img.shields.io/crates/v/appliance-cli?style=flat-square)](https://crates.io/crates/appliance-cli)
[![CI](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml)
[![GitHub release](https://img.shields.io/github/v/release/NameOfShadow/appliance-rs?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/releases)
[![Rust](https://img.shields.io/badge/built%20with-Rust-dea584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Linux](https://img.shields.io/badge/host-Linux%20x86__64-444?style=flat-square&logo=linux)](#requirements)
[![License](https://img.shields.io/badge/license-MIT-444?style=flat-square)](LICENSE)

[Quick start](#quick-start) | [Rust SDK](#define-your-system-in-rust) | [Architecture](#architecture) | [Documentation](#documentation) | [Roadmap](#roadmap)

</div>

Appliance RS is a Rust-first toolkit for building self-contained Linux virtual appliances from independent application projects. Define your system in Rust, package it as a bootable ISO or OVA, and run it without maintaining your own Linux distribution.

Build network services, storage appliances, internal web applications and dedicated infrastructure products. Focus on the application; Appliance RS provides the operating system and runtime.

![Appliance RS creates a Rust project, checks the host, builds an ISO and boots it in headless QEMU before shutdown.](docs/assets/demo/appliance-v0.3.0-contrast.gif)

*Recorded with the released Appliance RS 0.3.0 CLI. The backend cache was preloaded and idle waits were shortened.* [Reproduce the demo](docs/assets/demo/README.md)

## Why Appliance RS?

- **Rust-first system specification.** Configure users, networking, storage, binaries, assets and services in one typed Rust SDK.
- **Independent projects.** Develop in your own repository, with version-pinned, checksum-verified backends and a reusable local cache.
- **Bootable deliverables.** Build native Linux images, export ISO or OVA and boot them in QEMU or VirtualBox.
- **Managed runtime.** Linux, configurable BusyBox and Rust init provide service dependencies, readiness checks, restart policies and persistent storage.
- **Secure guest access.** Authenticated consoles, explicit administrator enrollment, locked root and local peer-authorized management.
- **Developer tools.** Scaffold Rust components, diagnose guest issues through an opt-in command channel and read typed metrics and journals.

**When to choose it:** use Appliance RS when your deliverable should be a complete bootable system, not just an application package. A container workflow remains a better fit when the application is meant to run on an existing container host; a general-purpose Linux image is better when you want to assemble and maintain the operating system yourself.

> **Version note:** The examples below use 0.3.0 and require its matching CLI and verified backend. The CI badge tracks the public `main` branch.

## Quick start

### Requirements

- Linux x86_64 host with Rust and Cargo.
- Standard image-building tools, checked by `appliance doctor`.
- QEMU for VM testing; VirtualBox for OVA export and VirtualBox workflows.

### Install

To install the currently published CLI:

~~~sh
cargo install appliance-cli --locked
appliance --version
~~~

For the 0.3.0 examples, install the matching CLI from a prepared platform checkout and set `APPLIANCE_BACKEND` to that checkout, or use its verified backend archive.

~~~sh
cargo install --path crates/appliance-cli --locked
~~~

See [backend cache](docs/backend-cache.md) for backend preparation.

### Create, build and run

~~~sh
appliance new edge
cd edge
appliance doctor --format iso --provider qemu
appliance build
appliance run --provider qemu --enroll admin
~~~

Complete the initial administrator enrollment in the trusted guest console. Later boots use `appliance run --provider qemu`.

Build outputs are stored in `.appliance/`. Use the format flag to select the artifact you need:

| Artifact | Build command |
| --- | --- |
| ISO | `appliance build --format iso` |
| OVA | `appliance build --format ova` |
| Both | `appliance build --format both` |

OVA export requires the corresponding host tools.

## Define your system in Rust

An appliance is more than a binary. Describe how it starts, where its data lives, and what must be ready before a service runs.

~~~rust
use appliance_sdk::prelude::*;

let app = ApplianceSpec::new("edge")
    .source_root(env!("CARGO_MANIFEST_DIR"))
    .persistent_directory("/opt/edge/state")
    .service(ServiceSpec::once("prepare", "/usr/bin/prepare"))
    .service(
        ServiceSpec::restart("worker", "/usr/bin/worker")
            .after("prepare")
            .ready_file("/run/worker.ready")
            .readiness_timeout(30)
            .restart_delay(2)
            .user(65534, 65534),
    );
~~~

This specification starts the preparation task before the worker, supervises the worker, checks its readiness and persists application state. It assumes the two executables are already packaged in the image and the worker creates its readiness file. This is a specification excerpt, not a complete standalone project.

See the [Runtime SDK guide](docs/runtime-sdk.md) for the full service lifecycle and configuration options.

## Architecture

<div align="center">
<picture>
  <source media="(max-width: 600px)" srcset="docs/assets/architecture-mobile.svg">
  <img src="docs/assets/architecture.svg" alt="Host build environment creates a bootable ISO or OVA, which runs independently in a Linux guest" width="760">
</picture>
</div>

The host builds the image; the guest runs it independently. The generated appliance does not require the host SDK or build dependencies.

## Projects and components

Start with a small Rust project and grow it by adding commands and services as needed.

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

`system.rs` is the entry point for the system specification. The CLI scaffolds component sources, prints the required Cargo and SDK registrations, and preserves existing files.

## Guest development

Start a development VM with the command channel explicitly enabled:

~~~sh
appliance run --provider qemu --dev-exec
~~~

From another terminal in the same project:

~~~sh
appliance exec -- mkdir -p /data/test
appliance exec -- ls -la /data
appliance exec --timeout 5 -- id
~~~

The channel runs with an unprivileged user, passes arguments directly, and returns stdout, stderr and the exit status. It is absent on normal boots and is not a production remote shell. VirtualBox supports the same opt-in workflow. See [development exec](docs/development-exec.md) for the trust boundary, resource limits and provider-specific options.

## Runtime

The Rust init runtime starts independent services concurrently, waits for declared readiness, handles bounded retries and stops services in dependency order. Guest users can change their passwords through the authenticated console; local management uses kernel peer authorization.

Inside an enrolled administrator's guest session:

~~~sh
appliance-observe metrics system
appliance-observe metrics service worker
~~~

The SDK provides typed system and service snapshots and a bounded journal with severity, time and service filters. External monitoring collectors are optional, not part of the base image.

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

Version 0.3.0 passed native build and runtime acceptance in a clean Debian 13 VM.

| Verified area | Acceptance coverage |
| --- | --- |
| Packaged CLI | Fresh Rust project, native image build and ISO export |
| QEMU | Boot, authentication, password rotation, development exec, service supervision, journal filters, metrics and reboot persistence |
| VirtualBox | Targeted enrollment, development exec, password rotation and reboot persistence |
| OVA | Debian-built ISO exported as OVA and booted after VirtualBox import |

These are targeted acceptance results, not an exhaustive compatibility guarantee.

## Contributing

Issues, reproducible bug reports, documentation improvements and focused pull requests are welcome. Include the CLI and backend versions, host environment, command, expected behavior and relevant output.

[Report an issue](https://github.com/NameOfShadow/appliance-rs/issues)

## License

MIT. Bundled Linux, BusyBox and other components retain their respective licenses. See [LICENSE](LICENSE) and [THIRD_PARTY.md](THIRD_PARTY.md).
