# Runtime integration workload

This example runs a successful once service followed by a worker with environment,
working directory, readiness and a persistent log. Its command can call PID 1
service control. It seeds /opt/platform/state on the data disk.

From this directory, build with an installed `appliance build` (or invoke the
root launcher by its path). The firewall kernel profile also enables Unix sockets.
Then, from the OS root:

```sh
python3 tools/check-qemu.py --project examples/runtime-check \
  --kernel dist/appliance-linux-7.3.11-firewall-bzImage
```

Requires QEMU and mke2fs. The check uses a fresh temporary raw disk, performs two
boots, checks service control, DHCP and persistence, and requests graceful poweroff.
Serial output is recorded in .appliance/qemu-check.log inside the example.

The workload also includes a service under UID/GID 65534, a loopback/thread/epoll
probe, a migration counted across boots, a deliberately never-ready service and
a service deliberately ignoring SIGTERM. Readiness timeout messages in this
example are expected. It is an integration workload, not a production template.
