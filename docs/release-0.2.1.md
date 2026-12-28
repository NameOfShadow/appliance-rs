# appliance-rs 0.2.1

Build Linux x86_64 appliances with the host tools on your PATH. Use
`appliance doctor` to check dependencies for a format and VM provider.
The CLI reports download progress, verifies the backend checksum, unpacks
the archive and reuses the cached SDK and runtime on later builds.

```sh
cargo install appliance-cli --version 0.2.1
appliance new my-app
cd my-app
appliance doctor --format iso
appliance build
```

For an ISO and a VirtualBox OVA from the same build, run
`appliance doctor --format both --provider virtualbox` and
`appliance build --format both`. The OVA needs VBoxManage and mke2fs.
It contains a fresh data disk. The CLI preserves existing OVA files.
Use `appliance export candidate.ova` for a separate copy of the last build.

Ubuntu 24.04 and Debian 13 were tested with native image tools and QEMU.
On NixOS the CLI can use a Nix shell for missing image tools. Existing
projects pin their platform version. Use the corresponding CLI or move
your application into a new 0.2.1 project.

See the [CLI guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.2.1/docs/cli.md)
for host setup, project configuration, VM commands and offline builds.
