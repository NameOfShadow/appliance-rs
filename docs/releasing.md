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

Push the reviewed commit to `main`. The CI workflow validates versions,
formatting, Rust and Python tests, strict Clippy, Ruff, ShellCheck, actionlint,
Cargo dependency sources and isolated crate installation. The four release
kernels build on separate runners in parallel with these checks. The hosted
build uses checksum-pinned upstream archives and downloads the four kernel
artifacts from its own run. Before staging them it verifies the commit,
workflow origin, platform version, build epoch, tool versions, source pin,
profile fragments, resolved configs and file hashes. Kernel jobs have no shared
build or dependency cache. The installed-boot overlay follows the dedicated
workflow in [signed updates](signed-updates.md).

After those jobs pass, CI builds BusyBox, packages the CLI, backend, sources
and notices, installs the packaged backend,
builds a fresh project, moves it and rebuilds offline. QEMU boots the runtime
workload across the profiles to check networking, service behavior, storage,
migrations and shutdown. Download the exact commit's validated artifacts and
run `sha256sum --check SHA256SUMS` in the asset directory.

Before approving 0.3, run a native build and fresh workload on ordinary Debian.
A Debian container running a NixOS-built ISO is not a clean Debian host build.

For VM changes, test a fresh project with an isolated cache and VM. Boot the
ISO in VirtualBox, write a marker to `/data`, run `appliance stop --timeout 20`
and verify ACPI shutdown without forced power-off. Restart, recreate with
`appliance run --recreate` and confirm the marker survives. Export ISO and
OVA, verify the embedded ISO, import under a unique name and boot the result.
A clean OVA must exclude the developer's persistent data. Check licenses,
source coverage and the absence of credentials, VM disks and local files.

## Publication

After confirming the intended version, acceptance and explicit release approval, run:

```sh
version=$(python3 tools/check-version.py)
git tag -a "v$version" -m "appliance-rs $version"
git push origin "v$version"
```

A version-tag push starts the release workflow. It waits for active main CI
and requires a retained successful artifact for the exact tagged commit.
Missing, expired or failed CI blocks publication. Run main CI before tagging
and keep its artifact available. The job verifies the event commit, tag
version, asset checksums and manifest before publishing to GitHub. Afterward
the crate job verifies the anonymous backend download and publishes through
the existing crates.io Trusted Publisher. Retry a failed crate job on the
original tag run. Leave unpublished drafts under workflow control. For a changed candidate use a separate project,
cache and VM to avoid stale pins. After publication run
`./scripts/dev/check-standalone.sh "$version"` and follow the [crate guide](crates-io.md).

## Assets

| File | Contents |
| --- | --- |
| appliance-x86_64-linux-musl.tar.gz | CLI, licenses and notices |
| appliance-x86_64-linux-musl | Static CLI |
| backend.tar.gz and backend.sha256 | SDK, runtime recipes, kernels, BusyBox and checksum |
| appliance-rs-sources.tar.gz | Platform and upstream sources and configurations |
| release.json | Commit, toolchain, inputs, hashes and asset sizes |
| SHA256SUMS | Checksums for the other files |
| qemu-check.log | Packaged backend runtime validation |
| LICENSE and THIRD_PARTY.md | Redistribution terms and component inventory |

GitHub's automatic source archives omit upstream Linux and BusyBox sources.
Use the dedicated source bundle. Application authors build their own ISO.
See [validation and release gates](validation.md) and [CHANGELOG](../CHANGELOG.md). Historical candidate reports remain in Git history.
