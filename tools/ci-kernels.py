#!/usr/bin/env python3
"""Build and validate the run-scoped kernel inputs to a GitHub CI release."""
import argparse
import hashlib
import json
import os
import shutil
import stat
import subprocess
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROFILES = ("minimal", "network", "firewall", "storage")
LINUX = "linux-7.3.11"


def output(*command):
    return subprocess.check_output(command, cwd=ROOT, text=True, stderr=subprocess.STDOUT).strip()


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def common_inputs():
    commit = output("git", "rev-parse", "HEAD")
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("GITHUB_SHA") != commit:
        raise ValueError("CI kernel inputs require the exact GitHub Actions checkout")
    if os.environ.get("APPLIANCE_KERNEL_LLVM") != "0":
        raise ValueError("CI kernels require the GCC build toolchain")
    epoch = int(output("git", "log", "-1", "--format=%ct"))
    if int(os.environ.get("SOURCE_DATE_EPOCH", epoch)) != epoch:
        raise ValueError("CI kernel build epoch must match the checkout")
    upstream = json.loads((ROOT / "config/sources.json").read_text())
    return {
        "commit": commit,
        "repository": os.environ["GITHUB_REPOSITORY"],
        "run_id": os.environ["GITHUB_RUN_ID"],
        "event": os.environ["GITHUB_EVENT_NAME"],
        "ref": os.environ["GITHUB_REF"],
        "version": output("python3", "tools/check-version.py"),
        "source_date_epoch": epoch,
        "source": next(item for item in upstream if item["directory"] == LINUX),
        "toolchain": {tool: output(tool, "--version").splitlines()[0]
                      for tool in ("gcc", "ld", "as", "make", "flex", "bison", "bc", "perl")},
    }


def names(profile):
    image = f"appliance-{LINUX}-{profile}-bzImage"
    return image, image + ".config", image + ".sha256"


def manifest(directory, common, profile):
    image, config, checksum = names(profile)
    hashes = {}
    for name in (image, config, checksum):
        path = directory / name
        info = path.lstat()
        if not stat.S_ISREG(info.st_mode) or info.st_size == 0:
            raise ValueError(f"{path} must be a nonempty regular file")
        hashes[name] = sha256(path)
    if (directory / checksum).read_text() != hashes[image] + "\n":
        raise ValueError(f"Bad kernel checksum for {profile}")
    for fragment in ("base", profile):
        subprocess.run(["python3", "tools/kernel-profile.py", "verify",
                        f"config/kernel/{fragment}.config", directory / config],
                       cwd=ROOT, check=True)
    return {
        **common,
        "profile": profile,
        "fragments": {fragment: sha256(ROOT / f"config/kernel/{fragment}.config")
                      for fragment in ("base", profile)},
        "files": hashes,
    }


def build(directory, common, profile):
    directory.mkdir()
    subprocess.run(["python3", "tools/fetch-sources.py", LINUX], cwd=ROOT, check=True)
    epoch = common["source_date_epoch"]
    environment = {
        **os.environ,
        "APPLIANCE_KERNEL_PROFILE": profile,
        "APPLIANCE_KERNEL_OUTPUT": str(directory / names(profile)[0]),
        "APPLIANCE_KERNEL_FRAGMENT": "",
        "SOURCE_DATE_EPOCH": str(epoch),
        "KBUILD_BUILD_TIMESTAMP": datetime.fromtimestamp(epoch, timezone.utc).strftime(
            "%Y-%m-%d %H:%M:%S UTC"),
        "KBUILD_BUILD_USER": "appliance",
        "KBUILD_BUILD_HOST": "builder",
        "KBUILD_BUILD_VERSION": "1",
    }
    subprocess.run(["./scripts/build/kernel-env.sh"], cwd=ROOT, env=environment, check=True)
    data = manifest(directory, common, profile)
    (directory / "kernel.json").write_text(json.dumps(data, sort_keys=True, indent=2) + "\n")


def install(source, common, destination):
    if {path.name for path in source.iterdir()} != {f"release-kernel-{p}" for p in PROFILES}:
        raise ValueError("Expected exactly the four release kernel artifacts")
    for profile in PROFILES:
        directory = source / f"release-kernel-{profile}"
        if directory.is_symlink() or {p.name for p in directory.iterdir()} != {
            "kernel.json", *names(profile),
        }:
            raise ValueError(f"Unexpected files for {profile}")
        metadata = directory / "kernel.json"
        if not stat.S_ISREG(metadata.lstat().st_mode):
            raise ValueError(f"{metadata} must be a regular file")
        if json.loads(metadata.read_text()) != manifest(directory, common, profile):
            raise ValueError(f"CI kernel provenance or input mismatch for {profile}")
    # No release inputs are staged until all four artifacts pass verification.
    destination.mkdir(parents=True, exist_ok=True)
    for profile in PROFILES:
        for name in names(profile):
            target = destination / name
            target.unlink(missing_ok=True)
            shutil.copyfile(source / f"release-kernel-{profile}" / name, target)
            target.chmod(0o644)
        print(f"Verified CI kernel: {profile}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    producer = modes.add_parser("build")
    producer.add_argument("profile", choices=PROFILES)
    producer.add_argument("directory", type=Path)
    consumer = modes.add_parser("install")
    consumer.add_argument("directory", type=Path)
    args = parser.parse_args()
    directory = args.directory.absolute()
    try:
        common = common_inputs()
        if args.mode == "build":
            build(directory, common, args.profile)
        else:
            install(directory, common, ROOT / "dist")
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"CI kernels: {error}") from error


if __name__ == "__main__":
    main()
