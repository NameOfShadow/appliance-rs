# Local validation of the 0.2.x follow-up

These results apply to the local guest-command follow-up branch based on
0.2.1. They do not establish a published release.

- The workspace check passed with 31 Rust tests and 16 Python tests, formatting,
  Clippy with warnings denied, and shell and Python syntax validation.
- Cargo packaging and isolated installation from the unpacked crate passed.
  The installed binary continued to work after those sources were removed.
- The installed CLI packed the actual backend, installed it into a fresh
  checksum-verified cache and created a new project with networking and a
  custom command set. Cargo used offline mode.
- A single build produced ISO and OVA. Export verified the OVA descriptor,
  disk, manifest and embedded ISO checksum.
- An unchanged rebuild reused the verified ISO. Changing a project asset
  invalidated reuse. Corrupting the ISO prevented export. Rebuilding repaired
  it and the resulting checksum and standalone ISO export matched.
- Earlier checks of this branch booted standard, minimal and custom profiles
  through the CLI in QEMU and confirmed the expected command links. An imported
  custom OVA booted in VirtualBox, ran the sample utility and shut down by ACPI.
- A compiled ELF fixture checked recursive library resolution and rejection
  when a transitive library was absent. Script interpreter cycles and missing
  interpreters were rejected.

Ubuntu 24.04 acceptance of the packaged backend passed using a standard Rust
toolchain, native tools and QEMU without Nix. A real glibc-linked application
printed DYNAMIC-OK in the guest. Corrupting both extracted QEMU boot files
triggered extraction and the application booted again. A separately rebuilt
BusyBox omitted vi. The CLI rejected the original binary for the requested
exclusion and accepted the rebuilt binary. The guest reported vi as absent
and ran the dynamic application.

The recipe's optional-exclusion path has syntax and configuration review.
The runtime acceptance rebuilt BusyBox directly using its configuration
and make. A full source-recipe build remains covered by release CI rather
than this local test.

The dependency checker supports the loader search documented in the CLI
guide. Custom loader caches, inherited RPATH and runtime dlopen are outside
the verified coverage. ISO reuse fingerprints executable tools and boot
inputs. Tool data such as GRUB module files are not separately fingerprinted.
After changing those files, remove .appliance/iso-inputs to force regeneration.
Background QEMU lifecycle management remains a development direction.

These results support preparation of 0.2.2. They do not establish publication.
