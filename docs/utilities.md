# Guest utilities

Appliance RS uses a configurable BusyBox command profile alongside Rust
userspace components. The final image contains only the selected applets and
declared application programs. Rust PID 1 initializes the system, starts and
supervises services, mounts storage and handles graceful shutdown.

## Inspect available commands

~~~sh
appliance commands
~~~

The standard and minimal profiles, explicit required commands and BusyBox
exclusions are documented in the [CLI guide](cli.md). Essential boot and
authentication applets cannot be removed if the selected system requires
them. The profile controls exposed command links; excluding a BusyBox applet
from the actual binary requires a compatible rebuilt BusyBox.

## Runtime tools

| Tool | Purpose |
| --- | --- |
| `appliance-access` | Account identity, access administration and password rotation |
| `appliance-observe` | Authorized service journal and system/service metrics |
| `appliance-net` | Guest network configuration and diagnostics |
| BusyBox shell and utilities | Selected file, process, archive and network diagnostics |

The guest SDK exposes typed service control, network settings, user identity,
journal and metrics. See [runtime SDK](runtime-sdk.md) and
[guest access](guest-access.md) for the available operations and permissions.

The kernel profiles and BusyBox configuration live under `config/`.
Use the recorded build manifest and release metadata for actual binary and
image sizes. Performance changes require measurements on a comparable
workload; additional multicall command suites and packet engines are not
bundled by default.
