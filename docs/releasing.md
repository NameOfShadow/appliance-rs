# Building and releasing appliance-rs 0.2.0

Use a clean committed checkout of NameOfShadow/appliance-rs. Match CLI, SDK,
init, workspace lockfile, example SDK locks and the runtime-check platform.
Write `docs/release-0.2.0.md` before tagging. Preserve historical tags and
published assets. Use a new version for changes to any published package.

## Local checks and full Linux build

```sh
python3 tools/check-version.py --tag v0.2.0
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
  ./scripts/build/release.sh --tag v0.2.0
```

The script refuses to overwrite `dist/releases/0.2.0`. Move a previous build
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
APPLIANCE_KERNEL_LLVM=0 BUSYBOX_CROSS_COMPILE='' BUSYBOX_CC=musl-gcc \
  ./scripts/build/release.sh --tag v0.2.0
```

## CI and acceptance

Push the reviewed commit to `main`. The CI workflow validates versions,
formatting, Rust and Python tests, Clippy, script syntax and crate installation.
It fetches verified upstream sources, builds BusyBox and four kernels,
packages the CLI, backend, sources and notices, installs the packaged backend,
builds a fresh project, moves it and rebuilds offline. QEMU boots the runtime
workload across the profiles to check networking, service behavior, storage,
migrations and shutdown. Download the exact commit's validated artifacts and
run `sha256sum --check SHA256SUMS` in the asset directory.

For VM changes, test a fresh project with an isolated cache and VM. Boot the
ISO in VirtualBox, write a marker to `/data`, run `appliance stop --timeout 20`
and verify ACPI shutdown without forced power-off. Restart, recreate with
`appliance run --recreate` and confirm the marker survives. Export ISO and
OVA, verify the embedded ISO, import under a unique name and boot the result.
A clean OVA must exclude the developer's persistent data. Check licenses,
source coverage and the absence of credentials, VM disks and local files.

## Publication

After the exact commit passes acceptance and the tag is available, run:

```sh
git tag -a v0.2.0 -m "appliance-rs 0.2.0"
git push origin v0.2.0
```

The release workflow waits for an active CI run and reuses successful
artifacts for the same commit. A missing reusable artifact can trigger a new
build. A failed CI run blocks publication. The job validates checksums,
version and commit before creating the release or updating an unpublished
draft. It refuses to replace public assets. Do not publish a draft manually
while the workflow runs. For a changed candidate use a separate project,
cache and VM to avoid stale pins. After publication run
`./scripts/dev/check-standalone.sh 0.2.0` and follow the [crate guide](crates-io.md).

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
See [historical checks](validation-2026-12-27.md), [0.1.0](validation-0.1.0.md)
and [0.1.1](validation-0.1.1.md).
