# Publishing appliance-cli

The package is `appliance-cli`; Cargo installs the `appliance` executable.
The CLI has no SDK path dependency. Its matching public GitHub release
provides the SDK, guest init, kernels and BusyBox.

## Validate the candidate

~~~sh
./scripts/dev/check.sh
./scripts/dev/check-cargo-install.sh
cargo package --locked --list -p appliance-cli
~~~

Inspect the packaged README, manifest, sources, archive helper, registry
template and license. No credentials, generated files or host-specific
content should ship. Check the README's roadmap and guide URLs against the
candidate release tag. The approved visual assets must be present in the
tagged source before publication. Test the matching CLI and backend together.

## Trusted Publishing

The release workflow runs on a version-tag push. It requires successful
manual main-branch `Release Build` assets for the exact tagged commit, verifies
the version, commit, manifest and checksums, publishes GitHub release assets, then verifies
anonymous backend downloads before publishing the crate. Ordinary branch pushes
do not publish a crate.

Configure the crate's Trusted Publisher once on crates.io:

| Setting | Value |
| --- | --- |
| Repository owner | NameOfShadow |
| Repository | appliance-rs |
| Workflow file | release.yml |
| Environment | Leave empty |

The crate job requests an OIDC-backed temporary credential using the official
crates.io authentication action, only after the backend and dry-run checks.
A permanent Cargo token is not needed for this workflow.

Published crate versions are immutable. Investigate interrupted publication
before retrying the original tag's job. Do not manually publish on top of a
running workflow or overwrite release assets.

## Verify the published package

Only after a release is public, verify a fresh installation with an isolated
root and the matching backend version.

~~~sh
version=$(python3 tools/check-version.py)
root=$(mktemp -d)
cargo install appliance-cli --version "$version" --locked --root "$root"
"$root/bin/appliance" --version
./scripts/dev/check-standalone.sh "$version" "$root/bin/appliance"
~~~

See [release procedure](releasing.md), [CLI guide](cli.md) and the official
[Trusted Publishing guide](https://crates.io/docs/trusted-publishing).
