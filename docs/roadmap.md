# Appliance RS — Product Roadmap

The 0.3.0 release established the Rust SDK and guest access model. The 0.4 line adds build steps, guest lifecycle management and signed updates.

## Product vision

Appliance RS is a Rust-first toolkit for creating specialized, self-contained Linux virtual appliances from independent projects. The developer supplies application logic; the platform supplies the operating system, image construction, lifecycle, service manager, networking, storage, authentication and management APIs. The end user should install a finished ISO or import an OVA, finish secure initial setup and use the product.

The developer should not have to work on the platform repository, write long Linux shell scripts, assemble a distribution manually or study all Linux internals to create a normal appliance.

Design inspirations are Packer for repeatable images, Ansible for declarative configuration, Terraform for planned and repeatable infrastructure changes, and dependency-aware modern init systems for service supervision. Appliance RS is a specialized tool, not a clone of these products.

### Core principles
- Rust first. Build on a Linux x86_64 host without requiring Nix. NixOS gets explicit support, but ordinary distributions must be first-class.
- Only a small set of basic project templates. No template or special SDK method for every application type. Provide reusable components, and document real application examples separately.
- A single typed, versioned SDK with declarative build-time specifications and secure runtime administration. No shell-text parsing for normal system operations.
- Finished bootable artifacts must be independently usable. Do not copy the host's data, credentials, caches or unnecessary build tools into the image.
- Security, predictable errors and reproducibility take precedence over feature count; report actual tests rather than claiming simulated or unverified deployment success.
- English CLI, documentation, examples and release notes.

## Earlier releases (0.2.x)

Existing platform foundations:
- Standalone appliance CLI, independently generated Rust projects, backend release downloads, checksum pinning, local cache and source backend.
- Linux image construction with a small Rust init runtime, BusyBox, GRUB and kernel profiles (minimal, network, firewall, storage).
- Rust SDK for binaries, assets, network interfaces, storage, services, dependencies, readiness checks, restart policies, logs and explicit data migrations.
- Management through a privileged local socket: service status/start/stop/restart and network configuration read/apply; network changes are not guaranteed to roll back on failure.
- Persistent ext4 data disk, VM startup/shutdown through VirtualBox/QEMU, ISO and OVA export, local host-side release activation and optional signatures.
- File-to-socket sendfile support (not a general zero-copy network engine).

Gaps at the 0.2.x baseline: restricted manifest parser, root guest console, incomplete user authentication, incomplete runtime SDK, no guest A/B or automatic data rollback, limited QEMU lifecycle controls, and no generic package resolver, advanced network engine or first-class build hooks.

References: [README](../README.md), [CLI guide](cli.md), [runtime SDK](runtime-sdk.md), [backend cache](backend-cache.md), [changelog](../CHANGELOG.md).

## Milestone 0.2.x — completed implementation

- [x] Linux-first host tooling: prefer normal Linux tools on PATH; Nix is optional. No claim of an exhaustive distro matrix.
- [x] CLI presentation, English help and diagnostics, doctor, terminal-aware progress, backend download/checksum/cache and ISO/OVA format selection.
- [x] Configurable guest command profiles, essential applet protection and strict detection of excluded applets still compiled into BusyBox.
- [x] Build and export hardening: ISO cache, corruption recovery, OVA verification, shared libraries and guest-root dynamic loader resolution for tested applications.
- [x] Local acceptance: 47 tests, formatting, Clippy, isolated crate install, real dynamic-app boot, QEMU cache repair and rebuilt BusyBox exclusion on Ubuntu.
- [x] 0.2.1 released on GitHub; 0.2.2 code pushed to main at [d7e0c1b](https://github.com/NameOfShadow/appliance-rs/commit/d7e0c1bdbefac203a171d3f3d7da851a9dfe13f3).
- [x] 0.2.2 CI passed.
- [x] crates.io Trusted Publishing configured for the GitHub release workflow.

**Moved to ongoing hardening, not claimed complete:** advanced dynamic-loader search semantics, GRUB module cache invalidation, broader VM lifecycle/boot matrix, complete machine-readable diagnostics and performance baselines. Do not equate local acceptance with an exhaustive portability or compatibility guarantee.

## Milestone 0.3 — unified Rust SDK and secure guest system

### Completed and verified

- [x] Modular Rust scaffold and independent application projects; interactive and non-interactive creation.
- [x] Scaffolding for Rust commands and services; component directories created on demand, existing files preserved.
- [x] Typed Rust build specifications, SDK-managed binaries and compatible prebuilt executables; legacy format-1 build compatibility.
- [x] Actual CLI ISO build and QEMU boot of generated commands and services.
- [x] Opt-in QEMU development exec: selection of the running guest, unprivileged direct argument execution, stdout/stderr, exit status, deadlines, cancellation and persistent data.
- [x] Authenticated guest console, locked root, administrator enrollment, declarative users/groups, service identities and file ownership.
- [x] Kernel peer authorization for local runtime control; account lock/unlock and last-administrator protection.
- [x] Dependency graph validation during build, bounded parallel startup, readiness checks, restart backoff, failure isolation and reverse-dependency shutdown.
- [x] Bounded system/service journal, stdout/stderr capture, filtering and persistent retention where persistent storage is configured.
- [x] Authorized runtime SDK and appliance-observe system/service metrics.
- [x] Targeted real QEMU regression coverage, including reboot persistence, authorization, dependency cycles, readiness, shutdown and filesystem checks.

### Additional verified candidate checks

- [x] Targeted VirtualBox guest test: incorrect current password rejected, password rotated, old password rejected after reboot and new password accepted.
- [x] Targeted VirtualBox guest test: enrollment, unprivileged exec, stdout/stderr and exit status, persistent data, and disabled development ports on ordinary boot.
- [x] Clean Debian 13 VM acceptance with native build tools, isolated Cargo installation, fresh project ISO build and QEMU guest checks.
- [x] OVA export of the Debian-built ISO, VirtualBox import and boot, ACPI shutdown and ext4 data disk verification.
- [x] Local release workflow, version and commit gate checks.
- [x] English project and CLI READMEs, including tag-pinned links verified against local candidate files and the packaged Cargo README.

## Milestone 0.4 — lifecycle, declarative configuration and signed updates

- [x] [Build lifecycle](build-lifecycle.md): format-2 manifests, ordered host steps, Rust, inline TOML or Python specification providers, first boot and reconciliation.
- [x] [Guest access](guest-access.md): scoped read and mutation permissions for declared identities, including read-only and administrator-only policies.
- [x] [Installed systems](signed-updates.md): product signatures, A/B userspace slots, trial boots, recovery and offline data migration. The boot media retains the trusted kernel; updates use a local inbox.
- [x] [Python application example](../examples/guest-python/README.md): opt-in packaged target interpreter and dependencies. Minimal Rust-only images omit Python.
- [x] [Runtime SDK](runtime-sdk.md): versioned Rust and optional Python clients for authorized guest management, service control and observability.
- [x] Native Debian 13 userspace release compilation and offline CLI installation; real ISO/OVA boot and shutdown in QEMU and VirtualBox.

### 0.4.0 verification

The runtime example started its worker on QEMU and VirtualBox. Separate migration tests interrupted a data write and a restore, rejected a corrupt backup, and verified a byte-identical restore. When the trial missed its health deadline, the watchdog rebooted into recovery. After restore, the offline tool refused the old sequence and the authenticated guest rejected the schema change.

## Milestone 0.5+ — SDK evolution and ecosystem expansion

- **Reorganize by responsibility first.** Make this one of the first 0.5 tasks, before expanding the SDK. Group runtime code in `src/`, integration tests in `tests/`, and the contents of `tools/`, `scripts/`, `python/` (the Python SDK), and `docs/` by domain. Keep `examples/` largely as it is and favor shallow directories so contributors and coding agents can find relevant files without reading unrelated ones. Keep the 0.4 layout stable.
- **SDK evolution.** Extend the typed build and runtime APIs for system management, services, networking, storage, permissions, updates, and observability. Rust remains primary; the optional Python SDK follows the same versioned contracts and authorization boundary. Keep the host specification provider separate from the guest client; Python and other language bindings remain optional.
- Support YAML as an additional declarative configuration front end, using the same validated system model as Rust, TOML and Python.
- Improve CI/CD support with reusable build and verification workflows, faster CI, and documented integration with external automation.
- **Standardize the VM provider contract.** Give QEMU, VirtualBox, and a future VMware Workstation provider the same Appliance CLI workflows for provider discovery and `appliance doctor`, VM creation or import, `run`, `stop`, `remove`, `run --recreate`, opt-in development `exec`, persistent disks, and networking where applicable. Use provider adapters for equivalent operations. Publish a capability matrix for supported host and provider versions, and return clear unsupported-operation errors for genuinely hypervisor-specific features. In 0.4, `stop` and `remove` are VirtualBox-only, while development exec is available for QEMU and VirtualBox.
- **Evaluate first-class VMware Workstation support.** Use the shared provider contract as the feature-parity target and validate a VMware-compatible OVA export. Start on Linux with the NixOS package and host module. Use real end-to-end tests of OVA import, ISO boot, and the full guest lifecycle, including graceful shutdown and data persistence, to establish a supported host, kernel, and Workstation version matrix. Set delivery timing after compatibility and parity are verified.
- Benchmark actual packet processing hardware before adopting AF_XDP/UMEM. Separate management and packet-processing planes; probe driver capabilities, support explicit fallback, bounded queues and backpressure. Measure throughput, latency, CPU, packet loss and native-vs-copy mode honestly.
- Add a small number of demonstrable application examples, quality tutorials, an SDK API reference and an optional showcase terminal GIF. Avoid scope creep into general-purpose infrastructure orchestration or a desktop distribution.

### 0.6 — optional boot and console themes

- Offer an opt-in lightweight graphical boot and console theme module, without requiring a desktop environment. Keep the minimal image and headless serial console unchanged when disabled or no display is available.
- Support theme manifests and image assets, custom layouts, typography, colors, animated logos and progress indicators driven by actual init and service readiness events. Provide built-in themes and a preview tool without rebuilding the image.
- Provide consistent themes for startup, update, error, shutdown and local sign-in; preserve the existing authentication and recovery mechanisms and expose useful diagnostics on failure.
- Test supported virtual displays, fallback to the text console and reliable handoff to authentication. Theme failures must never block boot or hide recovery access.

## Milestone 1.0 — stable platform for independent developers

A 1.0 release should be a stability and production-readiness milestone, not an arbitrary number of functions. Freeze and document a versioned Rust SDK and control protocol, maintain compatibility/migration policy, support secure account enrollment, a dependency-aware init, verified build/export, persistent storage, observability APIs and independently published signed updates with A/B recovery.

**Acceptance:** an unrelated developer can create, install, administer, monitor, safely update and recover their own appliance without modifying the Appliance RS repository. Minimal images remain minimal; integrations and language bindings are optional. Demonstrate reproducible builds and real virtual-machine tests, documented security boundaries, failure/recovery cases, and backward compatibility. Publish compatibility matrix, CLI and SDK references, and a migration guide. Additional language bindings are not a blocker for 1.0. Provide optional CI/CD workflow templates, popular-language README translations and evaluate Windows host support; macOS depends on demand and reliable testing.

## Beyond 1.0 — optional Studio (future concept)

Consider an independent web interface after the CLI, SDK and runtime APIs mature. It could show build progress and history, VM boot/test demonstrations, version comparisons, releases, notifications, download statistics and documentation. Keep all functionality available through the CLI; the guest must not depend on Studio. This is a future concept, not a 0.3 or 1.0 release commitment.

## Release quality gates (all milestones)

- Public APIs have explicit versions, error types, examples and migration guidance.
- CI tests formatting/lint, unit/integration, CLI installation from published package, clean and cached builds, image checksums, real QEMU and VirtualBox boot where available.
- Security regression tests: non-root access, authorization, sanitized logs, safe secret provisioning, malicious/invalid configuration, dependency cycles and interrupted lifecycle steps.
- Reproducible and useful failure reports; no claim of a platform or VM provider not tested. Maintain actual compatibility matrix.
- Publish English CLI and SDK Markdown docs, release notes, artifact digests and evidence of acceptance criteria. No release without passing checks and explicit readiness.
