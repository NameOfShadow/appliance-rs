# Appliance RS 0.4.0

Appliance RS 0.4.0 adds explicit build phases, guest configuration reconciliation, scoped runtime permissions, and signed updates for installed appliances. The CLI and its verified backend must use the same version.

## Build and run

- Format 2 accepts inline TOML or a host-side Python specification provider. Format-1 Rust projects can keep their existing builder. Explicit build steps can prepare assets before assembly and validate the resulting image afterward.
- Guest lifecycle configuration supports first-boot setup and planned reconciliation. The local runtime APIs expose service state, metrics and journal data to authorized identities.
- Python applications can opt in to a packaged target interpreter and pinned dependencies. The optional Python control client uses the same guest authorization boundary as the Rust SDK. Rust-only images omit Python.

See the [build lifecycle](build-lifecycle.md), [runtime SDK](runtime-sdk.md), and [guest Python example](../examples/guest-python/README.md).

## Permissions, updates and recovery

- Installed images can use read-only, administrator-only, or custom runtime permissions. Grants apply to declared identities and specific operations.
- Signed application releases stage userspace in an inactive A/B slot. A healthy trial can confirm the new slot. The installed boot media keeps the trusted kernel, and a standard ISO boots its bundled system.
- Schema-changing updates use an offline maintenance workflow with backup, explicit authorization and restore. A failed schema-changing trial enters recovery. Restoring application data is a separate step from boot-slot fallback.

See [guest access](guest-access.md) and [signed updates](signed-updates.md).

## Candidate verification

The local 0.4.0 candidate ISO was assembled on NixOS using verified cached kernel and BusyBox assets. It started the runtime workload in QEMU, and the OVA with the same embedded ISO started it in VirtualBox. Both shut down through ACPI. A Debian 13 container compiled the SDK release crate and installed the CLI crate offline.

Earlier integrated 0.4 candidates exercised FastAPI with native musl Python dependencies and checked the three permission modes over real guest sockets. Local installed-guest tests exercised a healthy schema change, interrupted migration and restore, corrupt-backup rejection, and the failed-health watchdog. The watchdog rebooted into recovery, and offline restore recovered the original data bytes while preserving the accepted release sequence.

In a native Debian 13 VM, the installed 0.4.0 CLI verified and installed the cached backend, passed `appliance doctor --build --format iso`, and assembled a firewall-profile ISO using verified cached kernel and BusyBox assets. `appliance export` produced a byte-identical ISO.

The hosted **Release Build** on the final commit is pending. It must verify all four kernel profiles and the QEMU workload before its exact-commit artifacts can be published.

## Release artifacts

The CLI archive contains the executable and notices. Use the matching backend archive and checksum, or the source bundle with pinned upstream sources. Verify the published files against `SHA256SUMS`. The [release guide](releasing.md) covers asset verification and the exact-commit publication gate.

Future SDK organization and virtual machine provider parity are tracked in the [roadmap](roadmap.md).
