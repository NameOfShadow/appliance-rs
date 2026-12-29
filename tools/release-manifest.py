#!/usr/bin/env python3
"""Record and verify the exact public release asset set."""
import argparse
import hashlib
import json
import os
import stat
import subprocess
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAYLOADS = (
    "LICENSE",
    "THIRD_PARTY.md",
    "appliance-rs-sources.tar.gz",
    "appliance-x86_64-linux-musl.tar.gz",
    "backend.sha256",
    "backend.tar.gz",
)
MANIFEST = "release.json"
SUMS = "SHA256SUMS"


def require_files(directory, expected):
    entries = {path.name: path for path in directory.iterdir()}
    missing = set(expected) - entries.keys()
    extra = entries.keys() - set(expected)
    if missing or extra:
        raise ValueError(f"Unexpected release asset set (missing: {sorted(missing)}, extra: {sorted(extra)})")
    for path in entries.values():
        info = path.lstat()
        if not stat.S_ISREG(info.st_mode) or info.st_size == 0:
            raise ValueError(f"Release asset must be a nonempty regular file: {path.name}")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def payloads(directory):
    files = {name: {"sha256": digest(directory / name), "bytes": (directory / name).stat().st_size}
             for name in PAYLOADS}
    if (directory / "backend.sha256").read_text().strip() != files["backend.tar.gz"]["sha256"]:
        raise ValueError("Backend checksum does not match backend.tar.gz")
    return files


def checksum_text(directory, files):
    hashes = {name: entry["sha256"] for name, entry in files.items()}
    hashes[MANIFEST] = digest(directory / MANIFEST)
    return "".join(f"{value}  ./{name}\n" for name, value in sorted(hashes.items()))


def tool_version(command):
    return subprocess.check_output([command, "--version"], stderr=subprocess.STDOUT, text=True).splitlines()[0]


def write_manifest(directory):
    require_files(directory, PAYLOADS)
    files = payloads(directory)
    commit_file = ROOT / "SOURCE_COMMIT"
    commit = commit_file.read_text().strip() if commit_file.is_file() else subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    kernel_compiler = "gcc" if os.environ.get("APPLIANCE_KERNEL_LLVM", "1") == "0" else "clang"
    result = {
        "version": tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"],
        "repository": "https://github.com/NameOfShadow/appliance-rs",
        "commit": commit,
        "source_date_epoch": int(os.environ["SOURCE_DATE_EPOCH"]),
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "kernel_compiler": tool_version(kernel_compiler),
        "busybox_compiler": tool_version(os.environ.get("BUSYBOX_CC", "x86_64-unknown-linux-musl-gcc")),
        "host_tools": {tool: tool_version(tool) for tool in ["make", "grub-mkrescue", "xorriso"]},
        "upstream": json.loads((ROOT / "config/sources.json").read_text()),
        "artifacts": files,
    }
    (directory / MANIFEST).write_text(json.dumps(result, indent=2) + "\n")
    (directory / SUMS).write_text(checksum_text(directory, files))


def verify(directory, version, commit):
    require_files(directory, (*PAYLOADS, MANIFEST, SUMS))
    manifest = json.loads((directory / MANIFEST).read_text())
    if manifest.get("version") != version or manifest.get("commit") != commit:
        raise ValueError("Release manifest does not match the tag version and checked-out commit")
    files = payloads(directory)
    if manifest.get("artifacts") != files:
        raise ValueError("Release manifest does not match the exact payloads")
    if (directory / SUMS).read_text() != checksum_text(directory, files):
        raise ValueError("SHA256SUMS does not match the exact release assets")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assets", type=Path)
    parser.add_argument("--verify", nargs=2, metavar=("VERSION", "COMMIT"))
    args = parser.parse_args()
    try:
        if args.verify:
            verify(args.assets, *args.verify)
        else:
            write_manifest(args.assets)
    except (OSError, ValueError) as error:
        raise SystemExit(f"Release assets: {error}") from error


if __name__ == "__main__":
    main()
