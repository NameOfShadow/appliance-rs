#!/usr/bin/env python3
"""Download checksum-pinned upstream sources into build/ (no Git changes)."""
import argparse
import hashlib
import json
import subprocess
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    build = ROOT / "build"
    build.mkdir(exist_ok=True)
    sources = json.loads((ROOT / "config/sources.json").read_text())
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", choices=[item["directory"] for item in sources])
    args = parser.parse_args()
    for source in sources:
        if args.directory and source["directory"] != args.directory:
            continue
        archive = build / source["archive"]
        if not archive.is_file():
            partial = archive.with_suffix(archive.suffix + ".part")
            subprocess.run([
                "curl", "--fail", "--location", "--proto", "=https",
                "--proto-redir", "=https", "--retry", "3", "--connect-timeout", "15",
                "--max-time", "600", "--output", str(partial), source["url"],
            ], check=True)
            if sha256(partial) != source["sha256"]:
                partial.unlink()
                raise SystemExit(f"checksum mismatch: {source['archive']}")
            partial.rename(archive)
        if sha256(archive) != source["sha256"]:
            raise SystemExit(f"checksum mismatch: {archive}")
        destination = build / source["directory"]
        if not destination.exists():
            # Only checksum-verified upstream archives are passed to tar.
            subprocess.run(["tar", "-xf", str(archive), "-C", str(build)], check=True)
        # A release must ship sources matching its binaries even when build/
        # already exists locally. Generated files may be added by make, but
        # original upstream source files must remain unchanged.
        with tarfile.open(archive, "r|*") as upstream:
            for entry in upstream:
                if not entry.isfile():
                    continue
                local = build / entry.name
                with upstream.extractfile(entry) as stream:
                    expected = hashlib.file_digest(stream, "sha256").hexdigest()
                if not local.is_file() or sha256(local) != expected:
                    raise SystemExit(f"modified upstream source: {local}; move the source tree aside and retry")
        print(f"Verified {archive.name}")


if __name__ == "__main__":
    main()
