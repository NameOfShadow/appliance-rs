# Appliance RS 0.3.0

Local acceptance passed in a clean Debian 13 VM using native build tools. Owner review and publication are pending.

- Modular Rust project scaffolding and typed system specifications.
- Authenticated development exec for QEMU and VirtualBox.
- Secure console enrollment, non-root users and service identities, password rotation and local peer authorization.
- Dependency-aware parallel service startup, health and readiness, bounded restarts and reverse-dependency shutdown.
- Structured journal and on-demand system/service metrics.
- Updated project and Cargo documentation, and release-only crates.io Trusted Publishing.

See [validation](validation.md) for confirmed coverage and outstanding release gates. See [CLI guide](cli.md), [guest access](guest-access.md), [runtime SDK](runtime-sdk.md) and [roadmap](roadmap.md).
