# Runtime SDK

Use the SDK from a Rust system spec to declare guest configuration and from
guest code to interact with the running appliance. To declare Cargo targets
and prebuilt executables, see the [CLI project guide](cli.md#add-a-rust-tool-and-a-startup-service).

## Service supervision

```rust
use appliance_sdk::prelude::*;

let app = ApplianceSpec::new("example")
    .source_root(env!("CARGO_MANIFEST_DIR"))
    .persistent_directory("/opt/example/state")
    .service(ServiceSpec::once("prepare", "/usr/bin/prepare"))
    .service(ServiceSpec::restart("worker", "/usr/bin/worker")
        .after("prepare")
        .env("MESSAGE", "value with spaces")
        .working_directory("/srv")
        .ready_file("/run/worker.ready")
        .log_file("/var/log/worker.log")
        .restart_delay(2)
        .readiness_timeout(30)
        .user(65534, 65534));
```

The build validates the dependency graph. Unknown services, duplicate edges
and cycles fail the build. At boot, PID 1 admits up to eight new services
per pass. It also limits concurrent startup waits to eight. A service with
an unlimited startup wait releases its admission slot after 30 seconds.
Its dependents continue waiting for readiness or successful completion.

A one-shot service releases its dependents after a successful exit. Set
`.startup_timeout(seconds)` to bound its execution. A long-running service
starts in `Starting` and becomes `Ready` when its optional readiness marker
appears. `.readiness_timeout(seconds)` bounds the initial wait. Use
`.health_file(path, grace_seconds)` for a separate ongoing liveness marker.
A missing health marker puts a ready service in `Unhealthy`, where it
blocks new dependents and restarts if the grace period expires. Loss of
readiness also blocks new dependents. Already-running dependents continue.

Restarts use exponential backoff from `.restart_delay(seconds)` up to
`.max_restart_delay(seconds)`. By default, eight consecutive failures
leave a service failed until an administrator starts it again. Thirty
continuous seconds of healthy operation reset the failure count.
Shutdown stops dependency layers in reverse order. Each layer gets a
grace period within a ten-second shutdown budget, followed by SIGKILL
for services that remain. Keep processes in the service's process group
for supervised shutdown.

Noninteractive services receive closed standard input. Their stdout and
stderr go to the system journal. An explicit `log_file` also receives both
streams for compatibility. This file uses ordinary Unix permissions and is
truncated when it reaches one MiB. A root-opened
log or marker path needs root-owned, non-writable ancestors. Numeric user
and group credentials and legacy service configuration remain supported.

## Journal and metrics

```sh
appliance-observe journal --service worker --severity warn --since 1770000000000 --limit 10
appliance-observe metrics system
appliance-observe metrics service worker
```

Root and enrolled administrators can query observability through the same
peer-authorized control socket. Interactive console input and exec request
payloads stay outside service output capture. Service output records identify
stdout or stderr. The journal uses Unix milliseconds, with severity ordered
from `info` through `warn` to `error`. A query returns the most recent matching
records in arrival order. It can return up to 32 records. Oversized
lines and high-volume output are bounded.

The journal keeps three 256 KiB segments in a private directory under
`/var/log`. If that directory is unavailable, it tries `/run` and can fall
back to recent records in memory. File-backed history survives reboot when
the appliance has persistent `/var` storage. Rotation discards the oldest
segment.

`appliance_sdk::observe` returns typed journal records and metric snapshots.
System counters cover uptime, aggregate CPU ticks, memory, mounted data
disk capacity, and aggregate network bytes. Service snapshots include
lifecycle phase, the main PID, its uptime, CPU ticks, resident memory and
the boot-local restart count. Unsupported or unavailable counters are
optional. Process measurements cover the main process. CPU and network
rates can be calculated from two samples without running a separate
collector.

## Local control

The SDK uses a root-owned Unix socket with kernel peer authorization.
Enrolled administrators can control application services. See the
[guest access guide](guest-access.md) for account and access operations.

```rust
let status = appliance_sdk::control::service_request("status", "worker")?;
appliance_sdk::control::service_request("restart", "worker")?;
```

Supported operations are status, start, stop and restart. An accepted request
can still be in progress. Check status or application readiness separately.
Stop and restart send SIGTERM followed by SIGKILL after five seconds.
BusyBox poweroff and reboot normally ask PID 1 to stop services and sync.
The force flag bypasses graceful shutdown.

`control::network_config()` reads typed settings. `control::apply_network(&config)`
saves them and requests a network restart. If application fails the new
configuration may already be on disk.

## Guest lifecycle and signed updates

Use `control::ControlClient` from an authorized guest process. It sends
versioned requests to the same local control socket. The guest checks the
caller's identity and permissions for each operation.

Preview the declared resources, then apply the revision you reviewed. If
the server rejects a stale revision, request a fresh plan. Inspect each
apply entry for blocked or failed resources.

```rust
use appliance_sdk::control::ControlClient;

let client = ControlClient::new();
let plan = client.lifecycle_plan()?;
for entry in &plan.entries {
    println!("{}: {:?} ({})", entry.id, entry.observed.status, entry.observed.detail);
}

// After reviewing the plan and confirming the change.
let report = client.lifecycle_apply(&plan.revision)?;
for entry in report.entries {
    println!("{}: {:?} ({})", entry.id, entry.outcome, entry.detail);
}
```

`client.lifecycle_retry("seed-db")?` approves retrying that declared
first-boot job on the next boot.

On an installed appliance, submit a bundle already deposited in the local
update inbox:

```rust
client.update_stage("release_12")?;
// In a later poll.
let status = client.update_status()?;
if !status.busy {
    if let Some(last) = status.last {
        println!("{:?}: {:?}", last.action, last.outcome.error);
    }
}
```

`update_arm()` and `update_discard()` use the same worker. A successful
submission acknowledges admission. Wait for `busy` to clear and confirm
that `last` reports the operation you submitted with an empty
`outcome.error` before proceeding. After a successful arm, reboot to
start the trial. A transport error can leave admission uncertain. Read
status before resubmitting. See [signed updates](signed-updates.md#runtime-commands)
for the inbox layout and installed-boot workflow.

## Persistent storage and migrations

`persistent_directory` seeds a directory from the image once, then bind
mounts its persistent copy on each boot. With a data disk, /var, /srv,
/home and /root already persist. Images leave existing data intact.

```rust
.migration(MigrationSpec::new("state-v2", "/usr/bin/my-app")
    .arg("migrate-v2")
    .timeout(60))
```

Migrations require a data disk. Steps run in order after mounting storage
and before services start. A synced marker in `/data/appliance-migrations`
records success. An error or timeout prevents application services from
starting and leaves the rescue console available if enabled.

Power loss before marker creation can repeat a step. Use idempotent steps,
append a new step for each schema change and plan backups and reverse
migrations. There is no automatic data rollback. Persistent network.conf,
services.conf and service-options.conf override image defaults. Compare them
with `/usr/lib/appliance/defaults` and migrate explicitly. Write through
existing bind-mounted files instead of renaming over mount points.

## File transfer

On Linux x86_64, `send_file_chunk` uses sendfile to avoid a user-space
payload buffer. It updates the explicit offset, handles short transfers
and returns WouldBlock without a hidden buffered fallback.

```rust
let sent = appliance_sdk::zerocopy::send_file_chunk(
    &file, &socket, &mut offset, 1024 * 1024,
)?;
```

Run `cargo run --release -p appliance-sdk --example zerocopy-bench` for a
payload-checked comparison against buffered local file-to-socket I/O.
This measures neither NIC throughput nor firewall performance. The optional
zerocopy.config supplies prerequisites only. AF_XDP and UMEM require a
packet engine, frame ownership, driver tests and successful zero-copy binding.
BPF or a virtual NIC alone cannot demonstrate driver support.


## Python runtime client

Bundle [appliance_runtime.py](../python/appliance_runtime.py) with your
guest application or use it from Python already running inside the appliance.
The client uses the same `/run/appliance/control.sock` as the Rust SDK. The
server evaluates the caller's Unix credentials and existing runtime
permissions. Give each non-root caller only the grants required for its
operations.

```python
from appliance_runtime import ControlClient, ServiceAction

control = ControlClient()
print(control.status("guest-python").state)
print(control.service_metrics("guest-python"))
control.control(ServiceAction.RESTART, "guest-python")
```

A control admission acknowledges the request. Poll status or metrics to
observe the resulting state. Transport errors propagate as `OSError`.
Server rejections and malformed replies raise `ControlError`.

### Lifecycle and installed updates

Use `lifecycle_plan()` to inspect desired and observed resources. Apply the
returned revision with `lifecycle_apply(plan.revision)` and inspect each
entry's outcome, which can include an accepted asynchronous transition.
`lifecycle_retry(job_id)` records approval to retry a failed first-boot job on
the next boot.

```python
plan = control.lifecycle_plan()
for entry in plan.entries:
    print(entry.id, entry.observed.status.value, entry.observed.detail)

# After reviewing the plan and deciding to apply it:
report = control.lifecycle_apply(plan.revision)
for entry in report.entries:
    print(entry.id, entry.outcome.value, entry.detail)
```

On an installed A/B guest, use `update_status()` to inspect the running slot,
trial state, worker state, and last outcome. Put the signed bundle in the
[update inbox](signed-updates.md) before calling `update_stage(bundle_id)`.
`update_stage()`, `update_arm()`, and `update_discard()` return
`UpdateAccepted` once the worker admits the request. Coordinate mutations among
callers because status describes the most recent operation and carries no
request ID. Poll until `busy` is false, match `last.action` to the submitted
operation, and inspect `last.outcome.error`. Before rebooting after an arm,
also confirm the pending slot phase is `UpdatePhase.ARMED`.

Lifecycle and update operations require the existing
[server permissions](guest-access.md). Invalid arguments raise `ValueError`
before socket access. A server rejection raises `ControlRejected` and an
invalid lifecycle or update reply raises `InvalidControlReply`. Both extend
`ControlError`. The client bounds the reply to 48 KiB and uses a two-second
default deadline per exchange. A transport failure can leave admission
uncertain. Inspect guest state before retrying a mutation.
