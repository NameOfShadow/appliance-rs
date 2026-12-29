# Third-party components

The MIT license in LICENSE covers the original appliance-rs code, including
the Rust CLI, SDK, init, scripts and configuration. It does not relicense
third-party components distributed alongside it.

| Component | Version | License | Source |
| --- | --- | --- | --- |
| Linux | 7.3.11 | GPL-2.0-only, with Linux syscall exception | https://cdn.kernel.org/pub/linux/kernel/v7.x/linux-7.3.11.tar.xz |
| BusyBox | 1.37.0 | GPL-2.0-only | https://busybox.net/downloads/busybox-1.37.0.tar.bz2 |
| Rust standard library | Toolchain in rust-toolchain.toml | MIT OR Apache-2.0 (with third-party notices) | https://github.com/rust-lang/rust |
| musl libc | Provided by the musl toolchain | MIT, with upstream file notices | https://musl.libc.org/ |
| Rust libc crate | 0.2.178 | MIT OR Apache-2.0 | https://crates.io/crates/libc |

Linux and BusyBox license texts are in `licenses/`. Release builds collect
Rust and musl notices in `licenses/generated/` and include them in the binary,
backend and source archives. That generated directory is not tracked in Git.
The complete upstream Linux archive retains the
per-file licenses and the syscall exception text.

Every release distributes `appliance-rs-sources.tar.gz` alongside
`backend.tar.gz`. It contains the exact checksum-pinned Linux and BusyBox
upstream archives, generated kernel/BusyBox configurations, and the appliance-rs
sources and build scripts used for that release, plus musl sources for notices.
No Linux or BusyBox source
patches are applied by the release build. `release.json` records upstream hashes,
the project commit, toolchain and artifact hashes; `SHA256SUMS` covers the assets.

To rebuild, extract the source archive, copy `upstream/*` into the enclosed
project's `build/`, install the dependencies described in docs/releasing.md,
and run `scripts/build/release.sh` with `SOURCE_DATE_EPOCH` from release.json.
See docs/releasing.md for the source archive build mode.

If you redistribute a binary or modified image, retain applicable notices and
provide the corresponding sources and build recipes for the GPL components
you distribute. Keep the sources available alongside downloaded binaries.
An appliance application's license is chosen by its author; third-party
components embedded in that appliance retain their own licenses.

GRUB, xorriso, QEMU, OpenSSL and the host compilers are external host tools.
They are not embedded in the CLI or backend archive. A built ISO contains GRUB;
redistributors of an ISO must also provide the corresponding GRUB source and
notices for the version used. Version 0.1.0 release assets contain no ISO.

Release builds also collect original Cargo license and notice files under
`licenses/generated/cargo/`. Its `inventory.json` records the locked musl
runtime dependency candidates for the host CLI and guest init. The inventory
includes dependencies that optimization may remove. Each entry lists the
files preserved and any open questions, including alternative license terms
or unavailable files that require release review.
