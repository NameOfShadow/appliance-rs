# AGENTS.md

Project guidance in the [AGENTS.md format](https://agents.md/).

## Project files

- Keep platform, backend, kernel and VM settings in `appliance.toml`. Guest
  Rust binaries target `x86_64-unknown-linux-musl`.
{{layout}}
- Keep the platform and any generated `backend = "cache:<version>"` and
  `backend-sha256` pins in version control. Preserve the pinned snapshot unless
  intentionally upgrading. A local backend path refers to a checkout or bundle
  on this host. Build only with a trusted backend because it runs build code.
- Keep `target/` and `.appliance/` out of version control. The latter holds the
  generated SDK link, rootfs, images and VM state, including persistent disks.
  Preserve existing disks. Keep credentials and private keys out of project
  files and image assets.

## Build and test

From the project root on Linux x86_64:

1. Run `appliance doctor --build` for the default ISO build. Use
   `appliance doctor --format iso --provider qemu` to check the build and QEMU,
   or select `virtualbox` for VirtualBox.
2. Run `appliance prepare` after cloning or moving the project to restore
   `.appliance/sdk`. Run `cargo test` for host-side Rust tests.
3. Run `appliance build` to cross-compile guest binaries and create
   `.appliance/image.iso`.
4. Run `appliance run --provider qemu` or
   `appliance run --provider virtualbox` for guest smoke tests. Use an isolated
   test project and disk when testing persistent changes.

## Guest access

- Where supported by the backend, use `appliance run --provider qemu --enroll admin`
  for first-time console enrollment. Enter the password in the trusted guest
  console. Prefer dedicated service accounts with only the permissions they need.
- For short diagnostics on a trusted development VM, opt in with
  `appliance run --provider qemu --dev-exec` (or use `virtualbox`). After boot,
  run `appliance exec -- id` from another terminal in this project. Commands run
  with UID/GID 65532 in `/data/test` under normal guest file permissions. Keep
  dev-exec off for deployed guests.

## Documentation

[CLI workflow](https://github.com/NameOfShadow/appliance-rs/blob/main/docs/cli.md) ·
[Runtime SDK](https://github.com/NameOfShadow/appliance-rs/blob/main/docs/runtime-sdk.md) ·
[Backend cache](https://github.com/NameOfShadow/appliance-rs/blob/main/docs/backend-cache.md) ·
[Development exec](https://github.com/NameOfShadow/appliance-rs/blob/main/docs/development-exec.md) ·
[Guest access](https://github.com/NameOfShadow/appliance-rs/blob/main/docs/guest-access.md)
