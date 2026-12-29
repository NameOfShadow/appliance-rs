# Appliance RS — Product Roadmap

Baseline: 0.2.1 released. 0.2.2 passed implementation, acceptance and CI; its verified changes are carried forward into 0.3.0.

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

## Current baseline (0.2.x)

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

## Milestone 0.3: unified Rust SDK and secure guest system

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

### Remaining release gates

- [ ] Owner review and successful CI for the exact 0.3.0 release commit.
- [ ] Publish the GitHub release v0.3.0 and verify automatic crates.io publication.

SSH public-key provisioning is optional future work unless a supported guest login mechanism is available. Additional monitoring exports and language bindings remain optional; the local typed metrics and journal interface does not require external collectors.

## Milestone 0.4 — lifecycle, declarative configuration and safe updates

### Build and boot lifecycle
Separate deterministic phases and execution boundaries:
1. pre_build (host): validate configuration, dependency resolution, prepare/generated assets, optional declared build steps.
2. build (host): apply declarative image spec, compile and assemble root filesystem.
3. post_build (host): artifact verification, smoke tests, signatures/checksums and optional export.
4. first_boot (guest): secure administrator enrollment, initialization of persistent data, keys, network and initial application configuration.
5. reconcile (guest): apply declared desired configuration repeatedly, with plan/diff, explicit changes, validation, stable resource identifiers, idempotency and safe failure behavior.

Hooks must be explicit, scoped, logged and have timeouts, meaningful failures, dependency declarations and predictable re-run semantics. Clearly separate host and guest side effects. Provide rollback/cleanup where safe; never silently rerun destructive migrations or arbitrary untrusted hooks. Secrets should enter at runtime through secure provisioning and never become image artifacts.

### Optional host-side Python SDK (0.4 proposal)
- Python can describe the same typed build specification without entering the guest. The CLI invokes the spec generator; Rust validates and assembles it. Spec providers can coexist only with deterministic merge rules and explicit collision errors.
- Optional host Python build hooks are never shipped in the guest. An actual Python guest application (e.g. FastAPI) explicitly includes a target-compatible interpreter, pinned dependencies installed at build time, and a supervised service; no package installation at boot.
- Keep Python runtime management bindings separate and deferred until the runtime control protocol is stable.

### Full manifest, caching and state
- Replace the restricted manifest parser with a validated, versioned full TOML schema, including tables, arrays and structured errors.
- Define desired vs actual state for runtime configuration, service dependencies, users, network, storage and updates. Give a clear preview of changes; reconcile only authorized resources.
- Secure per-project state directory, consistent checksums, lock semantics, offline workflows and compatibility rules. Avoid touching resources belonging to other appliances.

### Updates and recovery

#### Independent product publishers and distribution
- Every appliance has its own stable product identifier, version, architecture/compatibility policy and optional update channel. The developer chooses a repository or HTTPS update-feed URL and trusted public signing key during image creation or secure provisioning. Appliance RS does not require the platform maintainers to host third-party product updates.
- Provide build/release tooling that emits a signed update artifact and a signed manifest with product ID, channel, OS/application version, target architecture, required compatibility, payload URL, digest, size, migration requirements and release notes. Do not equate an update artifact to an installer ISO; define a dedicated guest update format.
- Publishers keep private signing keys off guest images. Verify signed metadata against the configured product identity and trust root; reject cross-product, unauthorized, stale/replayed or incompatible updates. Design safe key rotation and rollback/downgrade policy.
- Support checking for updates, notifying, manual installation, configurable automatic installation and separate stable/testing channels. Offer check/download/stage/apply/status actions through the CLI/SDK, with progress and actionable errors. No update is installed just because it comes from Appliance RS itself.
- Authors provide versioned, ordered migration steps and compatibility information for their application's persistent data. SDK coordinates preflight validation, backups, idempotency, success markers and recovery. Explicitly require consent/recovery planning for irreversible migrations; health-gated rollback of the OS is not equivalent to restoring data.

#### Boot slots and recovery
- Trusted backend publishers and version compatibility. Artifact signing with separate trust roots, verified staged updates and release metadata.
- Guest A/B system slots, atomic activation, health-gated boot success, automatic fallback and rescue path.
- Data backups, schemas and explicit reversible migrations separate from image rollback. A/B OS rollback does not automatically undo application data migrations.
- Runtime configuration changes should validate first and support confirmation/reversion where mistakes can disconnect access (network changes, admin privilege changes).
- Test interruption and power loss at each stage, invalid signatures, corrupt disk, full disk, failed first boot and failed migrations.

**Exit criteria:** interrupted build never leaves an apparently successful invalid artifact; configuration reapplication is idempotent; failed boot or update recovers to known-good image, and application data rollback limitations are explicit.

## Milestone 0.5+ — optional performance and ecosystem expansion

- Benchmark actual packet processing hardware before adopting AF_XDP/UMEM. Separate management and packet-processing planes; probe driver capabilities, support explicit fallback, bounded queues and backpressure. Measure throughput, latency, CPU, packet loss and native-vs-copy mode honestly.
- Keep Rust the primary SDK. Once the protected versioned control protocol is stable, provide Python bindings/client and later other languages over the same management API. No duplicate init daemon or separate privilege model. Python runtime and its packages are opt-in image components; publish Python SDK separately if mature. Runtime Python bindings are explicitly deferred, not a current release blocker; a separate host-side specification SDK is a 0.4 proposal.
- Consider a declarative project configuration export for future language-independent construction; preserve Rust as the authoritative custom logic path.
- Add a small number of demonstrable application examples, quality tutorials, an SDK API reference and an optional showcase terminal GIF. Avoid scope creep into general-purpose infrastructure orchestration or a desktop distribution.

### 0.6 — optional boot and console themes

- Offer an opt-in lightweight graphical boot and console theme module, without requiring a desktop environment. Keep the minimal image and headless serial console unchanged when disabled or no display is available.
- Support theme manifests and image assets, custom layouts, typography, colors, animated logos and progress indicators driven by actual init and service readiness events. Provide built-in themes and a preview tool without rebuilding the image.
- Provide consistent themes for startup, update, error, shutdown and local sign-in; preserve the existing authentication and recovery mechanisms and expose useful diagnostics on failure.
- Test supported virtual displays, fallback to the text console and reliable handoff to authentication. Theme failures must never block boot or hide recovery access.

## Milestone 1.0 — stable platform for independent developers

A 1.0 release should be a stability and production-readiness milestone, not an arbitrary number of functions. Freeze and document a versioned Rust SDK and control protocol, maintain compatibility/migration policy, support secure account enrollment, a dependency-aware init, verified build/export, persistent storage, observability APIs and independently published signed updates with A/B recovery.

**Acceptance:** an unrelated developer can create, install, administer, monitor, safely update and recover their own appliance without modifying the Appliance RS repository. Minimal images remain minimal; integrations and language bindings are optional. Demonstrate reproducible builds and real virtual-machine tests, documented security boundaries, failure/recovery cases, and backward compatibility. Publish compatibility matrix, CLI and SDK references, and a migration guide. Python bindings are not a blocker for 1.0.

## Beyond 1.0 — optional Studio (future concept)

Consider an independent web interface after the CLI, SDK and runtime APIs mature. It could show build progress and history, VM boot/test demonstrations, version comparisons, releases, notifications, download statistics and documentation. Keep all functionality available through the CLI; the guest must not depend on Studio. This is a future concept, not a 0.3 or 1.0 release commitment.

## Release quality gates (all milestones)

- Public APIs have explicit versions, error types, examples and migration guidance.
- CI tests formatting/lint, unit/integration, CLI installation from published package, clean and cached builds, image checksums, real QEMU and VirtualBox boot where available.
- Security regression tests: non-root access, authorization, sanitized logs, safe secret provisioning, malicious/invalid configuration, dependency cycles and interrupted lifecycle steps.
- Reproducible and useful failure reports; no claim of a platform or VM provider not tested. Maintain actual compatibility matrix.
- Publish English CLI and SDK Markdown docs, release notes, artifact digests and evidence of acceptance criteria. No release without passing checks and explicit readiness.
