#!/usr/bin/env python3
"""Write a deterministic newc initramfs, including the early /dev/console node."""
import gzip
import os
import stat
import struct
import tarfile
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

def root_entries():
    yield ".", stat.S_IFDIR | 0o755, b"", 0, 0
    for path in sorted(root.rglob("*"), key=lambda p: p.as_posix()):
        rel = path.relative_to(root).as_posix()
        metadata = path.lstat()
        if path.is_symlink():
            yield rel, stat.S_IFLNK | 0o777, os.readlink(path).encode(), 0, 0
        elif path.is_dir():
            yield rel, stat.S_IFDIR | 0o755, b"", 0, 0
        elif path.is_file():
            mode = stat.S_IMODE(metadata.st_mode)
            owned = owners.pop(rel, None)
            if owned is not None and mode & 0o7111:
                raise SystemExit(f"owned initramfs entry must be non-executable application data: {rel}")
            uid, gid = owned or (0, 0)
            yield rel, stat.S_IFREG | mode, path.read_bytes(), uid, gid
        else:
            raise SystemExit(f"unsupported rootfs entry: {path}")
    if owners:
        raise SystemExit(f"initramfs ownership entries must refer to regular files: {', '.join(owners)}")


def pack_installed(schema: int) -> None:
    import io

    for directory in ("dev", "proc", "sys", "run", "data", "etc", "etc/appliance"):
        path = root / directory
        if not path.is_dir() or path.is_symlink():
            raise SystemExit(f"installed root requires a real directory at /{directory}")
    for reserved in (".appliance-system", "etc/appliance/boot-coordinator.json"):
        path = root / reserved
        if path.exists() or path.is_symlink():
            raise SystemExit(f"reserved installed boot path /{reserved}")
    init = root / "init"
    if init.is_symlink() or not init.is_file() or not os.access(init, os.X_OK):
        raise SystemExit("installed root requires an executable regular /init")
    migrations = root / "etc/appliance/migrations.conf"
    if migrations.is_symlink() or (
        migrations.exists()
        and any(line and not line.startswith("#") for line in map(str.strip, migrations.read_text().splitlines()))
    ):
        raise SystemExit("installed boot ABI 1 prohibits legacy migrations")
    temporary = destination.with_name(destination.name + ".new")
    with temporary.open("xb") as raw:
        try:
            raw.write(b"APPLSYS1" + struct.pack(">I", schema))
            with tarfile.open(fileobj=raw, mode="w|", format=tarfile.GNU_FORMAT) as tar:
                entries = root_entries()
                for name, mode, data, uid, gid in entries:
                    info = tarfile.TarInfo(name)
                    info.mode = stat.S_IMODE(mode)
                    info.uid, info.gid = uid, gid
                    if stat.S_ISDIR(mode):
                        info.type = tarfile.DIRTYPE
                    elif stat.S_ISLNK(mode):
                        info.type = tarfile.SYMTYPE
                        info.linkname = os.fsdecode(data)
                    else:
                        info.size = len(data)
                    tar.addfile(info, io.BytesIO(data) if info.isreg() else None)
                system = tarfile.TarInfo(".appliance-system")
                system.type = tarfile.DIRTYPE
                system.mode = 0o700
                tar.addfile(system)
        except BaseException:
            temporary.unlink()
            raise
    temporary.replace(destination)
    print(f"Packed installed system {destination}")


destination.parent.mkdir(parents=True, exist_ok=True)
if sys.argv[3:]:
    if len(sys.argv) != 5 or sys.argv[3] != "--installed-schema":
        raise SystemExit("Usage: pack-initramfs.py ROOT OUTPUT [--installed-schema SCHEMA]")
    schema = int(sys.argv[4])
    if not 0 <= schema < 2**32:
        raise SystemExit("installed data schema must be a u32")
    pack_installed(schema)
else:
    archive = bytearray()
    for name, mode, data, uid, gid in root_entries():
        entry(archive, name, mode, data, uid=uid, gid=gid)
    entry(archive, "dev/console", stat.S_IFCHR | 0o600, rdevmajor=5, rdevminor=1)
    entry(archive, "TRAILER!!!", 0)
    with destination.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=9, mtime=0) as compressed:
            compressed.write(archive)
    print(f"Packed {destination} ({len(archive)} bytes before gzip)")
