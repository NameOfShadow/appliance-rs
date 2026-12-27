# Changelog

## 0.1.0

First public release candidate of the Linux x86_64 virtual appliance platform.

- Standalone Rust CLI, project templates and checksum-pinned backend cache.
- Separate CLI/backend archives and automatic GitHub Releases downloads.
- Kernel capability profiles, initramfs/GRUB ISO builds and VirtualBox/QEMU launch.
- Rust SDK for network, services, commands, assets and persistent directories.
- Service dependencies, readiness checks, restart policies, logs and local control.
- Persistent ext4 data disks and explicit idempotent application migrations.
- Graceful guest shutdown through the ACPI power button or in-guest poweroff.
- VirtualBox recreation waits for a frontend lock to clear after shutdown,
  preserving VM files on failure and keeping the persistent data disk.
- Local ISO release/activation and optional OpenSSL signatures.
- CI checks, source builds, packaged-backend smoke tests and QEMU integration.
- Automatic GitHub Release publication after a successful version-tag build.

Limits: Linux x86_64 hosts/guests only; subset TOML project parser; no guest
A/B updates, automatic data rollback, AF_XDP engine or production NGFW product.
VirtualBox shutdown must also be checked on the target host before publishing.
