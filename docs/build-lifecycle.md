# Build lifecycle

Run `appliance build` from the project or a child directory. Existing
`format = 1` projects keep their Rust builder and string settings. To opt in
to the format-2 schema, use TOML integers for `memory`, `cpus`, and
`adapters`, and arrays of individual names for `binaries`,
`busybox-applets`, `busybox-exclude`, and `required-commands`.
Other existing settings keep their names and string types. The parser
rejects unknown keys, duplicate declarations, and incompatible versions.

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

A guest Python program can explicitly package a target-compatible
interpreter as a pinned prebuilt command and declare its pinned standard
library, dependencies, and application files as guest assets. Package and
test this bundle for Linux x86_64 before building the image. Point a restart
service at the interpreter, pass the application entry point as an argument,
and configure the interpreter's library paths for the installed layout.
Package assembly uses the declared files and performs no guest package
installation. Native extension compatibility and dependency resolution are
responsibilities of the bundle producer.

## Guest lifecycle declarations

```toml
[first_boot]
version = 1
jobs = [{ id = "seed-state", service = "seed" }]

[reconcile]
version = 1
resources = [{ id = "frontend-network", kind = "network", name = "eth0" }]
```

Job and resource IDs are stable and unique within each phase. Reconcile
resource kinds are `network`, `service`, `storage`, and `identity`.
The host validates the declaration schema and writes
`.appliance/guest-lifecycle.toml` for later integration. The declarations
have no execution semantics in the current guest runtime.
