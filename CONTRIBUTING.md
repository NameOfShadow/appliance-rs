# Contributing

Open issues and pull requests at https://github.com/NameOfShadow/appliance-rs.
Use the pinned Rust toolchain from rust-toolchain.toml. Before a pull request:

```sh
./scripts/dev/check.sh
```

The check includes Python runtime SDK tests, workspace Clippy with every feature
and guest binary Clippy for the musl target. From a Git checkout, run the static
checks and locked dependency source policy as well.

```sh
./scripts/dev/lint.sh
cargo deny --workspace --all-features --locked --offline check sources
```

Put Ruff 0.11.13, ShellCheck 0.10.0, actionlint 1.7.7 and cargo-deny 0.18.9 on
your PATH. CI uses checksum-pinned Linux x86_64 downloads specified in
`.github/workflows/build.yml` and `scripts/dev/lint-requirements.txt`.
The Cargo source check uses the local dependency metadata populated by
`check.sh`.

For image/runtime changes, run the full build described in docs/releasing.md.
CI builds Linux and BusyBox from checksum-pinned upstream archives, packages
the backend, builds a fresh appliance from that archive and boots the runtime
workload in QEMU TCG. Keep tests independent of your home directory, installed
backend cache and personal VM. Use temporary data disks and unique VM names.

Describe user-visible behavior and validation in pull requests. Add relevant
tests for parsing, cache integrity, process lifecycle and persistence changes.
Keep SDK/backend/CLI compatibility explicit when changing serialized formats.
Contributions to original appliance-rs code are submitted under the MIT license.
