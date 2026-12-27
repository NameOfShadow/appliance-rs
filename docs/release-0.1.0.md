# appliance-rs 0.1.0

Initial Linux x86_64 release for authors of virtual appliances. Includes a
standalone CLI, Rust SDK, kernel profiles, service supervision, network and
persistent storage configuration, and VirtualBox/QEMU workflows.

Download `appliance-x86_64-linux-musl.tar.gz`, verify it against `SHA256SUMS`,
extract it and install `appliance-x86_64-linux-musl` as `appliance` in your PATH.
Keep LICENSE and THIRD_PARTY.md with redistributed copies.

```sh
appliance new my-app
cd my-app
appliance doctor
appliance build
appliance run --provider virtualbox
```

The first project downloads `backend.tar.gz` from this release. Rust with
the musl target and host image tools are still required; see the README.
For offline use download backend.tar.gz/backend.sha256 and install it with
`appliance backend install backend.tar.gz --sha256 HASH`.

Assets include CLI binary/archive, backend/archive checksum, corresponding
Linux/BusyBox and appliance-rs sources, release.json, SHA256SUMS and the QEMU
validation log. No ISO is shipped: authors build their own appliance image.

This is an early release: no automatic guest updates/data rollback, complete
TOML support, AF_XDP packet engine or built-in NGFW application. QEMU TCG checks
cover ACPI shutdown and persistence; also complete the VirtualBox acceptance
check in docs/releasing.md before publishing this draft.
