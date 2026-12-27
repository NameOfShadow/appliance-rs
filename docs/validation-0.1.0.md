# appliance-rs 0.1.0 candidate validation

27 December 2026. This historical report covers local preparation and a
draft candidate. Public release status was unconfirmed at the time.

## GitHub and VirtualBox

Commit `2904601` passed Ubuntu CI. Release run `52087770172` took 18m16s,
including QEMU, artifact upload and draft creation. All checksums passed for
`appliance-rs-linux-x86_64.zip`. The isolated Nix host cache installed backend
`a1a237a68a104a54fb713679542b278852c6e88a1c1156bbb25f50fed9ef891c`.

Project `v010-check-1798365034` used the packaged SDK and minimal kernel.
VirtualBox booted with DHCP. ACPI shutdown via `stop --timeout 20` succeeded.
`/data/release-test.txt` retained `test` after restart and recreation with
a new UUID. Immediate recreation encountered `VBOX_E_INVALID_OBJECT_STATE`
until the frontend released its lock. A later retry succeeded.

The fix retries only that lock failure for up to ten seconds while checking
state and configuration path. File removal follows successful unregister.
Mocks simulated two lock failures and preservation of VM files and disk on
other errors. After the fix, 19 Rust and five Python tests, formatting,
Clippy and syntax checks passed. Mock GitHub checks covered creation, draft
publication, public replacement refusal, corrupt assets and upload failure.
Immediate recreation still needed a retest with the rebuilt candidate.

## Local preparation and scope

- Initial checks passed 19 Rust and four Python tests, Clippy with warnings
  denied, formatting, script syntax and parsing three workflows with PyYAML.
  Tag checks accepted v0.1.0 and rejected v0.1.1. Tests covered cache and VM
  behavior, SDK formats, evdev, registry URLs, upstream integrity, pinning,
  source provenance, notices, normalized timestamps and output exclusions.
- The static musl CLI lacked PT_INTERP. An isolated install built a project
  from the cached backend and restored its SDK offline after relocation.
  See `dist/validation/installed-backend-build.log`.
- LLVM rebuilt firewall. GCC 15.2.0 produced minimal (2,696,192 bytes),
  network (2,769,920), firewall (2,855,936) and storage (3,515,392).
  Configuration and digest checks passed with INPUT_EVDEV and no kernel Rust.
- Initial QEMU TCG boots checked service environment, working directory,
  identities, networking, timeouts, one-time migration and persistent data.
  QMP system_powerdown delivered KEY_POWER. Follow-up checks covered child
  reaping after SIGKILL, read-only remount, sync and clean offline e2fsck.
- The final isolated backend passed six boots, three firewall and one per
  other profile. DHCP, file retention, migrations, ACPI and `e2fsck -fn`
  passed. A missing runtime pin was fixed in `tools/prepare-runtime.py` and
  regression tested. See `dist/validation/packaged-runtime-check.log` and
  `dist/validation/packaged-qemu-check.log`.

The initial shell lacked networking and /dev/vboxdrv. Offline fixtures and
cached archives covered local preparation. CI and the separate host supplied
fresh downloads and real VM checks. TCG timings do not establish hardware
throughput. AF_XDP, A/B guest updates, data rollback and a complete firewall
were outside this release.
