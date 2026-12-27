# appliance-rs 0.1.1 candidate validation

27 December 2026. This report covers local preparation before confirmation
of publication or the updated GitHub workflow.

- CLI, SDK, init, lockfiles and runtime-check platform matched v0.1.1.
  All 22 Rust and 16 Python tests, formatting, Clippy and syntax checks passed.
  The static x86_64 musl CLI had no ELF PT_INTERP.
- The local backend included kernel profiles and BusyBox. Its test SHA-256 was
  `545e32317adb0fee88e588a4553297664c0c058cfd8c88748e4f6e3c0aeffbb8`.
  Use the public release digest for actual downloads.
- A curl stand-in served this package at the expected GitHub URL pattern.
  The test used an empty cache without registry or backend overrides. The CLI
  fetched the checksum and archive, pinned the project, linked the cached SDK
  and built a 14,129,152-byte ISO without Linux or BusyBox source trees.
- After moving the project and removing its SDK link, prepare restored the
  link and an offline build refreshed the builder for its new path. This test
  also runs against the packaged backend in release CI.
- Artifact selection tests covered commit identity, CI origin, waiting,
  expiry and refusal to bypass failed runs. Publication checks the commit
  and version in release.json.

Remaining checks at the time were fresh CI downloads, four kernel builds,
QEMU and `./scripts/dev/check-standalone.sh 0.1.1` against the public release.
See the [previous VirtualBox acceptance report](validation-0.1.0.md).
