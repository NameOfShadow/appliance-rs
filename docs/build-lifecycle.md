# Build lifecycle

Run `appliance build` from the project or a child directory. Existing
`format = 1` projects keep their Rust builder and string settings. To opt in
to the format-2 schema, use TOML integers for `memory`, `cpus`, and
`adapters`, and arrays of individual names for `binaries`,
`busybox-applets`, `busybox-exclude`, and `required-commands`.
Other existing settings keep their names and string types. The parser
rejects unknown keys, duplicate declarations, and incompatible versions.

Use the optional top-level `runtime-permissions` string in format 2 to
select a project-local JSON policy for scoped guest read access and
mutation permissions. See the
[guest access policy example](guest-access.md#delegate-read-access).

## Host commands

Add optional step arrays to format 2.

```toml
[[pre_build]]
id = "generate"
command = ["./scripts/generate-assets"]
timeout = 30

[[pre_build]]
id = "check"
after = ["generate"]
command = ["./scripts/check-assets"]
timeout = 15

[[post_build]]
id = "smoke"
command = ["/bin/sh", "-ec", 'test -s "$APPLIANCE_IMAGE_ISO"']
timeout = 15
```

The CLI runs steps in listed order on every build, including when the ISO
cache hits. `after` can name distinct earlier steps in the same phase.
Commands receive their argument vector directly. Each timeout is in seconds
and must be between 1 and 3600. The CLI logs step IDs, streams command output,
and fails the build on a launch error, timeout, or nonzero exit. Ordinary
child processes in the step's process group are stopped when the step ends.

Pre-build commands default to the project directory. Post-build commands
default to the per-build staging directory. Set `cwd` to an existing
relative subdirectory of the applicable scope. Each command receives
`PATH`, `LC_ALL=C`, `APPLIANCE_PROJECT_DIR`, and `APPLIANCE_BUILD_DIR`.
Post-build steps also receive `APPLIANCE_IMAGE_ISO` and
`APPLIANCE_POST_OUTPUT_DIR`. Save reports and signatures in the latter
directory to publish them under `.appliance/post-build/`.

Hooks and spec generators execute trusted project code with the CLI user's
host permissions. The working directory and environment control context.
Use synchronous, repeatable steps. Keep credentials and arbitrary user
input out of manifests, arguments, generated specs, and build artifacts.

The CLI stages the ISO and output metadata privately, verifies the boot
entry, and verifies the ISO and initramfs digests again after post-build
steps. OVA export, when requested, uses the verified staged ISO. Failed
hooks leave an existing image and its metadata in place. Successful
publication exposes complete artifact files. If the builder crashes,
inspect `.appliance/build.lock` and its private `.build-*` staging directory
before removing the stale lock.

## Select a system spec provider

Choose one provider. Continue with `sdk = "rust"` and the existing Rust
`build-spec`, or remove `sdk`, `builder`, and `binaries` and add a format-2
`[spec]` or `[python]` section. The CLI rejects provider collisions. Both
declarative providers compile a host adapter that calls the backend's
`appliance_sdk::build::run`. They use the SDK's validation, target discovery,
and root filesystem writer. Declarative network settings become guest
configuration files.

```toml
[spec]
version = 1
persistent = ["/opt/edge/state"]

[[spec.network]]
name = "eth0"
mode = "dhcp"
default_route = true

[[spec.files]]
source = "build:site.toml"
destination = "/opt/edge/site.toml"
mode = 0o644

[[spec.commands]]
name = "worker"
cargo = "worker"

[[spec.services]]
name = "worker"
program = "/usr/bin/worker"
policy = "restart"
user = { uid = 65534, gid = 65534 }
```

Asset sources are project-relative, or relative to the build stage with the
`build:` prefix. A prebuilt command selects `source` instead of `cargo`.
Files and prebuilt commands accept optional `sha256` pins. File ownership
can be declared with `owner = { uid = ..., gid = ... }` using a declared
guest identity. Static network interfaces use `mode = "static"`, a CIDR
`address`, and optional `gateway` and `dns`. Services support arguments,
dependencies, environment, working directory, logs, readiness and health
checks, restart controls, and user/group IDs. The spec also supports
`storage`, `identity`, and the SDK's existing application `migrations`.
Field names and types correspond to the dataclasses in
[`python/appliance_build.py`](../python/appliance_build.py).

### Python provider

Copy `python/appliance_build.py` next to the generator in the project.

```toml
[python]
script = "system.py"
timeout = 30
```

```python
from appliance_build import BuildSpec, DHCP

BuildSpec(network=[DHCP("eth0", default_route=True)]).emit()
```

The generator emits one JSON object on stdout and can log to stderr. It
runs once during pre-build preparation. The CLI validates the output and
uses the resulting spec for both target selection and assembly. Selecting
the Python provider adds no Python component to the guest.

### Guest Python packaging

Set `[spec.guest_python]` in an inline spec, or pass a `GuestPython`
to the host provider's `BuildSpec`. Both forms package a pinned, prepared
x86_64 Linux musl CPython tree. The `guest-python` restart service runs in
the foreground under the specified nonzero UID and GID.

The declaration requires `interpreter`, `files`, `entrypoint`, `uid`
and `gid`. Each interpreter or file record has `source`, `destination`
and `sha256`. Sources are project-relative or use the existing `build:`
prefix. Install the interpreter at `/opt/appliance-python/bin/python3`,
the ELF loader at `/lib/ld-musl-x86_64.so.1`, and the application entrypoint
under `/opt/appliance-python/app`. The remaining inventory goes under
`/opt/appliance-python`, with optional pinned shared libraries directly under `/lib`. Put the standard
library and site-packages under the interpreter's normal layout relative to
that prefix. Use regular files, including an explicit copy wherever a
runtime package distributes a loader symlink. Bundle third-party notices
with the other files.

The CLI checks every staged file against its SHA-256 pin and checks the
interpreter, loader and native libraries with ELF metadata and `readelf`.
Place dependencies beside the consumer with a suitable embedded runpath or
in a declared loader search location. Dynamic imports and library behavior
still need a guest smoke test. The guest starts directly from the bundled
files with bytecode writes and user site-packages disabled. Package
resolution and wheel installation happen during bundle preparation.

See the [guest Python example](../examples/guest-python/README.md) for the
inventory generator and example applications.

## Guest lifecycle declarations

Format 2 can opt in to guest jobs and reconciliation. The build validates
references after the root filesystem hook and packs the normalized
declarations into `/usr/lib/appliance/guest-lifecycle.json`, a root-owned
image file with mode `0444` and a versioned schema. The build also publishes
`.appliance/guest-lifecycle.toml` for inspection. Images without lifecycle
declarations use the existing startup path.

```toml
[spec.storage]
required = true
devices = ["/dev/vda", "/dev/sda"]

[[spec.commands]]
name = "seed"
source = "guest/seed.sh"

[[spec.services]]
name = "seed"
program = "/usr/bin/seed"
policy = "once"

[first_boot]
version = 1
jobs = [{ id = "seed-state", service = "seed", timeout = 20 }]

[reconcile]
version = 1
resources = [
  { id = "frontend-network", kind = "network", name = "eth0" },
  { id = "data-volume", kind = "storage", name = "data" },
]
```

Name an interface declared by the system spec or legacy rootfs hook. IDs
are stable and unique within each phase. A first-boot service must have
policy `once`, a packaged executable under `/bin`, `/usr/bin` or
`/usr/lib/appliance`, and no service readiness, health or log-file
options. Dependencies between jobs must point to jobs earlier in the list.
An application service can depend on a first-boot service with `after`.
The guest runs jobs with their declared environment, working directory
and optional UID/GID. Package the job and its dependencies at build time.

### First boot and recovery

Jobs run in order after the guest mounts persistent storage, initializes
access, completes requested enrollment and passes its migration checks.
A job has 1–60 seconds to exit, including a default of 30 seconds. A shorter
service startup timeout also applies. There can be up to 16 jobs and their
declared timeouts can total up to 120 seconds. PID 1 terminates the job's
process group when the deadline expires or the program exits. Job programs
should run synchronously in that group and flush application state before
returning success.

PID 1 records the attempt before executing the job. A clean exit and process
group cleanup allow it to publish success under the stable ID in
`/data/.appliance-lifecycle/`. It skips successful IDs on later boots and
rejects reuse of an ID for a different service. Give deliberately new job work
a new ID. If the guest loses power during a job, or the job fails, the
attempt remains uncertain. Set `retry_safe = true` only for a job designed
to repeat safely after partial effects. A declared safe retry may run on
the next boot. For other jobs, inspect and recover the application's state
before authorizing a retry with `v1 lifecycle retry <id>` on the guest
control socket, then reboot. The reply acknowledges that the approval was
recorded. The retry remains pending until boot can start the job.

An unavailable data volume, an uncertain attempt or another job failure
keeps lifecycle readiness false. PID 1 keeps management services available
when their prerequisites allow and holds back the application services.
The signed update health gate can use this readiness result.

### Desired state and reconciliation

Reconciliation is explicit and scoped to declared resources. Each resource
may supply a `desired` value.

| Kind | Name | Desired values |
| --- | --- | --- |
| `network` | Assembled interface | `baked` (default) compares the saved guest configuration with the image. Drift requires operator recovery because a live reload can interrupt access. |
| `storage` | `data` | `mounted` (default) checks the configured guest data volume. Mounting is part of guest startup. |
| `service` | Assembled restart service | `enabled` (default), or `disabled`. Apply requests the corresponding supervisor state for this boot. The normal service status reports whether it has converged. Management services and their prerequisites are protected. |
| `identity` | Assembled guest account | `present` (default), `locked` or `unlocked`. Credential changes require enrollment and persistent storage. Administrator credentials are protected from lifecycle locking. |

Up to 32 resources can be declared. The guest control socket at
`/run/appliance/control.sock` accepts these version-1 requests from an
authorized peer.

```text
v1 lifecycle plan
v1 lifecycle apply <revision>
v1 lifecycle retry <job-id>
```

Each request is one newline-terminated line. Successful replies are
`OK v1 ` followed by compact JSON and a newline. A plan returns
`revision` and `entries`. Each entry includes `id`, `kind`, `name`,
`desired` and an `observed` object containing `status` and `detail`.
Plans read the guest state without applying changes. Apply requires the
current revision from the same boot. It returns `revision` and `entries`
with `id`, `outcome` and `detail` per resource. Inspect every outcome.
`accepted` indicates a credential change was saved or the supervisor
accepted a request. `satisfied`, `blocked`, `changed` and `failed`
describe resources that received no accepted mutation. A failed
or blocked resource can coexist with successful work on another.
Generate another plan after applying or when a revision becomes stale.
