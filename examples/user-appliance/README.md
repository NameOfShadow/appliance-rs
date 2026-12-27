# User appliance starter

This is a small, separate Cargo project showing how an appliance author adds
their own files and programs to an Appliance OS image. The OS does not scan this
folder: `src/bin/build-spec.rs` declares what goes into the guest rootfs.

## Build the example

From the appliance-rs repository root:

```sh
cargo build --manifest-path examples/user-appliance/Cargo.toml \
  --release --bin build-spec
cargo build --manifest-path examples/user-appliance/Cargo.toml \
  --release --target x86_64-unknown-linux-musl --bin appliance-hello
APPLIANCE_ROOTFS_HOOK="$PWD/build/cargo/release/build-spec" \
  ./appliance build iso "$PWD/dist/appliance-linux-7.3.11-bzImage"
```

The host `build-spec` program receives the rootfs path from
`scripts/build/build-initramfs.sh`. It reads relative assets from this project directory and
copies the declared files and commands into rootfs before the initramfs and ISO
are packed. After boot, run `appliance-hello` from the shell.

## Add your own files and commands

- Put assets under `assets/` and add a `RootfsFile` entry in `build-spec.rs`.
- Put Rust binaries under `src/bin/` and list them in this `Cargo.toml`.
- Build guest programs for `x86_64-unknown-linux-musl`.
- Add `CommandSpec::cargo_release("name", "binary")` to install a command in
  `/usr/bin/name`.
- Add a `ServiceSpec` and install its executable if it should start as a
  background service.

`source_root(env!("CARGO_MANIFEST_DIR"))` makes asset paths relative to this
project. `cargo_release` finds this Cargo project's `target` directory beside
the running host builder. For a project kept outside the OS repository, update
the `appliance-sdk` path in `Cargo.toml` to point to the SDK crate in your local
appliance-rs checkout.

The same approach works for a Ratatui application: add Ratatui to your app's
Cargo dependencies, build it for the guest target, then install it with
`CommandSpec`. The SDK does not restrict which Rust libraries the application
uses.
