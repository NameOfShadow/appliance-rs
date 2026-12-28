# appliance-rs roadmap

The platform builds Linux virtual appliances from independent Rust projects.
The project author owns the user interface, network policy, application
services and data model. The platform provides repeatable image construction,
a small guest runtime and local VM workflows.

## Delivered through 0.2.0

- Standalone CLI, templates, versioned manifest, host checks and project-local
  outputs. GitHub Releases and local registries supply checksum-pinned
  backends. Installed projects share cached snapshots.
- Minimal, network, firewall and storage kernels with verified configuration,
  optional Kconfig fragments, serialized source builds and cached artifacts.
  The firewall profile provides Netfilter, nftables, conntrack and NAT support.
- Rust commands, assets, service ordering, readiness, environment, working
  directory, numeric identities, logs, restart delays and a local control API.
  Persistent directories, explicit migrations and ACPI shutdown are available.
- VirtualBox and QEMU boot, VM recreation with a preserved disk, local ISO
  activation with optional OpenSSL signatures, ISO export and clean OVA export.
- Linux sendfile support for file streams. See the [runtime SDK](runtime-sdk.md)
  and [release checks](releasing.md).

## Prepared for 0.2.2

Configurable guest command links, explicit compiled applet exclusions,
boot executable and shared-library checks, verified ISO reuse and OVA
content checks have passed local acceptance. Ubuntu acceptance includes a
real dynamic application boot, recovery of corrupted QEMU boot files and
a rebuilt BusyBox that omits vi. Publication awaits CI and a release decision.

The CLI guide describes the supported loader search and its limits.
Background QEMU management and a complete dynamic loader model remain
development directions below.

## Next steps

1. Expand manifest parsing and diagnostics. Track the complete dynamic library
   graph, improve caching by source, toolchain and configuration, and support
   lifecycle management for background QEMU instances.
2. Improve service isolation, capabilities and log rotation. Provide complete
   service, terminal UI, router and firewall examples with clear policy defaults.
3. Separate management from packet processing. Evaluate AF_XDP and UMEM,
   queue assignment, buffer ownership, backpressure and fallback behavior.
   Probe actual driver support and report native versus copied operation.
   Benchmark throughput, latency, CPU use and packet loss on named hardware.
4. Establish trusted backend publishers and version compatibility rules.
   Design guest updates with staged verification, A/B boot and recovery.
   Define backup, schema compatibility and rollback independently of ISO
   activation. Current migrations require application-defined recovery.

These are development directions. The platform does not ship a turnkey
firewall, an AF_XDP engine or automatic guest and data rollback.
