# Validation on 27 December 2026

Historical development snapshot before the public registry was configured.

## Local tests

17 Rust tests passed (seven CLI and VM, three cache and seven SDK). Formatting,
Clippy with warnings denied and shell and Python syntax passed. Coverage
included templates, invalid manifests, overwrite refusal, VM disk preservation,
a second NIC, OpenSSL signature failures, local image restoration, service
options, dependency cycles, persistent paths, migrations, ELF validation and
sendfile short transfers and offsets.

The firewall kernel `dist/appliance-linux-7.3.11-firewall-bzImage` measured
3,159,040 bytes with configuration and digest sidecars. It included Unix
sockets, MULTIUSER, futex, epoll, eventfd, timerfd, signalfd, POSIX timers,
file locking, inotify, TMPFS, shared memory and firewall features. Kconfig
resolution passed for minimal, network, firewall, storage and zerocopy.
Only firewall was booted in this particular check.

## QEMU runtime

```sh
QEMU=/path/to/qemu-system-x86_64 python3 tools/check-qemu.py \
  --project examples/runtime-check \
  --kernel dist/appliance-linux-7.3.11-firewall-bzImage
```

Two TCG boots with two vCPUs, 256 MiB RAM and a fresh ext4 disk verified
DHCP, route, DNS, loopback, local TCP, threads, epoll, timerfd, eventfd,
UID/GID 65534, service ordering, environment values with spaces, working
directories, service control, readiness failures, SIGKILL after ignored
SIGTERM, persistent directory seeding, migration once and orderly poweroff.
A separate stalled migration timed out without a success marker or application
startup. The rescue console could power down.

The console appeared after 1.51 and 1.39 seconds in these two runs. See
`examples/runtime-check/.appliance/qemu-check.log`. The ISO measured 14,630,912
bytes and initramfs 817,929 bytes. The workload deliberately includes failing
services. `appliance run --provider qemu` also exercised ISO boot extraction,
serial control and graceful poweroff. VirtualBox orchestration used mocks
for this kernel. A previous build had been checked manually.

## Backend, cache and transfer checks

The bundle-installed CLI created a project without a checkout and built an
ISO using compatible verified kernels without recompilation. Tests checked
determinism, SDK relocation and recovery, checksum mismatch, traversal,
links, absolute and duplicate paths and oversized archive entries. A separate
cache provided kernel and BusyBox without their source trees. Doctor accepted
Nix image tools. Stop mocks covered ACPI, timeout fallback, forced stop and
final state without touching a user VM.

One 32 MiB local file-to-Unix-socket TCG test verified payloads. Buffered I/O
took 137.546 ms (232.4 MiB/s) and sendfile took 132.213 ms (242.0 MiB/s).
A single run establishes no stable advantage or NIC, packet loss, AF_XDP or
firewall performance. The GNU CLI measured about 567 KiB, musl 665 KiB and
the local backend archive 3.28 MiB, excluding toolchains, caches and disks.
