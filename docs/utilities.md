# Utilities in Appliance OS

## Current BusyBox

The original BusyBox 1.37.0 build exposed 396 applets through symlinks to one
1,414,352-byte C executable. The appliance profile selects 59 applets; exact
binary and initramfs sizes are reported by each build. The full original applet
list is preserved in `config/busybox-all-applets-1.37.txt`.

The trimmed build is configured by `config/busybox-appliance.config`. It keeps
the interactive shell, boot/service commands, basic file and process tools,
and a small troubleshooting and network set. The exact removed applet set is
listed in `config/busybox-removed-applets-1.37.txt`. It does not include
package managers, disk formatters, printer/mail/FTP servers, cron, or the broad
collection of embedded-device tools.

## Why these remain

| Purpose | Current applets | Why they remain |
| --- | --- | --- |
| Console | `ash`, `clear`, `cttyhack`, `setsid` | Interactive shell with line editing/history/Tab completion, screen clearing, and controlling serial TTY |
| System control | `mount`, `umount`, `hostname`, `poweroff`, `reboot`, `sync` | Rescue shell and clean shutdown; Rust PID 1 now mounts boot filesystems and sets the hostname directly |
| Files | `cat`, `ls`, `cp`, `mv`, `rm`, `mkdir`, `rmdir`, `ln`, `chmod`, `touch`, `pwd`, `readlink`, `mktemp` | Rescue shell and appliance maintenance |
| Process/debug | `ps`, `kill`, `sleep`, `dmesg`, `free`, `df`, `uname`, `id`, `whoami`, `which` | Diagnose and operate the guest |
| Text | `grep`, `sed`, `head`, `tail`, `wc`, `echo`, `printf`, `env`, `date` | Shell scripts and inspection |
| Archive/editor | `tar`, `gzip`, `gunzip`, `vi` | Inspect/import configuration and edit files in rescue mode |
| Network | `ifconfig`, `ip`, `route`, `ping`, `nslookup`, `udhcpc` | Configure/inspect interfaces and routes, test reachability and DNS, and obtain an IPv4 lease |

BusyBox applets are written in C. The OS PID 1 and service supervisor are Rust.
The Linux network drivers are currently built into the kernel for virtio-net
(QEMU) and Intel e1000/e1000e (common VirtualBox and VMware configurations).
The Rust `appliance-net` service reads `/etc/appliance/network.conf` and supports
multiple interfaces with DHCP or static IPv4 configuration. It applies
addresses, one default route and one DNS source. `appliance-net status` shows
the current state; `show-config` and `check` inspect the stored settings; `set`
and `remove` edit them; `apply` reloads direct file edits. A reload sends a local
signal to PID 1, which restarts only the network service and terminates its
process group, including the previous DHCP client. The manager clears addresses
from its previously managed interfaces before applying the new configuration.
BusyBox `udhcpc` remains the DHCP lease engine; its lease hook is handled by the
Rust executable, so network configuration is no longer spread across shell
scripts. Link-event monitoring is not implemented yet. QEMU currently uses
virtio-net; e1000/e1000e are built in for common VirtualBox and VMware guest
profiles. A physical Realtek Wi-Fi adapter needs its exact chipset/USB ID and
the matching kernel driver and firmware.

PID 1 reaps all exited children with nonblocking `waitpid`, including orphaned
grandchildren. A zombie is already terminated; the parent removes its process
table entry by waiting for it, rather than by sending it another signal.

## Rust replacement candidates

- PID 1 now mounts `proc`, `sysfs`, and `devtmpfs` through Rust FFI and sets the
  hostname by writing `/proc/sys/kernel/hostname`; it no longer spawns BusyBox
  for those boot operations.
- `Armybox` is the closest found project to a full Rust BusyBox/Toybox
  replacement: its repository advertises a multicall binary with a shell,
  networking commands, and hundreds of applets. Treat it as an evaluation
  candidate, not a proven drop-in: compare its actual applets, build it for
  x86_64 musl, and run our boot/network/rescue scenarios before replacing the
  current binary.
- `uutils/coreutils` is the strongest existing Rust replacement for common file
  commands such as `ls`, `cp`, `mv`, and `chmod`. Its project status lists
  `grep` as beta and `sed`, `awk`, and several Linux-specific utility groups as
  incomplete, so each applet needs a compatibility and size check before use.
- `brush` is a Rust shell aiming for Bash/POSIX compatibility and is a closer
  candidate than Nushell for replacing `ash`; keep `ash` until brush has been
  cross-built for musl, fit-tested in the initramfs, and checked for the exact
  interactive and script features we use.
- Keep BusyBox `ping`, `nslookup`, `ip`, and `ifconfig` for rescue diagnostics.
  The Rust manager owns appliance interface configuration; replacing the DHCP
  engine and adding link-event recovery are later steps.
- Keep common rescue commands until equivalent Rust tools exist and have been
  tested. Removing a command before replacement would make the VM harder to
  inspect and recover.
- Next: a Rust service-control client (`svc start|stop|status`) that talks to
  the supervisor. This replaces BusyBox process-control scripts rather than
  reimplementing general-purpose Unix tools.
- Later: `poweroff` and `reboot` can become Rust built-ins in PID 1, while
  diagnostic shell tools remain available through the command environment.
- `crond` is not part of PID 1's current job. If scheduled appliance jobs are
  needed, a Rust timer service can run under the supervisor; the supervisor
  itself currently only starts and restarts services.
- Keep `ash` for now. Replacing a shell means implementing a parser, pipelines,
  redirections, job control, and shell scripting. A Rust shell is not needed to
  make the appliance Rust-first.

## Candidate audit (2026-12-26)

| Candidate | Coverage and status | Published footprint | Current decision |
| --- | --- | --- | --- |
| [Armybox](https://github.com/quinnjr/armybox) | `v0.5.0` exists; latest checked `main` commit is `44e0c23` from 2026-10-12. Its default build exposes 303 applets, but it has no `cttyhack` or DHCP client applet. | Official v0.5.0 musl binary: 1,115,872 bytes. Our full build: 1,156,832 bytes. A selected 65-applet build: 317,144 bytes. | Do not combine with the current BusyBox or replace it yet: measured `grep` is 6.39x slower, while the selected build still needs BusyBox functionality for a complete boot/network path. |
| [RustBox](https://github.com/evaitl/rustbox) | New BusyBox-style project; reports shell, DHCP, network, init and utility coverage. | Author reports about 2.6 MiB static musl with defaults. | Do not adopt while the repository has no license grant. |
| [Rustybox](https://rustybox.io/docs/) | Core edition has 85+ safe Rust applets; full edition advertises 300+ but includes BusyBox-derived transpiled code. | Project reports about 25 MiB raw / 3.2 MiB slim UPX for core. | Too large for our current tiny initramfs target; full edition is not a clean all-safe-Rust replacement. |
| [uutils/coreutils](https://uutils.org/) | Strongest-maintained common file command suite; Linux system utilities and text tools have mixed completion status. | Published x86_64 musl release archive is about 5.13 MiB (archive, not installed binary). | Good source for selected applets only; the full suite is not a footprint win unless a feature-selected build proves otherwise. |
| [Brush](https://github.com/reubeno/brush) | Bash-compatible Rust shell with broad CI and compatibility tests; some Bash features remain missing. | No directly comparable small-initramfs binary size found. | Candidate to test against our console and script needs; no proven size or boot-time win yet. |

These are upstream-published numbers, not results measured on our machine, and
the projects do not all use the same stripping or compression settings. Before
switching an applet, build a pinned revision for `x86_64-unknown-linux-musl`,
measure the installed binary and gzip-compressed initramfs, and compare the
same command workloads and QEMU boot path. Rust is a memory-safety and
maintenance goal here; performance and size improvements must be demonstrated
per replacement.

### Armybox measurements on this host

The upstream README's 108 KB claim does not match its default 303-applet build.
With `rustc 1.96.0`, the full build is 1,156,832 bytes; the `minimal` profile
(six logical applet features) is 95,944 bytes. The local release build uses
`opt-level = "z"`, fat LTO, one codegen unit, abort-on-panic, and symbol
stripping. Running `strip --strip-all` on the already stripped release asset
did not change its size. The official v0.5.0 asset has 303 applets and is
1,115,872 bytes, confirming that the full suite is about 1.1 MB rather than
108 KB.

The 65-applet build selected for comparison is 317,144 bytes, 53,424 bytes
(14.4%) smaller than our 370,568-byte BusyBox. It includes a few extra applets
required by Armybox feature dependencies. It still lacks `cttyhack` and
`udhcpc`, so this binary-size difference does not yet translate to a bootable,
networked image.

For 100 process launches per command after five warm-ups, on the host (not
inside QEMU), p50 times were:

| Workload | BusyBox p50 | Armybox p50 | Armybox / BusyBox |
| --- | ---: | ---: | ---: |
| `echo` | 0.145 ms | 0.137 ms | 0.94x |
| `ls` over 100 files | 0.361 ms | 0.272 ms | 0.75x |
| `grep -c` over exactly 1 MiB | 33.694 ms | 215.228 ms | 6.39x |
| `cat` over exactly 1 MiB | 0.276 ms | 0.282 ms | 1.02x |

Outputs matched for these workloads (directory-entry order for `ls` was
normalized). Host `ru_maxrss` medians for the tiny `echo` and 100-file `ls`
processes differed by only 2–4 KiB, within the noise of this measurement.
`ip` was not timed on the host because the sandbox denies BusyBox's netlink
socket; a QEMU comparison is needed. The measured command gains are tiny for
`echo`/`ls`, neutral for `cat`, and strongly negative for `grep` on this input.
No compressed-image saving has been measured for replacing the BusyBox binary.
The current direct-Rust mount/hostname change keeps BusyBox in the image for
the console and other commands; the rebuilt archive is 1,515 bytes larger than
the previous one, so it currently has no image-size win.

### Boot comparison

Five alternating QEMU runs used the same Linux 7.3.11 kernel, BusyBox, network
configuration, 256 MiB guest memory, two vCPUs, and TCG. The baseline uses the
previous Rust init path with BusyBox mount/hostname commands; the new path does
these operations directly from Rust. Host wall time from QEMU launch to the
serial marker had these p50 results:

| Milestone | Baseline | Rust path | Difference |
| --- | ---: | ---: | ---: |
| Console ready | 2.139 s | 2.118 s | -21 ms |
| DHCP lease configured | 2.301 s | 2.273 s | -28 ms |

The run ranges overlap, so five runs do not establish a reliable speedup. Guest
monotonic markers put PID 1 start at about 0.88 s and console readiness at
0.95–0.98 s; DHCP completed at 1.10–1.17 s. The current change saves roughly
30 ms between PID 1 start and mount completion, but most elapsed boot time in
this TCG setup is before PID 1 starts. The console starts before DHCP finishes,
so network setup is already asynchronous with respect to interactive readiness.

A separate one-run `initcall_debug` profile identified the largest kernel
initializers in this QEMU setup: `acpi_init` 156 ms, `pty_init` 91 ms,
`virtio_pci_driver_init` 17 ms, and `inet6_init` 15 ms. These are diagnostic
single-run timings with verbose kernel logging, not a promised boot-time saving.
ACPI supports VM power management and PTYs may be needed by future console or
remote-access tools, so keep both enabled in the general kernel. They are the
first items to test in a QEMU-specific kernel profile, with poweroff, console,
network, and repeated-boot checks before adopting any reduction.

### Current implementation choice

Keep the trimmed BusyBox as the only general-purpose command bundle. Keep Rust
for PID 1 and service supervision, where it already owns mount setup, hostname
configuration, and child reaping. Shipping both BusyBox and Armybox would add
317,144 bytes before any reduction to BusyBox, while the measured command
results do not show a broad speed improvement. The current Rust init path shows
only a 21–28 ms p50 change in five QEMU runs, with overlapping run ranges; treat
that as inconclusive. Reconsider Armybox only after a complete
boot/network/console replacement is measured in QEMU and its command workloads
match or beat BusyBox; otherwise retain the simpler, proven setup.

## Building and size

`./appliance build busybox` builds a static musl BusyBox from the checked source tree
using the explicit applet profile. `./appliance start` builds it when absent and then
rebuilds the initramfs. Removing only symlinks does not remove compiled code;
the profile is what reduces the BusyBox binary itself.

## Project command selection

The CLI supports standard, minimal and custom command sets in appliance.toml.
Run `appliance commands` to inspect selected links and compiled applets.
See the [CLI guide](cli.md#select-guest-commands) for configuration and validation.
Selection changes symlinks. Rebuild BusyBox to change compiled applets.
