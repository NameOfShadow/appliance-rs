#!/usr/bin/env python3
"""Record release inputs and artifact hashes (also covered by SHA256SUMS)."""
import hashlib
import json
import os
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
assets = Path(sys.argv[1])
files = {}
for path in sorted(assets.iterdir()):
    with path.open("rb") as stream:
        files[path.name] = {"sha256": hashlib.file_digest(stream, "sha256").hexdigest(), "bytes": path.stat().st_size}
commit_file = ROOT / "SOURCE_COMMIT"
commit = commit_file.read_text().strip() if commit_file.is_file() else subprocess.check_output(
    ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
def tool_version(command):
    return subprocess.check_output([command, "--version"], stderr=subprocess.STDOUT, text=True).splitlines()[0]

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
(assets / "release.json").write_text(json.dumps(result, indent=2) + "\n")
