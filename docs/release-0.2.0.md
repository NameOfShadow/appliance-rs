# appliance-rs 0.2.0

Export a bootable ISO or a VirtualBox appliance from your Rust project.
The CLI, SDK, guest init and downloadable backend are versioned together.
Install on Linux x86_64 with Rust 1.88+ and the musl target.

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.0 --locked appliance-cli
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance export my-app.iso
appliance export my-app.ova
```

Alternatively, verify the prebuilt CLI archive against SHA256SUMS and
install its executable as `appliance`. The first project downloads and pins
the matching backend. Later projects reuse the cache.

OVA export uses VBoxManage and mke2fs (or Nix) to package the ISO with a
fresh 1 GiB ext4 disk. The temporary VM inherits the project CPU, memory and
adapter settings. Existing VM disks are excluded. Export refuses to overwrite
files. Rebuild after changing project sources.

Keep 0.1.x projects on their matching CLI until migrated. To migrate, create a
fresh 0.2.0 project, port your Rust sources, assets and settings, and test with
a separate data disk. Keep the new manifest's platform and checksum pins.
See the [host requirements](https://github.com/NameOfShadow/appliance-rs/blob/v0.2.0/README.md#requirements).
