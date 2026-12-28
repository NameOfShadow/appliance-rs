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

An `after` dependency waits for a successful once service or a started
restart service. With `ready_file`, the application must create the file
after startup. PID 1 removes stale readiness files and rejects cycles and
unknown dependencies. Loss of readiness leaves already running dependents
alone. On timeout, PID 1 stops the unready service and applies its restart
policy. Zero disables the timeout. The `user` arguments are guest UID and GID.

Output goes to the console unless `log_file` redirects stdout and stderr.
Plan for disk usage because logs do not rotate automatically. Legacy
services.conf arguments cannot contain spaces or shell quoting. Environment
values support UTF-8 except NUL.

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
