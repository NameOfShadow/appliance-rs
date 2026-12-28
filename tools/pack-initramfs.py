#!/usr/bin/env python3
"""Write a deterministic newc initramfs, including the early /dev/console node."""
import gzip
import os
import stat
import sys
from pathlib import Path


def pad4(out: bytearray) -> None:
    out.extend(b"\0" * (-len(out) % 4))


def entry(out: bytearray, name: str, mode: int, data: bytes = b"", rdevmajor: int = 0, rdevminor: int = 0,
          uid: int = 0, gid: int = 0) -> None:
    encoded = name.encode() + b"\0"
    fields = (0, mode, uid, gid, 1, 0, len(data), 0, 0, rdevmajor, rdevminor, len(encoded), 0)
    out.extend(b"070701" + b"".join(f"{field:08x}".encode() for field in fields))
    out.extend(encoded)
    pad4(out)
    out.extend(data)
    pad4(out)


root = Path(sys.argv[1])
destination = Path(sys.argv[2])
owners = {}
ownership = root / "etc/appliance/ownership.conf"
if ownership.is_file():
    for line in ownership.read_text().splitlines():
        uid, gid, absolute = line.split(" ", maxsplit=2)
        path = Path(absolute)
        if (not path.is_absolute() or ".." in path.parts or absolute[1:] in owners
                or not absolute.startswith(("/opt/", "/srv/", "/var/lib/"))):
            raise SystemExit(f"invalid initramfs ownership path: {absolute}")
        ids = int(uid), int(gid)
        if not all(100 <= value <= 60000 for value in ids):
            raise SystemExit(f"invalid initramfs ownership IDs: {absolute}")
        owners[absolute[1:]] = ids

archive = bytearray()
entry(archive, ".", stat.S_IFDIR | 0o755)
for path in sorted(root.rglob("*"), key=lambda p: p.as_posix()):
    rel = path.relative_to(root).as_posix()
    metadata = path.lstat()
    if path.is_symlink():
        entry(archive, rel, stat.S_IFLNK | 0o777, os.readlink(path).encode())
    elif path.is_dir():
        entry(archive, rel, stat.S_IFDIR | 0o755)
    elif path.is_file():
        mode = stat.S_IMODE(metadata.st_mode)
        owned = owners.pop(rel, None)
        if owned is not None and mode & 0o7111:
            raise SystemExit(f"owned initramfs entry must be non-executable application data: {rel}")
        uid, gid = owned or (0, 0)
        entry(archive, rel, stat.S_IFREG | mode, path.read_bytes(), uid=uid, gid=gid)
    else:
        raise SystemExit(f"unsupported rootfs entry: {path}")
if owners:
    raise SystemExit(f"initramfs ownership entries must refer to regular files: {', '.join(owners)}")
entry(archive, "dev/console", stat.S_IFCHR | 0o600, rdevmajor=5, rdevminor=1)
entry(archive, "TRAILER!!!", 0)
destination.parent.mkdir(parents=True, exist_ok=True)
with destination.open("wb") as raw:
    with gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=9, mtime=0) as compressed:
        compressed.write(archive)
print(f"Packed {destination} ({len(archive)} bytes before gzip)")
