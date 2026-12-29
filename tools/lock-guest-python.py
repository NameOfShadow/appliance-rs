#!/usr/bin/env python3
"""Freeze a prepared guest Python tree as the inline build declaration."""

import argparse
import hashlib
import json
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tree", type=Path, help="prepared guest root, inside the project")
    parser.add_argument("entrypoint", help="absolute installed path under /opt/appliance-python/app")
    parser.add_argument("--uid", type=int, required=True)
    parser.add_argument("--gid", type=int, required=True)
    args = parser.parse_args()
    if any(not 0 < value < 2**32 - 1 for value in (args.uid, args.gid)):
        parser.error("uid and gid must be non-root guest IDs")

    project = Path.cwd()
    tree = args.tree.resolve(strict=True)
    if not tree.is_dir() or not tree.is_relative_to(project) or tree == project:
        parser.error("tree must be a directory below the project root")
    files = {}
    for source in sorted(tree.rglob("*")):
        if source.is_symlink():
            parser.error(f"replace the symlink with a regular file: {source}")
        if source.is_dir():
            continue
        if not source.is_file():
            parser.error(f"expected a regular file: {source}")
        destination = "/" + source.relative_to(tree).as_posix()
        with source.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        files[destination] = (
            "{ source = " + json.dumps(source.relative_to(project).as_posix())
            + ", destination = " + json.dumps(destination) + f', sha256 = "{digest}" }}'
        )

    interpreter = files.pop("/opt/appliance-python/bin/python3", None)
    if interpreter is None or "/lib/ld-musl-x86_64.so.1" not in files:
        parser.error("tree requires both python3 and the musl loader")
    if args.entrypoint not in files or not args.entrypoint.startswith("/opt/appliance-python/app/"):
        parser.error("entrypoint must name a file under /opt/appliance-python/app/")
    print("[spec.guest_python]")
    print(f"uid = {args.uid}\ngid = {args.gid}")
    print(f"entrypoint = {json.dumps(args.entrypoint)}")
    print(f"interpreter = {interpreter}")
    print("files = [")
    for file in files.values():
        print(f"    {file},")
    print("]")


if __name__ == "__main__":
    main()
