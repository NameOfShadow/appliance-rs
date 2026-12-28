# Appliance RS 0.3 candidate validation

This document records confirmed local evidence and outstanding acceptance.
It does not claim release publication.

| Area | Confirmed local result |
| --- | --- |
| Development exec (QEMU) | Unprivileged exact arguments, distinct streams/exit status, deadlines, cancellation, guest selection and persistence |
| Modular scaffold and build SDK | Generated and legacy projects build; Rust and compatible prebuilt commands boot in QEMU |
| Guest identity | Enrollment and login, unauthorized operation rejection, persistent account locks, non-root service identities |
| Services and observability | Dependency-cycle rejection, parallel startup, readiness, bounded failures/restarts, journal filters and persistence, authorized metrics and reverse shutdown |
| Targeted VirtualBox candidate workload | Enrollment, exec, wrong-current-password rejection, successful rotation, ordinary boot with serial access disabled, old/new password and data persistence after reboot |

The earlier QEMU workload used a Debian container and a locally built ISO;
it does not establish a native clean Debian host build. The VirtualBox
candidate workload completed in the local working tree. Complete final
workspace and packaging checks before release.

## Remaining acceptance

- [ ] Clean Debian VM with native host tools: install the matching CLI,
  build a fresh project, boot it and validate guest features.
- [ ] Workspace format, tests, Clippy, packaging and release-version checks.
- [ ] ISO/OVA import/export, persistence and guest access regression as
  applicable to the final candidate.
- [ ] Validate release workflow gates and crate README links; no unapproved publication.

See [release procedure](releasing.md) for reproducible checks and
[roadmap](roadmap.md) for scope. Historical validation snapshots are retained
in Git history.
