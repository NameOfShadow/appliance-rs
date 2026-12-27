#!/usr/bin/env python3
"""Collect notices from the actual Rust toolchain and pinned musl source."""
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
destination = ROOT / "licenses/generated"
destination.mkdir(parents=True, exist_ok=True)
musl = ROOT / "build/musl-1.2.5/COPYRIGHT"
if not musl.is_file():
    raise SystemExit("musl COPYRIGHT missing; run tools/fetch-sources.py first")
shutil.copy2(musl, destination / "musl-COPYRIGHT")
sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
docs = sysroot / "share/doc/rust"
copyright_file = docs / "COPYRIGHT-library.html"
if not copyright_file.is_file():
    copyright_file = docs / "COPYRIGHT.html"
if not copyright_file.is_file():
    raise SystemExit("Rust notices missing; install the pinned rust-docs component")
rust = destination / "rust"
rust.mkdir(exist_ok=True)
shutil.copy2(copyright_file, rust / copyright_file.name)
shutil.copytree(docs / "licenses", rust / "licenses", dirs_exist_ok=True)
print("Collected Rust and musl notices")
