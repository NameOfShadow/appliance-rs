# Changelog

## 0.3.0 (unreleased)

- Modular Rust projects, typed build specifications and command/service scaffolding.
- Opt-in guest development exec with authenticated local transport.
- Authenticated console enrollment, non-root identities, account management and password rotation.
- Parallel dependency-aware service supervision and bounded journal with typed metrics.
- Updated documentation and release-only crates.io Trusted Publishing.
- Final clean Debian VM acceptance and release gates remain pending.

## 0.2.2

- Select standard, minimal or custom guest command links with protected boot
  dependencies and an explicit required-command list.
- Validate guest entry points and transitive shared libraries during builds.
- Reuse verified ISO images when boot inputs and tool identities match.
- Validate exported OVA contents and the embedded boot ISO checksum.
- Show the appliance-cli crates.io version and package link in the README.

## 0.2.1

- Build an ISO, a VirtualBox OVA or both from a single compilation.
- Discover Linux image tools on PATH and check the ISO for a BIOS boot entry.
  Limit automatic Nix fallback to NixOS.
- Check format and provider dependencies with `appliance doctor` and show
  host-specific installation hints.
- Show download size, speed, percentage and ETA when available, with clear
  checksum, unpack and cache status. Keep redirected output plain.
- Use the host Rust toolchain for cached backends without requesting the
  checkout's development components.

## 0.2.0

- Export bootable ISO and VirtualBox OVA files from the CLI.
- Prepare the standalone appliance-cli crate for crates.io with a focused
  README, MIT license and explicit package contents.
- Verify cargo package and installation from the unpacked crate in release CI.

## 0.1.1

- Refresh project Cargo outputs after relocation so cached builders use the
  current project path; preserve ISO images and persistent VM data.
- Add a standalone CLI check with automatic registry downloads and an isolated
  cache, plus offline project relocation and rebuild validation.
- Reuse successful main-branch CI packages for the exact release-tag commit;
  wait for an in-progress CI run instead of repeating the full build.
- Check the packaged version and source commit before publishing a release.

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
