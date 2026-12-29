# Product-signed updates and boot slots

The update core verifies a publisher's system image, stages it on a private
system volume, and manages one trial boot before falling back. The
`appliance-update` publisher tool is available from the source checkout. The
released ISO/OVA boot path still starts its bundled kernel and initramfs. An
installed boot adapter is required to boot staged slots. The tool has no feed
poller or remote installation endpoint.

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
then remove the old key through that same path. Reload the protected policy
in the staging process when it changes. A feed cannot enroll or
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

## Slot store and boot adapter

Use the `appliance_init::boot_slots::SlotStore` API from a privileged local
process. Provision a private 0700 directory on a separate persistent system
volume, with trusted parent directories and durable file rename and directory
sync (for example ext4). Link the boot adapter with the root package library.
Provision the product policy through protected installation or administration.
Keep the factory system and rescue path in trusted boot media. The slot store
contains update images and metadata. Application data stays on a separate
volume and is mounted according to the installed system's configuration.

| Operation | Integration contract |
| --- | --- |
| `initialize(factory, data_schema)` | Provision once from the trusted factory boot in slot A. Persist the new directory in its parent at provision time. Treat missing state in an installed appliance as a recovery condition. |
| `stage(running, manifest, signature, payload)` | Pass the running slot from the trusted boot handoff. Verify and sync the private inactive image before atomically recording it as staged. Route the call through peer-authorized local administration. |
| `activate()` | Arm a staged release after the administrator requests a trial. Keep the known-good system serving until reboot. |
| `select_for_boot()` | Invoke exactly once in the trusted early boot coordinator. Verify and use the returned open image. A missing image selects factory A. Consume the trial durably before starting it. If the function errors, enter rescue. |
| `confirm_healthy(running, trial)` | Pass the trial receipt and slot via a trusted handoff to PID 1. Confirm only after the required services satisfy the configured health policy. |
| `status()`, `discard_staged()` | Inspect durable state and abandon an unarmed stage. After a storage error reread state before retrying. |

If a trial image fails verification or a prior attempt did not confirm, the
selector clears the candidate and selects the known-good system. A failed
verification of the known-good image or unreadable state requires trusted
rescue media. A hung trial needs a watchdog, an external health timeout or a
manual reboot before automatic fallback can run.

To wire the factory boot path, retain the GRUB entry in
`scripts/build/build-iso.sh` as rescue media and add an installed early-boot
image with the coordinator above. It must mount the private system volume,
consume the recorded selection before handing control to the slot system, and
handoff the verified file identity and trial receipt securely. Bind staging and
administration to the existing peer-credential authorization in runtime
control. In `src/main.rs`, place confirmation after required storage,
migration and service health checks. Health failure must leave the trial
unconfirmed and trigger bounded recovery. Validate at image creation and before
handoff that a trial cannot run a new data migration even if its manifest
declares the current schema. Define the concrete system payload layout and ABI
at the same time as the installed boot path.

## Persistent data and recovery limits

The core rejects releases requiring a different data schema. A slot switch
does not restore databases, files, users, configuration, migration markers or
external state. During a same-schema trial, application writes must remain
readable by the known-good release. Check compatibility for persistent
configuration, too.

A migration-capable adapter must quiesce application writes, validate the
ordered migration plan and source schema, record a verified restorable backup,
and persist consent for irreversible steps before they start. It must retain
backup provenance and restoration status across reboots. Block fallback into
a schema-incompatible application until the data has been restored or a
compatible system selected. Restoring the backup can drop writes that occurred
after it was taken. Keep a separate operator recovery path for failed
restoration and external effects. The current core does not execute migrations
or create, validate, or restore backups.

## VM acceptance for the installed adapter

Use fresh system and data disks and an isolated test publisher key. Record
serial logs, boot slot, release versions, replay floor, and a persistent-data
marker after each case.

1. Boot factory A on QEMU and VirtualBox. Enroll a test administrator, create
   a data marker, and verify an unprivileged user cannot stage or activate.
2. Stage a correctly signed second release and reboot without arming. Check
   that A still boots. Arm it, boot B, wait for the real service health signal,
   and reboot to confirm B remains selected with the same data marker.
3. Stage a third release and exercise both an unhealthy trial and a trial whose
   kernel hangs. Require bounded reboot and confirm B returns with the data
   marker. Reject replay of both the failed sequence and an older version.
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
