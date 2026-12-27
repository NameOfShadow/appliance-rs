#!/usr/bin/env python3
"""Reject mixed workspace versions and release tags before building."""
import argparse
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser()
parser.add_argument("--tag")
args = parser.parse_args()
version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
for crate in ["crates/appliance-cli", "crates/appliance-sdk"]:
    if tomllib.loads((ROOT / crate / "Cargo.toml").read_text())["package"]["version"] != version:
        raise SystemExit(f"workspace version mismatch: {crate}")
lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
locked = {p["name"]: p["version"] for p in lock["package"]}
if any(locked.get(name) != version for name in ["appliance-cli", "appliance-init", "appliance-sdk"]):
    raise SystemExit("workspace versions in Cargo.lock do not match Cargo.toml")
if args.tag and args.tag != f"v{version}":
    raise SystemExit(f"tag {args.tag!r} does not match v{version}")
print(version)
