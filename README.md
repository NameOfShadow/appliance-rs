<div align="center">

<img src="docs/assets/appliance-banner.png" alt="Appliance RS" width="100%">

**From Rust application to a bootable Linux appliance.**

[![crates.io](https://img.shields.io/crates/v/appliance-cli?style=flat-square)](https://crates.io/crates/appliance-cli)
[![CI](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NameOfShadow/appliance-rs/actions/workflows/ci.yml)
[![GitHub release](https://img.shields.io/github/v/release/NameOfShadow/appliance-rs?style=flat-square)](https://github.com/NameOfShadow/appliance-rs/releases)
[![Rust](https://img.shields.io/badge/built%20with-Rust-dea584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Linux](https://img.shields.io/badge/host-Linux%20x86__64-444?style=flat-square&logo=linux)](#requirements)
[![License](https://img.shields.io/badge/license-MIT-444?style=flat-square)](LICENSE)

[Quick start](#quick-start) | [Export](#iso-and-ova-export) | [Guest diagnostics](#guest-diagnostics) | [Rust SDK](#define-your-system-in-rust) | [Architecture](#architecture) | [Documentation](#documentation) | [Roadmap](#roadmap)

</div>

Define your services, files and storage in Rust. Appliance RS packages them with Linux and a Rust service manager into a bootable ISO or a VirtualBox appliance.

## Why Appliance RS?

- **Rust-first system specification.** Configure users, networking, storage, binaries, assets and services in one typed Rust SDK.
- **Independent projects.** Develop in your own repository, with version-pinned, checksum-verified backends and a reusable local cache.
- **Bootable deliverables.** Build native Linux images, export ISO or OVA and boot them in QEMU or VirtualBox.
- **Managed runtime.** Linux, configurable BusyBox and Rust init provide service dependencies, readiness checks, restart policies and persistent storage.
- **Secure guest access.** Authenticated consoles, explicit administrator enrollment, locked root and local peer-authorized management.
- **Developer tools.** Scaffold Rust components, diagnose guest issues through an opt-in command channel and read typed metrics and journals.

These examples use the 0.4.0 CLI and matching backend.

## Quick start

[![Create a Rust project and add a command and a service](docs/assets/demo/scaffold.gif)](docs/assets/demo/scaffold.gif)

The CLI creates `commands/` and `services/` when you add the first component of each kind. Follow the printed instructions to register the new binaries in `Cargo.toml` and `system.rs`.

### Requirements

- Linux x86_64 host with Rust and Cargo.
- Standard image-building tools, checked by `appliance doctor`.
- QEMU for VM testing; VirtualBox for OVA export and VirtualBox workflows.

### Install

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

See [backend cache](docs/backend-cache.md) for backend preparation.

### Create, build and run

Create a minimal project and boot it with QEMU.

~~~sh
appliance new edge
cd edge
appliance doctor --format iso --provider qemu
appliance build
appliance run --provider qemu --enroll admin
~~~

Complete the initial administrator enrollment in the trusted guest console. Later boots use `appliance run --provider qemu`.

## ISO and OVA export

[![Export the same build as ISO and OVA and inspect the file sizes](docs/assets/demo/export.gif)](docs/assets/demo/export.gif)

Export an existing build without recompiling it. The example shows two export runs from the same image. The CLI checks that the OVA contains the original ISO.

~~~sh
appliance export ../candidate.iso
appliance export ../candidate.ova
~~~

OVA export requires VirtualBox and disk image tools.

### Build formats

Build outputs are stored in `.appliance/`. Use the format flag to select the artifact you need:

| Artifact | Build command |
| --- | --- |
| ISO | `appliance build --format iso` |
| OVA | `appliance build --format ova` |
| Both | `appliance build --format both` |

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

## Guest diagnostics

[![Check the guest kernel and read the worker log from the host](docs/assets/demo/guest.gif)](docs/assets/demo/guest.gif)

The runtime example runs a worker that logs to `/var/log/worker.log`. To inspect it, start the guest with the development channel enabled.

~~~sh
appliance run --provider qemu --dev-exec
~~~

In a second terminal, open the same project and run the following commands. Substitute your service’s log path if you use a different project.

~~~sh
appliance exec -- uname -sr
appliance exec -- cat /var/log/worker.log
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

## Build lifecycle and updates

Use [build steps](docs/build-lifecycle.md) to generate assets before assembly or test the finished ISO. Existing format-1 projects can keep their Rust builder. Format 2 also supports inline TOML specifications and a host Python generator. The optional [Python runtime client](docs/runtime-sdk.md#python-runtime-client) uses the same protected management protocol; Python applications can bundle a target interpreter and locked dependencies without adding Python to Rust-only images.

For installed systems, [signed updates](docs/signed-updates.md) stage a userspace image in an inactive slot. A failed trial can fall back when the data schema is unchanged. A failed schema-changing trial requires offline recovery. A standard ISO boots its bundled system.

## Documentation

| Guide | Purpose |
| --- | --- |
| [CLI reference](docs/cli.md) | Build, export, run and troubleshoot |
| [Runtime SDK](docs/runtime-sdk.md) | Service lifecycle, control and metrics |
| [Guest access](docs/guest-access.md) | Accounts, enrollment and permissions |
| [Development exec](docs/development-exec.md) | Opt-in command channel |
| [Build lifecycle](docs/build-lifecycle.md) | Build steps, first boot and reconciliation |
| [Signed updates](docs/signed-updates.md) | Installed systems, trial boots and recovery |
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

The 0.4.0 runtime example ISO booted in QEMU and its exported OVA booted in VirtualBox. Both started the example worker. The images were built on NixOS with cached kernel and BusyBox assets.

See the [roadmap](docs/roadmap.md) for milestone scope and the [release history](https://github.com/NameOfShadow/appliance-rs/releases) for published versions.

## Contributing

Issues, reproducible bug reports, documentation improvements and focused pull requests are welcome. Include the CLI and backend versions, host environment, command, expected behavior and relevant output.

[Report an issue](https://github.com/NameOfShadow/appliance-rs/issues)

## License

MIT. Bundled Linux, BusyBox and other components retain their respective licenses. See [LICENSE](LICENSE) and [THIRD_PARTY.md](THIRD_PARTY.md).
