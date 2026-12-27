# Contributing

Open issues and pull requests at https://github.com/NameOfShadow/appliance-rs.
Use the pinned Rust toolchain from rust-toolchain.toml. Before a pull request:

```sh
./scripts/dev/check.sh
```

For image/runtime changes, run the full build described in docs/releasing.md.
CI builds Linux and BusyBox from checksum-pinned upstream archives, packages
the backend, builds a fresh appliance from that archive and boots the runtime
workload in QEMU TCG. Keep tests independent of your home directory, installed
backend cache and personal VM. Use temporary data disks and unique VM names.

Describe user-visible behavior and validation in pull requests. Add relevant
tests for parsing, cache integrity, process lifecycle and persistence changes.
Keep SDK/backend/CLI compatibility explicit when changing serialized formats.
Contributions to original appliance-rs code are submitted under the MIT license.
