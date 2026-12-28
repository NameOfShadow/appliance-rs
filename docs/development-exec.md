# Run commands in a development guest

Start the project in one terminal.

```sh
appliance build
appliance run --provider qemu --dev-exec
```

From another terminal in the same project, run commands after guest boot.

```sh
appliance exec -- mkdir -p /data/test
appliance exec -- ls -la /data
appliance exec --timeout 5 -- id
```

The project selects the running QEMU instance through its socket under
`.appliance/dev-exec/`. This directory grants access to the host account
running the VM. Keep the project on a trusted local filesystem. QEMU
connects the socket to a dedicated guest serial port. The boot flag starts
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

QEMU supports one active exec client per project. A concurrent client
receives a busy error. If QEMU is interrupted and leaves an endpoint
directory, verify that the VM is stopped before removing the stale
socket and directory.
