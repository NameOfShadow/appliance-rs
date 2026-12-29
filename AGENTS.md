# Repository guidance

## Project

appliance-rs is a Linux x86_64 platform for building virtual appliances.
It contains a host CLI, a Rust SDK, a userspace Rust PID 1, and the recipes
that build Linux, BusyBox, initramfs and bootable ISO images.

Read `README.md` and `CONTRIBUTING.md` first. Consult `docs/cli.md` for project
manifests, `docs/runtime-sdk.md` for guest behavior, `docs/backend-cache.md`
for packages, and `docs/releasing.md` for builds and release validation.

## Code map

- `src/main.rs`: PID 1, storage mounting, migrations and service supervision.
- `src/network.rs`: guest network configuration.
- `src/power.rs`: power-button events and shutdown support.
- `crates/appliance-cli/src/main.rs`: project generation, builds, VM commands,
  backend export and local image releases.
- `crates/appliance-cli/src/cache.rs` and `backend_archive.py`: backend
  acquisition, integrity checks, cache and archive handling.
- `crates/appliance-sdk/src/`: specifications, validation, serialization,
  executable checks, runtime control and sendfile support.
- `config/`: kernel fragments, BusyBox configuration and guest defaults.
- `scripts/build/`, `scripts/vm/`, `scripts/dev/`: build and VM workflows.
- `tools/`: source fetching, packaging, version checks and QEMU validation.
- `.github/workflows/`: shared build, CI and release publication workflows.
- `examples/user-appliance/`: application example.
- `examples/runtime-check/`: runtime acceptance workload.

## Working conventions

- Make focused changes that follow the surrounding code. Avoid unrelated
  refactors and new dependencies unless the task needs them.
- Use the Rust toolchain pinned in `rust-toolchain.toml`; respect the declared
  Rust minimum version when changing public crates.
- Keep host builders separate from guest executables. Guest Rust programs
  target `x86_64-unknown-linux-musl`; PID 1 is userspace code, not kernel Rust.
- Treat SDK serialization, runtime configuration, CLI templates and backend
  manifests as shared interfaces. Update producers, consumers, examples and
  documentation together when a format changes. State compatibility impacts.
- Preserve SHA-256 checks, project pins, archive validation and atomic cache
  installation. Backend packages contain executable build scripts.
- Keep changes to kernel configuration in `config/kernel/` and build recipes.
  Release builds reject modified upstream source trees. Source archives and
  checksums are declared in `config/sources.json`.
- Keep release versions consistent across workspace crates and `Cargo.lock`.
  Use `tools/check-version.py` to check them.
- Update public documentation when commands or behavior change. Keep session
  notes and assistant handoffs in ignored `.local/`, outside published docs.
- Report what changed, which checks ran, and any checks that could not run.
  Distinguish mocked VM tests from actual guest boots.

## Validation

Run the standard checks from the repository root:

```sh
./scripts/dev/check.sh
```

This runs version validation, `cargo fmt --all -- --check`,
`cargo test --locked --workspace`,
strict Clippy with all workspace features and for the musl guest binaries,
Python release and runtime SDK tests, and shell/Python syntax checks.
Cargo outputs go to `build/cargo/` through `.cargo/config.toml`.

For focused checks:

```sh
cargo test --locked -p appliance-sdk
cargo test --locked -p appliance-cli
python3 -m unittest discover -s tools/tests -v
```

For PID 1, shutdown, storage, network, kernel or image changes, also run the
relevant runtime workload using `tools/check-qemu.py`; see `--help` and
`docs/releasing.md`. Packaging changes should be checked by installing the
resulting backend into a temporary cache and building a fresh project.
Tests must not depend on a personal home directory, installed backend cache
or existing VM. Use temporary paths and isolated data disks.
Documentation-only edits need link and command review, not a full kernel build.

## Local data and release boundaries

- `build/`, `dist/`, `target/`, `.appliance/`, `demo/` and `.local/` are local
  generated or private content. Do not commit them, credentials or VM disks.
- Preserve existing data disks. Do not delete, format, resize or overwrite a
  user's VM or disk as part of testing. Create separate test VMs and disks.
- Do not run `appliance-init` directly on the host as a runtime test. It is
  intended to run as guest PID 1.
- Keep private keys out of fixtures and artifacts. Local ISO signatures do
  not imply secure boot or a trusted publisher registry.
- Preserve third-party license notices and source archive requirements;
  original project code is MIT, while Linux and BusyBox retain their licenses.
- GitHub CI builds and tests packages. A version tag reuses a successful
  main-branch CI artifact for the exact commit, waiting for a running CI job.
  Missing, expired or failed CI artifacts block publication. Publication checks
  the manifest version/commit and automatically uploads to Releases.
  Complete the acceptance checks in `docs/releasing.md` before pushing the
  tag, including real VirtualBox shutdown and persistence for VM changes.
- Do not publish, push tags or overwrite release assets unless requested.
