import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]


class PublicBackend(unittest.TestCase):
    def test_valid_release_and_mismatched_commit_or_checksum(self):
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
        commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder)
            archive = b"fixture backend bytes"
            (work / "backend.tar.gz").write_bytes(archive)
            checksum = hashlib.sha256(archive).hexdigest()
            (work / "backend.sha256").write_text(checksum)
            curl = work / "curl"
            curl.write_text(
                "#!/usr/bin/env bash\nset -eu\n"
                "asset=; dest=\n"
                'while (($#)); do case "$1" in https:*) asset="${1##*/}";; '
                '-o) shift; dest="$1";; esac; shift; done\n'
                'cp "$FIXTURES/$asset" "$dest"\n'
            )
            curl.chmod(0o755)
            env = dict(os.environ, PATH=f"{work}:{os.environ['PATH']}", FIXTURES=str(work))
            def run():
                return subprocess.run(
                    ["bash", "scripts/build/check-public-backend.sh", f"v{version}"],
                    cwd=ROOT, env=env, capture_output=True, text=True,
                )
            manifest = {"version": version, "commit": commit}
            (work / "release.json").write_text(json.dumps(manifest))
            result = run()
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest["commit"] = "0" * 40
            (work / "release.json").write_text(json.dumps(manifest))
            self.assertNotEqual(run().returncode, 0)
            manifest["commit"] = commit
            (work / "release.json").write_text(json.dumps(manifest))
            (work / "backend.sha256").write_text("0" * 64)
            self.assertNotEqual(run().returncode, 0)
