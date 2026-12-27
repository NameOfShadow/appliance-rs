"""Exercise release source integrity and source archive contents offline."""
import hashlib
import io
import json
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class ReleaseSources(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="appliance-release-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name) / "project"
        self.root.mkdir()
        for name in ["src", "crates", "scripts", "tools", "config", "examples", "docs", "licenses", ".cargo", ".github", "build", "dist"]:
            (self.root / name).mkdir()
        for name in ["fetch-sources.py", "release-sources.py", "check-version.py", "prepare-runtime.py"]:
            shutil.copy2(ROOT / "tools" / name, self.root / "tools" / name)
        self.archive = self.root / "build/upstream.tar.gz"
        with tarfile.open(self.archive, "w:gz") as archive:
            info = tarfile.TarInfo("upstream/main.c")
            data = b"/* exact upstream source */\n"
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
        (self.root / "config/sources.json").write_text(json.dumps([{
            "directory": "upstream", "archive": self.archive.name,
            "url": "https://invalid.example/unused",
            "sha256": hashlib.sha256(self.archive.read_bytes()).hexdigest(),
        }]))

    def run_tool(self, name, *args):
        return subprocess.run([sys.executable, str(self.root / "tools" / name), *map(str, args)],
                              capture_output=True, text=True, timeout=20)

    def test_existing_modified_sources_and_corrupt_archives_are_rejected(self):
        result = self.run_tool("fetch-sources.py")
        self.assertEqual(result.returncode, 0, result.stderr)
        source = self.root / "build/upstream/main.c"
        source.write_text("modified after extraction\n")
        result = self.run_tool("fetch-sources.py")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("modified upstream source", result.stderr)
        self.assertEqual(source.read_text(), "modified after extraction\n")
        self.archive.write_bytes(b"corrupt download")
        result = self.run_tool("fetch-sources.py")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum mismatch", result.stderr)

    def test_release_tag_and_workspace_versions_must_agree(self):
        for name in ["Cargo.toml", "crates/appliance-cli/Cargo.toml", "crates/appliance-sdk/Cargo.toml"]:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('[package]\nversion = "0.1.0"\n')
        (self.root / "Cargo.lock").write_text('\n'.join(
            f'[[package]]\nname = "{name}"\nversion = "0.1.0"\n'
            for name in ['appliance-cli', 'appliance-init', 'appliance-sdk']))
        result = self.run_tool("check-version.py", "--tag", "v0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.run_tool("check-version.py", "--tag", "v0.1.1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not match", result.stderr)
        (self.root / "crates/appliance-sdk/Cargo.toml").write_text('[package]\nversion = "0.2.0"\n')
        result = self.run_tool("check-version.py", "--tag", "v0.1.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("version mismatch", result.stderr)

    def test_runtime_workload_pins_the_archive_and_restores_sdk_path(self):
        project = self.root / "runtime"
        project.mkdir()
        (project / "appliance.toml").write_text('format = 1\nplatform = "0.1.0"\nbackend = "../.."\n')
        (project / "Cargo.toml").write_text('[dependencies]\nappliance-sdk = { path = "../../crates/appliance-sdk" }\n')
        for digest in ["a" * 64, "b" * 64]:
            result = self.run_tool("prepare-runtime.py", project, "0.1.1", digest)
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = tomllib.loads((project / "appliance.toml").read_text())
            self.assertEqual(manifest["platform"], "0.1.1")
            self.assertEqual(manifest["backend"], "cache:0.1.1")
            self.assertEqual(manifest["backend-sha256"], digest)
            cargo = tomllib.loads((project / "Cargo.toml").read_text())
            self.assertEqual(cargo["dependencies"]["appliance-sdk"]["path"], ".appliance/sdk")

    def test_source_bundle_preserves_inputs_and_omits_guest_disks(self):
        for name in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "README.md", "AGENTS.md", "LICENSE", "THIRD_PARTY.md", "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md", ".gitignore", ".gitattributes", "appliance"]:
            (self.root / name).write_text("fixture\n")
        (self.root / "SOURCE_COMMIT").write_text("a" * 40 + "\n")
        for name in ["examples/test/.appliance/data.vdi", "examples/test/target/private", "examples/test/src/main.rs", "licenses/generated/notice.txt", ".local/notes/next-session.md"]:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("fixture\n")
        busybox = self.root / "build/busybox-1.37.0"
        busybox.mkdir()
        (busybox / ".config").write_text("CONFIG_STATIC=y\n")
        for profile in ["minimal", "network", "firewall", "storage"]:
            (self.root / f"dist/appliance-linux-7.3.11-{profile}-bzImage.config").write_text("CONFIG_INPUT_EVDEV=y\n")
        output = Path(self.temporary.name) / "assets"
        output.mkdir()
        result = self.run_tool("release-sources.py", output, 17)
        self.assertEqual(result.returncode, 0, result.stderr)
        with tarfile.open(output / "appliance-rs-sources.tar.gz") as archive:
            names = archive.getnames()
            self.assertFalse(any(".appliance" in name or "/target" in name for name in names))
            self.assertFalse(any("/.local" in name for name in names))
            prefix = "appliance-rs-sources/"
            self.assertIn(prefix + "appliance-rs/AGENTS.md", names)
            self.assertEqual(archive.extractfile(prefix + "upstream/upstream.tar.gz").read(), self.archive.read_bytes())
            self.assertEqual(archive.extractfile(prefix + "appliance-rs/SOURCE_COMMIT").read(), b"a" * 40 + b"\n")
            self.assertEqual(archive.extractfile(prefix + "appliance-rs/SOURCE_DATE_EPOCH").read(), b"17\n")
            self.assertIn(prefix + "appliance-rs/examples/test/src/main.rs", names)
            self.assertIn(prefix + "appliance-rs/licenses/generated/notice.txt", names)
            self.assertIn(prefix + "generated-configs/busybox.config", names)
            self.assertTrue(all(entry.mtime == 17 for entry in archive.getmembers()))


if __name__ == "__main__":
    unittest.main()
