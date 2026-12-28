# Backend cache and offline builds

The installed CLI downloads a matching backend on the first `appliance new`.
It contains SDK and runtime sources, templates, executable build scripts,
configuration, kernel images and BusyBox. Cargo outputs and upstream Linux
and BusyBox source trees are separate. A custom kernel with capabilities
outside the supplied profiles needs a source checkout.

## Portable projects

`APPLIANCE_CACHE_DIR` overrides `$XDG_CACHE_HOME/appliance` or
`$HOME/.cache/appliance`. Snapshots coexist in `backends/<version>/<sha256>/`.
The project uses `appliance-sdk = { path = ".appliance/sdk" }` and pins
`backend = "cache:<version>"` plus a 64-digit hexadecimal `backend-sha256`.
Keep the generated manifest and Cargo files under version control. Run
`appliance prepare` or `appliance build` to restore the SDK link after moving
or cloning. The CLI refreshes stale Cargo outputs after relocation. A
different checksum for the same version fails rather than changing the pin.

## Local installation

```sh
# Run the first command in a prepared source checkout.
./appliance backend pack /absolute/path/backend.tar.gz
appliance backend install /absolute/path/backend.tar.gz
appliance backend list
```

The archive has a companion `backend.sha256`. Use `--sha256 HASH` with
`backend install` to require a separately trusted digest. Selection affects
new projects. Existing projects keep their pins. Archive paths, permissions
and timestamps are normalized. Installation limits count and size and rejects
traversal, links, devices, sparse files and duplicates before moving the
verified staging directory into the cache.

For development use `APPLIANCE_BACKEND=/path/to/checkout appliance new demo`.
The root launcher selects this mode. `appliance backend export /path/to/bundle`
copies a backend outside its source tree. Treat explicit paths as local
configuration. Prefer the archive and managed cache for portability.

## Registry layout

The default is `https://github.com/NameOfShadow/appliance-rs/releases/download/v{version}`.
Each published release supplies `backend.tar.gz` and `backend.sha256`.
Drafts cannot serve anonymous downloads. Set `APPLIANCE_DEFAULT_REGISTRY`
at compile time or `APPLIANCE_REGISTRY` at runtime. An HTTPS template expands
`{version}` in place. Plain HTTPS roots and local directories use
`<base>/<version>/<file>`. An installed, matching snapshot permits offline use
once the host dependencies are available.

Trust the registry operator. The installer checks integrity, but the package
and checksum come from the same publisher. Backend signatures and a trusted
key registry remain future work. Local ISO signatures are separate.

## Validate a published release

Set the version to the published release being verified.

```sh
version=$(python3 tools/check-version.py)
./scripts/dev/check-standalone.sh "$version"
cargo build --locked --release -p appliance-cli --target x86_64-unknown-linux-musl
./scripts/dev/check-standalone.sh "$version" build/cargo/x86_64-unknown-linux-musl/release/appliance
```

These checks use an isolated cache, move a built project, restore its SDK
link and rebuild with the registry disabled. See `release.json` for actual
asset sizes. Budget additional space for
unpacked files, the toolchain, build caches, ISO images and data disks.
