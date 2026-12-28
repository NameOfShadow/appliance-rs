# Appliance RS 0.3 candidate validation

This document records confirmed local acceptance and outstanding publication gates.
It does not claim release publication.

| Area | Confirmed local result |
| --- | --- |
| Development exec (QEMU) | Unprivileged exact arguments, distinct streams/exit status, deadlines, cancellation, guest selection and persistence |
| Modular scaffold and build SDK | Generated and legacy projects build; Rust and compatible prebuilt commands boot in QEMU |
| Guest identity | Enrollment and login, unauthorized operation rejection, persistent account locks, non-root service identities |
| Services and observability | Dependency-cycle rejection, parallel startup, readiness, bounded failures/restarts, journal filters and persistence, authorized metrics and reverse shutdown |
| Targeted VirtualBox candidate workload | Enrollment, exec, wrong-current-password rejection, successful rotation, ordinary boot with serial access disabled, old/new password and data persistence after reboot |
| Clean Debian 13 VM | Native GCC and musl builds of the firewall kernel and BusyBox, isolated Cargo installation, cached backend, fresh Rust project, doctor, ISO build and export, followed by QEMU authentication, rotation, exec, service, journal, metrics and persistence checks |
| OVA interoperability | The Debian-built ISO was exported with the CLI on the VirtualBox host. The imported appliance reached its VGA login prompt, shut down via ACPI and left a clean ext4 disk with its startup migration recorded. |
| Candidate workspace | Format, tests, Clippy, Cargo packaging and isolated CLI installation |
| Release gates | Local successful-CI selection and retained-artifact checks, exact version and commit checks, and packaged CLI README and tag-pinned link verification |

The earlier QEMU workload used a Debian container and a locally built ISO.
The VirtualBox candidate workload completed in the local working tree.

## Remaining publication

- [ ] Owner review, successful exact-commit CI, GitHub release and automatic crate publication.

See [release procedure](releasing.md) for reproducible checks and
[roadmap](roadmap.md) for scope. Historical validation snapshots are retained
in Git history.
