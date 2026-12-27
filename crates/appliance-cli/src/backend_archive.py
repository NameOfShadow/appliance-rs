"""Deterministic backend packages and bounded extraction of regular files only."""
import gzip
import os
from pathlib import Path, PurePosixPath
import shutil
import sys
import tarfile
import tempfile

MAX_TOTAL = 256 * 1024 * 1024
MAX_FILE = 64 * 1024 * 1024
MAX_MEMBERS = 8192


def pack(source, destination):
    paths = sorted(source.rglob('*'))
    with destination.open('xb') as raw:
        with gzip.GzipFile(filename='', mode='wb', fileobj=raw, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode='w', format=tarfile.PAX_FORMAT) as archive:
                for path in paths:
                    if path.is_symlink() or not (path.is_dir() or path.is_file()):
                        raise ValueError(f'unsupported backend entry: {path}')
                    info = archive.gettarinfo(str(path), arcname=path.relative_to(source).as_posix())
                    info.uid = info.gid = info.mtime = 0
                    info.uname = info.gname = ''
                    info.mode = 0o755 if path.is_dir() or info.mode & 0o111 else 0o644
                    info.pax_headers = {}
                    if path.is_file():
                        with path.open('rb') as data:
                            archive.addfile(info, data)
                    else:
                        archive.addfile(info)


def unpack(source, destination):
    # Bound decompression before tar parsing, including extended tar metadata.
    with tempfile.TemporaryFile() as plain:
        with gzip.open(source, 'rb') as compressed:
            total = 0
            while chunk := compressed.read(65536):
                total += len(chunk)
                if total > MAX_TOTAL:
                    raise ValueError('backend archive exceeds decompressed size limit')
                plain.write(chunk)
        plain.seek(0)
        with tarfile.open(fileobj=plain, mode='r:') as archive:
            seen = set()
            total = 0
            for count, member in enumerate(archive, 1):
                if count > MAX_MEMBERS:
                    raise ValueError('too many backend entries')
                relative = PurePosixPath(member.name)
                if (relative.is_absolute() or '..' in relative.parts or '\\' in member.name
                        or len(member.name) > 1024):
                    raise ValueError('unsafe backend archive path')
                if not relative.parts and member.isdir():
                    continue
                if not relative.parts or relative in seen:
                    raise ValueError('duplicate or empty backend entry')
                seen.add(relative)
                target = destination.joinpath(*relative.parts)
                if member.isdir():
                    target.mkdir(parents=True, exist_ok=True)
                    target.chmod(0o755)
                elif member.isfile() and not member.issparse():
                    total += member.size
                    if member.size < 0 or member.size > MAX_FILE or total > MAX_TOTAL:
                        raise ValueError('backend file exceeds size limit')
                    target.parent.mkdir(parents=True, exist_ok=True)
                    with archive.extractfile(member) as data, target.open('xb') as output:
                        shutil.copyfileobj(data, output, length=65536)
                    target.chmod(0o755 if member.mode & 0o111 else 0o644)
                    os.utime(target, (0, 0))
                else:
                    raise ValueError('links, devices and sparse files are not allowed in backend archives')


if __name__ == '__main__':
    try:
        mode, src, dst = sys.argv[1:]
        if mode == 'pack':
            pack(Path(src), Path(dst))
        elif mode == 'unpack':
            unpack(Path(src), Path(dst))
        else:
            raise ValueError('expected pack or unpack')
    except (OSError, ValueError, tarfile.TarError) as error:
        raise SystemExit(f'backend archive: {error}')
