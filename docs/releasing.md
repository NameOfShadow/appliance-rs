# Building and releasing Appliance RS

Use a clean committed checkout of NameOfShadow/appliance-rs. Match CLI, SDK,
init, workspace lockfile, example SDK locks and the runtime-check platform.
Write `docs/release-<version>.md` before tagging. For 0.3.0, complete the
version bump across the workspace, lockfiles and examples first. Preserve
historical tags and published assets. Use a new version for changes to any
published package.

## Local checks and full Linux build

```sh
version=$(python3 tools/check-version.py)
python3 tools/check-version.py --tag "v$version"
./scripts/dev/check.sh
./scripts/dev/check-cargo-install.sh
```

On Ubuntu 24.04 use the pinned Rust toolchain and the following prerequisites.

```sh
sudo apt-get update
sudo apt-get install -y build-essential musl-tools flex bison bc libelf-dev \
  libssl-dev python3 curl xz-utils bzip2 rsync grub-pc-bin grub-common xorriso \
  mtools cpio qemu-system-x86 e2fsprogs
rustup show active-toolchain
rustup component add rust-docs
APPLIANCE_KERNEL_LLVM=0 BUSYBOX_CROSS_COMPILE='' BUSYBOX_CC=musl-gcc \
  ./scripts/build/release.sh --tag "v$version"
```

The script refuses to overwrite `dist/releases/<version>`. Move a previous build
aside first. It rejects changed upstream inputs. Record kernel modifications
in source recipes. BusyBox uses `make headers_install` and rsync to export
pinned Linux UAPI headers to `build/linux-uapi/`. The compiler uses
`-idirafter` to avoid mixing host glibc headers with musl. CI uses GCC while
local development can use Nix and LLVM.

To rebuild from the distributed sources outside Git, use the same host tools.

```sh
tar -xzf appliance-rs-sources.tar.gz
cd appliance-rs-sources/appliance-rs
mkdir -p build
cp ../upstream/* build/
version=$(python3 tools/check-version.py)
APPLIANCE_KERNEL_LLVM=0 BUSYBOX_CROSS_COMPILE='' BUSYBOX_CC=musl-gcc \
  ./scripts/build/release.sh --tag "v$version"
```

## CI and acceptance

`CI` runs on pushes to `main` and pull requests. It checks versions, formatting,
Rust and Python tests, strict Clippy, Ruff, ShellCheck, workflow syntax and
Cargo dependency sources. It runs without building kernels or images.

For a release candidate, run `Release Build` manually on `main`. It runs the
same quality checks and builds the four release kernels on separate runners.
Before staging them, it verifies the commit, workflow origin, platform
version, build epoch, tool versions, source pin, profile fragments, resolved
configs and file hashes. Kernel jobs use independent build directories. The
installed-boot overlay follows the dedicated workflow in [signed updates](signed-updates.md).

The full build verifies isolated CLI installation, builds BusyBox, packages
the CLI, backend, sources and notices, installs the packaged backend, and
builds and relocates a fresh project. QEMU must pass the runtime workload on
all four profiles before the release asset artifact is uploaded.

A native Debian host build and workload remain part of acceptance. Debian
userspace compilation and NixOS-built images booted in a VM provide separate
evidence.

### Private diagnostics

GitHub Actions artifacts are downloadable by signed-in readers of a repository.
The build encrypts QEMU diagnostics before uploading the separate
`appliance-rs-qemu-diagnostics` artifact, including when QEMU fails and
diagnostics are available. Keep the private key off GitHub and out of the
checkout. Set the `RELEASE_DIAGNOSTICS_CERT` repository variable to its public
PEM certificate before the manual build.

To create a local key and configure the variable:

```sh
umask 077
cert_dir="$HOME/.config/appliance-rs/release-diagnostics"
mkdir -p "$cert_dir"
openssl req -x509 -newkey rsa:3072 -days 365 -subj '/CN=Appliance RS CI diagnostics' \
  -keyout "$cert_dir/key.pem" -out "$cert_dir/cert.pem"
gh variable set RELEASE_DIAGNOSTICS_CERT --body "$(cat "$cert_dir/cert.pem")"
```

Use the matching certificate and private key for the downloaded diagnostic:

```sh
openssl cms -decrypt -binary -inform DER -in qemu-diagnostics.tar.gz.cms \
  -recip "$cert_dir/cert.pem" -inkey "$cert_dir/key.pem" -out qemu-diagnostics.tar.gz
```

Local builds write plaintext diagnostics under `dist/release-diagnostics/<version>/`.
The public artifact, manifest and checksums contain release assets only.

For VM changes, test a fresh project with an isolated cache and VM. Boot the
ISO in VirtualBox, write a marker to `/data`, run `appliance stop --timeout 20`
and verify ACPI shutdown without forced power-off. Restart, recreate with
`appliance run --recreate` and confirm the marker survives. Export ISO and
OVA, verify the embedded ISO, import under a unique name and boot the result.
A clean OVA must exclude the developer's persistent data. Check licenses,
source coverage and the absence of credentials, VM disks and local files.

## Publication

After pushing the reviewed candidate to `main`, dispatch its full build and
verify the successful run is for the intended full commit SHA:

```sh
sha=$(git rev-parse HEAD)
gh workflow run build.yml --ref main
gh run list --workflow build.yml --branch main --event workflow_dispatch --commit "$sha"
```

Review the successful run and its retained `appliance-rs-linux-x86_64` artifact.
Run `sha256sum --check SHA256SUMS` in the asset directory and confirm that
`release.json` records the expected commit. A CI Monitor rule for the full
release build should watch `build.yml` (`Release Build`); keep `ci.yml` for
routine quality results.

After confirming acceptance, release notes and explicit publication approval,
tag the verified SHA:

```sh
version=$(python3 tools/check-version.py)
git tag -a "v$version" "$sha" -m "appliance-rs $version"
git push origin "v$version"
```

The tag starts the `Release` workflow. It selects a retained artifact from a
successful manual main-branch release build for the exact tagged commit.
A missing, expired or failed full build blocks publication. An active build
for that commit can finish while selection waits within its timeout. The
publication job verifies the tag, commit, exact public asset set, checksums
and manifest before publishing. Unexpected attachments on an existing draft
must be removed before retrying that draft.

The crate job verifies anonymous backend downloads and publishes through the
existing crates.io Trusted Publisher. Retry an interrupted crate job on the
original tag run after checking its publication state. Use a separate project,
cache and VM for a changed candidate. After publication run
`./scripts/dev/check-standalone.sh "$version"` and follow the [crate guide](crates-io.md).

## Assets

| File | Contents |
| --- | --- |
| appliance-x86_64-linux-musl.tar.gz | CLI, licenses and notices |
| backend.tar.gz and backend.sha256 | SDK, runtime recipes, kernels, BusyBox and checksum |
| appliance-rs-sources.tar.gz | Platform and upstream sources and configurations |
| release.json | Commit, toolchain, inputs, hashes and asset sizes |
| SHA256SUMS | Checksums for the other files |
| LICENSE and THIRD_PARTY.md | Redistribution terms and component inventory |

GitHub's automatic source archives omit upstream Linux and BusyBox sources.
Use the dedicated source bundle. Application authors build their own ISO.
See [validation and release gates](validation.md) and [CHANGELOG](../CHANGELOG.md). Historical candidate reports remain in Git history.
