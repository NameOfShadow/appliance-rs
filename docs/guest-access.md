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
