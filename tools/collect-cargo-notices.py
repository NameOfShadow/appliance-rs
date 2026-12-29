#!/usr/bin/env python3
"""Collect original notices for the release's musl Cargo dependency graphs."""

import json
import re
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-unknown-linux-musl"
ARTIFACTS = {"appliance-x86_64-linux-musl": "appliance-cli", "appliance-init": "appliance-init"}
NOTICE = re.compile(r"^(?:licen[cs]es?|notice|copyright|copying|unlicense)(?:[._-]|$)", re.I)


def collect(metadata, destination):
    packages = {pkg["id"]: pkg for pkg in metadata["packages"]}
    nodes = {node["id"]: node["deps"] for node in metadata["resolve"]["nodes"]}
    workspace = {packages[key]["name"]: key for key in metadata["workspace_members"]}
    inventory = {}
    for artifact, root in ARTIFACTS.items():
        pending = [workspace[root]]
        seen = set()
        entries = []
        while pending:
            key = pending.pop()
            if key in seen:
                continue
            seen.add(key)
            pkg = packages[key]
            if any("proc-macro" in target["kind"] for target in pkg["targets"]):
                continue
            pending.extend(dep["pkg"] for dep in nodes[key]
                           if any(kind["kind"] is None for kind in dep["dep_kinds"]))
            if key in metadata["workspace_members"]:
                continue
            if not (pkg["source"] or "").startswith("registry+"):
                raise ValueError(f"unexpected dependency source for {pkg['name']}")
            entries.append(copy_notices(pkg, destination / artifact))
        inventory[artifact] = sorted(entries, key=lambda entry: (entry["name"], entry["version"]))
    (destination / "inventory.json").write_text(
        json.dumps({"target": TARGET, "artifacts": inventory}, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )


def copy_notices(pkg, destination):
    root = Path(pkg["manifest_path"]).parent
    declared = pkg["license_file"]
    paths = {path.relative_to(root) for path in root.rglob("*") if path.is_file()
             and (NOTICE.match(path.name) or any(
                 part.lower() == "licenses" for part in path.relative_to(root).parts[:-1]))}
    unresolved = []
    if declared:
        paths.add(Path(declared))
    if not pkg["license"] and not declared:
        unresolved.append("Cargo metadata declares no license")
    if pkg["license"] and (" OR " in pkg["license"] or "/" in pkg["license"]):
        unresolved.append("Alternative license terms require selection")
    files = []
    for relative in sorted(paths):
        source = root / relative
        if not source.resolve().is_relative_to(root.resolve()) or not source.is_file():
            unresolved.append(f"Notice unavailable within package source: {relative.name}")
            continue
        target = destination / f"{pkg['name']}-{pkg['version']}" / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        files.append(relative.as_posix())
    if not files:
        unresolved.append("No original license or notice file found")
    return {key: pkg[key] for key in ("name", "version", "source", "license")} | {
        "files": files, "unresolved": unresolved,
    }


def main():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET],
        cwd=ROOT,
    ))
    destination = ROOT / "licenses/generated/cargo"
    destination.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix=".cargo-notices-", dir=destination.parent) as temp:
        staged = Path(temp) / "cargo"
        staged.mkdir()
        collect(metadata, staged)
        if destination.exists():
            shutil.rmtree(destination)
        staged.rename(destination)
    print("Collected Cargo notices and recorded unresolved items")


if __name__ == "__main__":
    main()
