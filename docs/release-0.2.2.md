# appliance-rs 0.2.2

Configure standard, minimal or custom guest command links and inspect them
with `appliance commands`. Require selected BusyBox applets to be absent
from the binary with busybox-exclude. Essential boot commands remain protected.

Builds validate boot and service executables, script interpreters and ELF
dependencies. Guest loader symlinks resolve inside the guest filesystem.
The CLI reuses verified ISO images when recorded inputs match and validates
the boot ISO inside exported OVA archives.

Local acceptance passed on Ubuntu with native host tools, a real dynamic
application in QEMU, extracted-cache corruption recovery and a rebuilt
BusyBox exclusion. ISO/OVA export and VirtualBox import were also validated.

The [CLI guide](https://github.com/NameOfShadow/appliance-rs/blob/v0.2.2/docs/cli.md)
documents setup, configuration and supported loader search. Custom loader
caches, inherited RPATH and runtime dlopen require application-specific checks.
After updating GRUB module data, remove .appliance/iso-inputs before building.

Existing projects retain their platform pins. Use the matching CLI or port
the application into a fresh 0.2.2 project.
