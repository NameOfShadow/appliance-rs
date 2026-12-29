# Product-signed updates and boot slots

An installed appliance boots a trusted Linux kernel and a coordinator from
its GRUB media. The coordinator boots either the bundled factory userspace
or a verified userspace image from an A/B system volume. The ordinary
`appliance build --format iso` image continues to boot its own bundled
kernel and initramfs. Installed updates have no network feed or remote
installation endpoint.

## Publish and verify an image

A v1 release consists of the exact JSON manifest, its detached raw 64-byte
Ed25519 signature, and the complete system image. The manifest binds the image
length and SHA-256 digest to the product ID, channel, architecture, sequence,
system and application SemVer versions, inclusive boot ABI range, required data
schema, optional HTTPS payload URL and release notes. The trusted boot adapter
defines the image layout for its ABI. Publishers supply an image in that format.

Create a release spec such as `release.json`:

```json
{
  "product": {"id": "org.example.edge", "channel": "stable", "arch": "x86_64"},
  "release": {"sequence": 12, "system": "1.3.0", "application": "2.1.0"},
  "boot_abi_min": 1,
  "boot_abi_max": 1,
  "data_schema": 4,
  "payload_url": "https://updates.example.org/edge/stable/system-12.img",
  "release_notes": "Fixes reconnect behavior."
}
```

Generate the manifest from the final image. Sign those exact bytes on an offline
signing system with the publisher's Ed25519 key. Keep the private key out of the
checkout, artifacts, and guest systems.

```sh
cargo run --locked --features update-tool --bin appliance-update -- \
  manifest release.json system-12.img > manifest.json

openssl pkeyutl -sign -inkey publisher-private.pem -rawin \
  -in manifest.json -out manifest.sig
```

Provision a trusted local policy independently of the feed. Its JSON has
`product` (the same object as above), `boot_abi` (the provisioned adapter ABI),
`max_image_bytes` (a positive deployment-specific upper bound) and `keys` (a
list of hex-encoded raw 32-byte Ed25519 public keys). With an Ed25519 PEM public
key, the following exports the 32-byte key from its DER SubjectPublicKeyInfo.

```sh
openssl pkey -pubin -in publisher-public.pem -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n'
```

Any configured key can sign releases. For rotation, provision the new key
through the existing trusted administration path, switch the publisher to it,
then remove the old key through that same path. For an installed appliance,
replace the trusted coordinator media and reboot to apply each policy change. A feed cannot enroll or
revoke keys. A deployment is pinned to one channel.

Verify the supplied files against the provisioned policy:

```sh
cargo run --locked --features update-tool --bin appliance-update -- \
  verify policy.json manifest.json manifest.sig system-12.img
```

This checks authenticity and compatibility. The slot store adds replay and
downgrade checks at staging, against the highest accepted release. The sequence
must increase, neither version can decrease, and at least one version must
increase in SemVer precedence. Build metadata alone cannot advance a version.
A staged release advances the release floor even if it is discarded or fails
its trial. Fix a failed rollout with a new release. Recovery to the already
accepted known-good slot keeps the floor. Restoring an old system-store backup
or VM snapshot also restores its floor. Protect and back up the store as part of
the deployment's trusted system state.

## Build and provision installed media

ABI 1 is Linux x86_64 userspace under the installation's fixed trusted
kernel. Its image is the eight bytes `APPLSYS1`, a big-endian unsigned
32-bit data schema, and an uncompressed GNU tar archive of the assembled
root. The archive includes the static `/init`, BusyBox, applications and
baked configuration. PID 1 uses a fresh tmpfs root on every boot. Allow
memory for the expanded userspace, services, and the compressed factory
payload at early boot. The installed policy caps each image at 1 GiB.
A kernel change requires replacing the trusted boot media separately.

From the source backend, use the assembled `.appliance/rootfs` from an
ordinary project build, or the `rootfs` produced by
`scripts/build/build-initramfs.sh`. Pack the complete release image before
generating and signing its manifest:

```sh
python3 tools/pack-initramfs.py .appliance/rootfs system-12.img --installed-schema 4
```

Build the trusted kernel with the installed watchdog fragment. Select a
kernel profile/fragment combination with the controllers that will expose
both volumes in the intended hypervisor.

```sh
APPLIANCE_KERNEL_FRAGMENT="$PWD/config/kernel/installed.config"   APPLIANCE_KERNEL_OUTPUT="$PWD/dist/installed-kernel"   ./scripts/build/build-kernel.sh
```

Create `coordinator.json` with two objects. `installation` contains
`policy` (the complete trusted policy above, with `boot_abi: 1`),
`system_device`, `data_device`, `data_schema`, and `required_services`.
`factory` contains the bundled system's `sequence`, `system`, and
`application` as in a release spec. Pin device paths to the installed VM's
controllers and disk order. Direct kernel device names such as
`/dev/vda` and `/dev/vdb` are supported. List at least one continuously
supervised service with a `health_file` beneath `/run/`. That service should
publish the marker only after it can actually serve and remove it when it
becomes unhealthy.

```sh
scripts/build/build-installed-boot.sh   dist/installed-kernel .appliance/rootfs coordinator.json installed.iso
```

Boot the installed media in the VM with separate ext4 system and application
data volumes. Protect the GRUB media, its boot parameters, kernel, factory
archive and policy through the deployment's trusted boot configuration.
The system filesystem's root must be owned by root with mode 0700. Prepare a
root-owned, mode-0600 `.appliance-data-schema` at the data filesystem root
with the decimal schema and a trailing newline, for example `4
`. Verify
the existing data is compatible before adding a marker to an existing disk.
Prepare a root-controlled `appliance-update-inbox` under that same filesystem
root. An operator can deposit update bundles there offline or provision
appropriate access for a trusted upload workflow.

Select **Provision factory slot A once** for a fresh system volume. It
creates the private slot state and boots factory A. Use **Appliance installed
system** on subsequent starts. The ISO can remain attached as trusted
boot media while slots persist on the disk. An existing trusted GRUB
installation can also serve the same `/boot/vmlinuz`,
`/boot/installed.cpio.gz` and `/boot/grub/grub.cfg` from protected boot
storage. Missing or unreadable slot state on a normal boot enters recovery.
The **Offline recovery** entry parks PID 1 with diagnostics and leaves both
disks unmounted. Use separately trusted maintenance media for system-volume
inspection or data restoration. Retain the protected factory media and
do not select an ordinary application ISO for recovery against live data.

For a serial-only VM, use trusted GRUB entries with
`console=ttyS0,115200` as the sole console argument. The supplied entries
put `console=tty0` last, which directs the guest login to the virtual terminal.
To enroll the initial administrator, add `appliance.enroll=admin` to the
trusted provisioning entry for that boot and follow the password prompts.
Select the ordinary installed entry on later boots.

The installer consumes a trial in durable system state before unpacking it.
Each attempted boot gets a fresh receipt, passed through a sealed inherited
descriptor on the trusted PID 1 exec path. PID 1 checks the running slot,
trial and schema against durable state before it mounts application data
writable. The data marker preflight uses ext4 read-only with journal replay
disabled. A missing or mismatched marker or a baked legacy migration
declaration blocks installed startup. The configured data device is used
for installed boots. The ordinary ISO retains its storage lookup and
legacy migration behavior.

A one-shot 180-second kernel soft watchdog starts before trial unpacking,
and travels through the same exec. PID 1 confirms only after persistent
storage setup, access and enrollment, guest lifecycle readiness, and five
continuous seconds of healthy required services. It then disarms the
watchdog. A failed trial whose kernel still runs timers reboots for automatic
fallback. ABI 1 uses the same kernel for both slots. Cover a hard lock of the
trusted kernel with a tested external VM reset policy if required by the
deployment.

## Runtime commands

From an authenticated guest administrator or root session, use
`appliance-update-control status`, `stage ID`, `arm` and `discard`. Place
`manifest.json`, `manifest.sig`, and `system.img` in
`/data/appliance-update-inbox/ID`. IDs contain 1–64 ASCII letters, digits,
underscores or hyphens. The inbox and bundle directories and the three files
must be actual directories and regular files. Stage accepts the complete
signature and exact payload only. Arm a staged release and reboot to start
its one trial. Discard abandons an unarmed stage.

All commands use the existing Unix socket at `/run/appliance/control.sock`
with kernel peer credentials. The command contracts for SDK clients are:

| Request | Successful reply after `OK v1 ` |
| --- | --- |
| `v1 update status` | JSON with `running_slot` (`A` or `B`), `trial` and `busy` booleans, nullable `slots` and nullable `last`. |
| `v1 update stage ID` | `accepted` after admission to the local worker. |
| `v1 update arm` | `accepted` after admission to the local worker. |
| `v1 update discard` | `accepted` after admission to the local worker. |

Requests and replies are newline-terminated. `slots` has `known_good`,
`data_schema`, `highest_accepted` (a release object), and a nullable
`pending` pair `[slot, phase]`. Phases are `Staged`, `Armed`, and
`Attempted`. `last` has `action` and `outcome`. The latter contains
`error` (nullable string) and can contain a fresh `slots` snapshot.
Poll status until `busy` is false and check `last.outcome.error` before
rebooting or issuing the next mutation. Only one mutation runs at once.
Mutations require a running known-good slot. Bundle I/O and verification run
in the worker. A stalled underlying disk can delay that operation while
the supervisor continues.

## Data compatibility and offline migration design

Same-schema releases must preserve the known-good application's ability to
read persistent databases, configuration, access records and other files
written during a trial. A slot switch cannot recover modified application
data or external effects. Installed ABI 1 refuses schema-changing images and
legacy boot migrations. Stage a release only after checking its lifecycle
jobs and application behavior against the same-schema write requirement.

The offline transaction core takes a versioned plan tied to the exact signed
manifest and payload, the provisioned installation and data volume, and the
source and target schemas. It records progress on the protected system volume
and uses a separate private location for backup data. This is a library for
trusted maintenance media. The installed control socket and coordinator still
reject schema changes.

| Durable state | Required transition |
| --- | --- |
| Prepared | Stop dependent writers, establish exclusive maintenance, verify source schema and an ordered, versioned plan tied to the exact target digest. Record a deadline per step and per transaction. |
| Backup verified | Copy the offline volume with a byte limit. Sync the backup outside the data volume, re-read it into a disposable image, and check its digest and source-reader validation. Publish the backup digest and creation time alongside the plan and identities before changing data. |
| Authorized | Record explicit approval for irreversible steps before execution. The approval includes the transaction ID, plan fingerprint and backup provenance. Declining before execution permits the unchanged source to boot. |
| Executing | Persist step intent before each action and completion after durable validation. After interruption, only replay independently proven idempotent steps. An uncertain step blocks automatic progress. |
| Target verified | Validate actual target data with readers from the exact signed target. The current coordinator keeps boot blocked here because target slot publication and health handoff still need an adapter. |
| Restored | Restore from the verified backup in maintenance mode, revalidate identity, contents and the source schema, and durably record restoration before booting a source-schema slot. |

A protected migration journal blocks slot selection and writable data mounts
until cancellation or a verified restore. After either transition, the
coordinator also checks the source schema marker and the root-owned, mode-0600
`.appliance-data-id` file containing the exact 32-byte volume ID as provisioned
by the maintenance adapter. Recovery restores a whole-volume backup and can
discard writes made after the backup. An unreadable journal or failed restore
requires trusted offline recovery.

A production maintenance adapter must fence all writers, including other
machines with access to the data, before taking the snapshot. It must bind the
provisioned volume identity, supply a trusted clock, provide source and target
readers, supervise and reap step processes within the deadlines, and collect
approval through an authorized local interface. The transaction core checks
deadlines between I/O operations. Blocked storage operations still require the
maintenance environment's watchdog. Before enabling schema changes, exercise
those boundaries and integrate durable signed target slot publication, the
replay floor and health confirmation. Source-slot fallback is available after
source restoration succeeds.

## VM acceptance for the installed adapter

Use fresh system and data disks and an isolated test publisher key. Record
serial logs, boot slot, release versions, replay floor, and a persistent-data
marker after each case.

1. Boot factory A on QEMU and VirtualBox. Enroll a test administrator, create
   a data marker, and verify an unprivileged user cannot stage or activate.
2. Stage a correctly signed second release and reboot without arming. Check
   that A still boots. Arm it, boot B, wait for the real service health signal,
   and reboot to confirm B remains selected with the same data marker.
3. Stage a third release and exercise both an unhealthy trial and a PID 1 stall with kernel timers
   running. Require bounded reboot and confirm B returns with the data marker.
   Test hard kernel locks separately with an external reset policy if provided. Reject replay of both the failed sequence and an older version.
4. Force VM power-off during image transfer, after image publication and
   before state publication, after arming and before handoff, during startup,
   and during confirmation. Reboot after every cut. Require either the
   previous durable state or the completed transition, and prohibit selection
   of a partial image. Check the replay floor after each cut.
5. Exercise a full system volume, corrupt staged image, corrupt known-good
   image and unreadable slot state on disposable copies. Verify the expected
   fallback or rescue path and the unchanged application data volume.
6. Reject altered manifests and signatures, an untrusted key, another product
   and channel, wrong architecture or boot ABI, and mismatched image size or
   digest. Rotate keys through administration and reject the retired key.
7. Reject a changed data schema and any undeclared migration before trial.
   When a migration adapter exists, also rehearse interrupted reversible
   migration, declined irreversible migration and restoration from backup.
