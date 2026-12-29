#!/usr/bin/env python3
"""Package exact upstream archives, generated configs and appliance-rs recipes."""
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
assets = Path(sys.argv[1]).resolve()
epoch = int(sys.argv[2])
with tempfile.TemporaryDirectory(prefix="appliance-sources-") as temporary:
    source = Path(temporary) / "appliance-rs-sources"
    source.mkdir()
    project = source / "appliance-rs"
    project.mkdir()
    for name in ["src", "crates", "scripts", "tools", "config", "examples", "docs", "tests", "licenses", ".cargo", ".github"]:
        shutil.copytree(ROOT / name, project / name,
                        ignore=shutil.ignore_patterns("target", ".appliance", "__pycache__"))
    for name in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "deny.toml", "README.md", "AGENTS.md", "LICENSE", "THIRD_PARTY.md", "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md", ".gitignore", ".gitattributes", "appliance"]:
        shutil.copy2(ROOT / name, project / name)
    (project / "python").mkdir()
    for name in ["appliance_build.py", "appliance_runtime.py"]:
        python_sdk = Path("python") / name
        shutil.copy2(ROOT / python_sdk, project / python_sdk)
    shutil.copytree(ROOT / "python/tests", project / "python/tests",
                    ignore=shutil.ignore_patterns("__pycache__"))
    commit_file = ROOT / "SOURCE_COMMIT"
    commit = commit_file.read_text().strip() if commit_file.is_file() else subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    (project / "SOURCE_COMMIT").write_text(commit + "\n")
    (project / "SOURCE_DATE_EPOCH").write_text(str(epoch) + "\n")
    upstream = source / "upstream"
    upstream.mkdir()
    for item in json.loads((ROOT / "config/sources.json").read_text()):
        archive = ROOT / "build" / item["archive"]
        with archive.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if digest != item["sha256"]:
            raise SystemExit(f"upstream checksum mismatch: {archive}")
        shutil.copy2(archive, upstream / archive.name)
    configs = source / "generated-configs"
    configs.mkdir()
    shutil.copy2(ROOT / "build/busybox-1.37.0/.config", configs / "busybox.config")
    for profile in ["minimal", "network", "firewall", "storage"]:
        name = f"appliance-linux-7.3.11-{profile}-bzImage.config"
        shutil.copy2(ROOT / "dist" / name, configs / name)
    # GNU tar normalizes metadata. Gzip receives no filename or timestamp.
    tar = subprocess.Popen(["tar", "--sort=name", f"--mtime=@{epoch}", "--owner=0", "--group=0", "--numeric-owner", "-cf", "-", "-C", temporary, source.name], stdout=subprocess.PIPE)
    with (assets / "appliance-rs-sources.tar.gz").open("wb") as output:
        subprocess.run(["gzip", "-n"], stdin=tar.stdout, stdout=output, check=True)
    tar.stdout.close()
    if tar.wait() != 0:
        raise SystemExit("source tar failed")
