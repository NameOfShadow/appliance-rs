# appliance-rs 0.1.1

Standalone CLI improvements and a faster release pipeline for Linux x86_64.

- The installed CLI obtains its matching backend from GitHub Releases and
  pins the package checksum in each project. No platform checkout is required.
- Moving a built project refreshes Cargo outputs so image builders use the
  current project path. ISO images and persistent VM data are preserved.
- Release publication reuses validated main-branch CI packages for the exact
  tag commit, waiting for CI when necessary instead of building twice.
- Standalone validation covers automatic backend acquisition, image builds,
  SDK restoration and rebuilding a moved project without registry access.

Download `appliance-x86_64-linux-musl.tar.gz` and `SHA256SUMS`, verify the archive,
then install the binary as `appliance` in your PATH. Rust with the musl target
and host image tools are required; see the README for installation details.

```sh
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run --provider virtualbox
```

The first project downloads the 0.1.1 backend automatically. For offline use,
install `backend.tar.gz` with `appliance backend install FILE --sha256 HASH`.
Keep the matching CLI for existing projects: a project pins its platform version
and backend checksum; replacing the CLI does not migrate that pin.

Assets include CLI binaries, the backend, corresponding source archives,
licenses, `release.json`, `SHA256SUMS` and QEMU validation logs.
See docs/validation-0.1.1.md for local validation and docs/releasing.md for the
release procedure.
