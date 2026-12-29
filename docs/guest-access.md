# Guest identity and access

New images start with a locked root account and a locked non-root
administrator named `admin` (UID/GID 1000). The console prompts for login.
The development exec broker remains a separate, opt-in channel running as
UID/GID 65532.

## Enroll an account

Build the image and start QEMU from a trusted console with a persistent data
disk.

```sh
appliance build
appliance run --provider qemu --enroll admin
```

The guest asks twice for a password of 14 to 128 printable ASCII characters
with terminal echo disabled. The password goes to BusyBox's SHA-512 crypt
implementation over a private pipe. Only the salted hash is written to the
guest data disk. Use a unique, randomly generated password. Subsequent boots
use the normal run command.

Enrollment accepts an unenrolled administrator or login account declared in
the image. Service accounts have locked credentials. The kernel argument
carries the account name, and the console reads the password.

For VirtualBox, `appliance run --provider virtualbox --enroll admin` presents
enrollment in the VM window. With `--headless`, attach to the path printed as
`Console` from another host terminal, for example with
`socat -,rawer,echo=0 UNIX-CONNECT:.appliance/virtualbox-access/console.sock`.
The enrollment image requires `xorriso`.

Run `appliance-access passwd` from an active guest login to change that
account's password. The guest verifies the current password and saves the
replacement to the same durable credential store. Password input stays
within the guest terminal and authenticated local socket. Provisioned SSH
keys need a guest login mechanism that verifies them. The supported guest
console uses BusyBox password authentication.

## Declare identities

Set the product identity and accounts in the Rust system spec. Keep IDs and
account names stable across image updates.

```rust
let worker = AccountSpec::new("worker", 1100, 1100, AccountRole::Service);
let identity = IdentitySpec::new("Lab Appliance", "2026.1", "lab-host")
    .console_banner("Lab appliance console")
    .group(GroupSpec::new("workers", 1100))
    .account(worker.clone());

let appliance = ApplianceSpec::new("lab")
    .identity(identity)
    .file(RootfsFile::new("assets/settings.txt", "/opt/lab/settings.txt", 0o640)
        .owner(1100, 1100))
    .service(ServiceSpec::restart("worker", "/usr/bin/worker").run_as(&worker));
```

Declared UIDs and GIDs range from 100 to 60000. The product and version appear
in `/etc/os-release`. Home directories are
private children of `/home` and can be set per account. Login accounts can
select a shell under `/bin` or `/usr/bin`. Supplementary groups are applied
to console logins. A supervised service uses its declared primary UID/GID
and runs without supplementary groups. Existing services that omit an
identity keep their current privileges.

For guest file ownership, declare both IDs in the identity spec. The builder
writes those IDs into the initramfs for non-executable data under `/opt`,
`/srv` or `/var/lib`. Persistent application directory seeds preserve that
ownership. Avoid placing files in paths that are hidden by appliance mounts
unless the directory has a corresponding persistence declaration.

## Manage access

```sh
appliance-access whoami
appliance-access account status operator
appliance-access account lock operator
appliance-access account unlock operator
appliance-access poweroff
```

The SDK provides the same operations in `appliance_sdk::access`. PID 1
authorizes the Unix socket using kernel peer credentials. Known local
accounts can inspect their own identity. Active administrators can manage
login state, control configured application services, and request graceful
shutdown. Network, console, and development broker management remain
root-only. The last enrolled administrator cannot be locked. Locking an
account blocks new logins and future privileged requests. Existing processes
stay running.

## Delegate read access

In a format-2 `appliance.toml`, set the top-level `runtime-permissions` key
before any TOML tables. The path is relative to the project. This example
uses a system spec that declares the service account `reader` at UID 1100.

```toml
format = 2
runtime-permissions = "assets/runtime-permissions.json"
```

Save the version-1 policy below at `assets/runtime-permissions.json`.

```json
{
  "version": 1,
  "subjects": [
    {
      "account": "reader",
      "uid": 1100,
      "grants": [
        {"operation": "service-status", "service": "worker"},
        {"operation": "journal", "service": "worker"}
      ]
    }
  ]
}
```

During `appliance build`, the backend validates the policy against the
assembled identity configuration and packs it as a root-owned regular file
with mode `0444` at `/usr/lib/appliance/runtime-permissions.json`. Existing
SDK file assets at this path are also validated. Use one declaration for
the policy. Projects that omit the optional policy keep their built-in
permissions, including projects using format 1.

PID 1 loads the policy once at access initialization. Each grant adds a
read permission for one exact resource or for a named system-wide read
listed below. The account name and UID must match an image-declared service
or login account. A login account must also be enrolled and unlocked at the
time of each request. The 64 KiB policy limit, file ownership and mode,
directory ownership and write protection, and schema are checked at load.
An absent policy uses built-in permissions. If a policy is present but
cannot be loaded or validated, PID 1 reports the error, disables custom
grants, and limits management to the built-in reads and self-service
password rotation.

To change grants, supply the policy in the next image. The socket exposes
no operation to change policy. On installed systems the managed signed
update interface uses a bundle ID to stage a verified image in the inactive
slot. The request has no destination path or slot override. Administrator
and UID 0 peers are subject to the same stage, arm and discard contract.
Trial confirmation belongs to the supervisor health gate.

## Configure mutations

Version 2 requires a `mutation-mode` and accepts the same read grants as
version 1. The control socket wire format stays at v1.

| Mutation mode | Who can issue management mutations |
| --- | --- |
| `read-only` | All peers, including UID 0, are limited to their permitted reads and self-service password rotation. |
| `admin-only` | Active administrators and UID 0 use the built-in mutation permissions. |
| `custom` | The built-in administrator and UID 0 permissions still apply. An active login or declared service account can also use its exact service action grants. |

For a read-only image, use
`{"version":2,"mutation-mode":"read-only","subjects":[]}`. Read access
still follows the account role and explicit read grants. The read-only
mode blocks socket-driven service control, account locking and unlocking,
poweroff, lifecycle apply and retry, and signed update stage, arm and
discard. It also disables the legacy live network reload signal. Automatic
supervision, boot-time lifecycle work, health-based trial confirmation,
trusted-console enrollment, and ACPI power events continue. An active
login can still rotate its own password by presenting the current one.
Set the mode at build time. For installed systems, plan for
[trusted offline recovery](signed-updates.md) before choosing read-only,
since changing modes requires booting a different image.

This version-2 policy allows the service account `operator` at UID 1100 to
read the status of `worker` and request its restart.

```json
{
  "version": 2,
  "mutation-mode": "custom",
  "subjects": [
    {
      "account": "operator",
      "uid": 1100,
      "grants": [
        {"operation": "service-status", "service": "worker"},
        {"operation": "service-control", "action": "restart", "service": "worker"}
      ]
    }
  ]
}
```

Each `service-control` grant names exactly one action (`start`, `stop`,
or `restart`) and one service. The build requires a restart-supervised
application service with an explicit nonzero UID and GID and no declared
dependents. The console, network manager and development broker are
reserved. PID 1 also checks that the running service definition matches
the baked configuration, has no live dependents, and is outside the
installed boot health gate. Configuration drift and lifecycle recovery
block delegated mutations. The account name and UID must remain stable
between images. Only a parsed, authorized request can reach the supervisor,
which uses the service's configured executable and arguments.

## Control socket v1

The existing socket at `/run/appliance/control.sock` authenticates each
connection with Linux `SO_PEERCRED`. Send one newline-terminated request
per connection. Replies begin with `OK ` or `ERR `. The legacy service
commands retain their wire format. Unknown versions, unknown operations and
malformed requests are denied before dispatch, including for UID 0.

| Request | Built-in permission | Optional policy grant | Successful reply |
| --- | --- | --- | --- |
| `v1 whoami` | UID 0, active login, or declared service | | `OK v1 UID NAME` |
| `v1 password` with binary payload | Active enrolled login with persistent storage | | `OK v1 accepted` |
| `v1 account status NAME` | Administrator or UID 0 | `account-status` with exact `account` | `OK v1 NAME ROLE STATE` |
| `v1 account lock NAME`, `v1 account unlock NAME` | Administrator or UID 0 | | `OK v1 NAME ROLE STATE` |
| `v1 poweroff` | Administrator or UID 0 | | `OK v1 accepted` |
| `status SERVICE` | Administrator or UID 0 | `service-status` with exact `service` | `OK SERVICE PID STATE` |
| `start SERVICE`, `stop SERVICE`, `restart SERVICE` | Administrator or UID 0. Only UID 0 can mutate `console`, `network`, and `@guest-exec` | `service-control` in custom mode with exact `action` and `service` | `OK accepted` or `OK already running` |
| `v1 journal SERVICE LEVEL SINCE LIMIT` | Administrator or UID 0 | `journal` with exact `service` | `OK v1 journal` followed by record lines |
| `v1 metrics system` | Administrator or UID 0 | `system-metrics` | `OK v1` with system metrics fields |
| `v1 metrics service SERVICE` | Administrator or UID 0 | `service-metrics` with exact `service` | `OK v1` with service metrics fields |
| `v1 lifecycle plan` | Administrator or UID 0 | `lifecycle-plan` | `OK v1 JSON` plan and revision |
| `v1 lifecycle apply REV` | Administrator or UID 0 | | `OK v1 JSON` apply report |
| `v1 lifecycle retry ID` | Administrator or UID 0 | | `OK v1 JSON` retry acknowledgement |
| `v1 update status` | Administrator or UID 0 | `update-status` | `OK v1 JSON` update status |
| `v1 update stage ID`, `v1 update arm`, `v1 update discard` | Administrator or UID 0 | | `OK v1 accepted` |

For the journal, `~` selects all services and requires the built-in
administrator or root permission. Use `-` for no minimum severity or no
starting timestamp. A timestamp is in Unix milliseconds. Metrics and journal
payload types are defined in `appliance_sdk::observe`. The password command
uses the exact header `v1 password\n`, two bytes giving the current and new
password lengths, then the two raw password byte strings in that order. The
SDK handles this binary framing and its replies.

Lifecycle apply expects the current 64-character lowercase hexadecimal
revision from the plan. Retry approves only the named first-boot job.
Update requests require installed-boot dispatch. A stage ID is 1 to 64
ASCII letters, digits, hyphens or underscores. Status reports the running
slot, trial and busy flags, slot metadata and the last asynchronous outcome.
An accepted mutation has queued work. Query status for the result.

## Upgrade an existing project

Rebuild with the updated backend. Legacy manifests and numeric service
identities are still accepted. A persisted `console` service from an
older image is normalized to authenticated login at startup. The first
upgrade requires explicit enrollment on the same persistent disk.

Credential records carry the declared name, UID, GID and role. Records
for removed or changed identities are discarded on boot. If replacing the
only enrolled administrator, keep it in the spec while enrolling a second
administrator, then remove the old account in a later image. Take care when
reusing numeric IDs because existing data retains its ownership. Old images
retain the login behavior of the backend that built them.
