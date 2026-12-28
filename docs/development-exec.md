# Run commands in a development guest

Start the project in one terminal.

```sh
appliance build
appliance run --provider qemu --dev-exec
```

For VirtualBox, use `appliance run --provider virtualbox --dev-exec` instead.
VirtualBox access boot options require xorriso.

From another terminal in the same project, run commands after guest boot.

```sh
appliance exec -- mkdir -p /data/test
appliance exec -- ls -la /data
appliance exec --timeout 5 -- id
```

The CLI selects the running instance through a private socket directory:
`.appliance/dev-exec/` for QEMU and `.appliance/virtualbox-access/` for VirtualBox.
The latter uses a temporary access-only boot ISO and serial sockets. The host
account running the VM controls these directories. Keep the project on a
trusted local filesystem. The boot flag starts
the guest broker after the data disk is mounted and migrations are ready.
Ordinary boots create neither the socket nor the broker.

The broker passes arguments directly to the executable. Commands run with
UID and GID 65532, a fixed PATH, no stdin and a working directory of
`/data/test`. The broker creates that directory on first use and preserves
its contents on the VM data disk. If it already exists, it must already
belong to the development UID and GID. The guest still applies normal file
permissions. Do not opt in on a guest where that UID has other privileges.

The client returns stdout, stderr and the exit status after completion.
The deadline is 30 seconds by default and accepts values from 1 to 60.
On expiry the broker kills the command's process group and returns 124.
The broker kills the command's process group after two seconds without
a client heartbeat, or as soon as a replacement request arrives. Guest
shutdown also cancels the active request. Commands that leave their
original process group can outlive this cleanup. Each output stream
and any regular file written by the command are limited to 64 KiB by
the guest process resource limit. Use this development channel for
short diagnostics and small fixture changes.

The broker supports one active exec client per project; a concurrent client
receives a busy error. Verify that a VM is stopped before removing stale
endpoints. A normal VirtualBox stop retires its temporary boot image and
access endpoints; ordinary boots disable both access serial ports.
