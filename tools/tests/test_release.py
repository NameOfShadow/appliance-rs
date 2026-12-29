"""Exercise release source integrity and source archive contents offline."""
import hashlib
import importlib.util
import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
TAG = "v" + VERSION
ASSET_PAYLOADS = ("LICENSE", "THIRD_PARTY.md", "appliance-x86_64-linux-musl.tar.gz",
                  "appliance-rs-sources.tar.gz", "backend.tar.gz", "backend.sha256")
SPEC = importlib.util.spec_from_file_location("release_manifest", ROOT / "tools/release-manifest.py")
MANIFEST = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MANIFEST)


def write_payloads(directory):
    for name in ASSET_PAYLOADS:
        (directory / name).write_text(f"fixture: {name}\n")
    backend = hashlib.sha256((directory / "backend.tar.gz").read_bytes()).hexdigest()
    (directory / "backend.sha256").write_text(backend + "\n")


def write_public_assets(directory, version, commit):
    write_payloads(directory)
    data = {name: (directory / name).read_bytes() for name in ASSET_PAYLOADS}
    contents = {"version": version, "commit": commit, "artifacts": {
        name: {"sha256": hashlib.sha256(value).hexdigest(), "bytes": len(value)}
        for name, value in data.items()
    }}
    data["release.json"] = json.dumps(contents).encode()
    (directory / "release.json").write_bytes(data["release.json"])
    sums = "".join(f"{hashlib.sha256(value).hexdigest()}  ./{name}\n"
                   for name, value in sorted(data.items()))
    (directory / "SHA256SUMS").write_text(sums)


class ReleaseSources(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="appliance-release-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name) / "project"
        self.root.mkdir()
        for name in ["src", "crates", "scripts", "tools", "config", "examples", "docs", "tests", "licenses", ".cargo", ".github", "build", "dist"]:
            (self.root / name).mkdir()
        for name in ["fetch-sources.py", "release-sources.py", "release-manifest.py", "check-version.py", "prepare-runtime.py"]:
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
        for name in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "deny.toml", "README.md", "AGENTS.md", "LICENSE", "THIRD_PARTY.md", "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md", ".gitignore", ".gitattributes", "appliance"]:
            (self.root / name).write_text("fixture\n")
        (self.root / "SOURCE_COMMIT").write_text("a" * 40 + "\n")
        (self.root / "python/tests").mkdir(parents=True)
        (self.root / "python/tests/test_runtime.py").write_text("# Python SDK test fixture\n")
        (self.root / "tests/guest_lifecycle.rs").write_text("// Rust integration test fixture\n")
        (self.root / "python/appliance_build.py").write_text("# Python SDK fixture\n")
        (self.root / "python/appliance_runtime.py").write_text("# Python runtime fixture\n")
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
            self.assertIn(prefix + "appliance-rs/deny.toml", names)
            self.assertIn(prefix + "appliance-rs/tests/guest_lifecycle.rs", names)
            self.assertIn(prefix + "appliance-rs/python/tests/test_runtime.py", names)
            self.assertEqual(archive.extractfile(prefix + "upstream/upstream.tar.gz").read(), self.archive.read_bytes())
            self.assertEqual(archive.extractfile(prefix + "appliance-rs/SOURCE_COMMIT").read(), b"a" * 40 + b"\n")
            self.assertEqual(archive.extractfile(prefix + "appliance-rs/SOURCE_DATE_EPOCH").read(), b"17\n")
            self.assertIn(prefix + "appliance-rs/examples/test/src/main.rs", names)
            self.assertEqual(archive.extractfile(prefix + "appliance-rs/python/appliance_build.py").read(), b"# Python SDK fixture\n")
            self.assertEqual(archive.extractfile(prefix + "appliance-rs/python/appliance_runtime.py").read(), b"# Python runtime fixture\n")
            self.assertIn(prefix + "appliance-rs/licenses/generated/notice.txt", names)
            self.assertIn(prefix + "generated-configs/busybox.config", names)
            self.assertTrue(all(entry.mtime == 17 for entry in archive.getmembers()))

    def test_manifest_writer_and_verifier_cover_only_the_public_assets(self):
        directory = self.root / "assets"
        directory.mkdir()
        (self.root / "Cargo.toml").write_text(f'[package]\nversion = "{VERSION}"\n')
        expected_commit = "a" * 40
        (self.root / "SOURCE_COMMIT").write_text(expected_commit + "\n")
        write_payloads(directory)
        with patch.dict(os.environ, {"SOURCE_DATE_EPOCH": "17"}), \
             patch.object(MANIFEST, "ROOT", self.root), \
             patch.object(MANIFEST, "tool_version", return_value="tool 1.0"):
            MANIFEST.write_manifest(directory)
        result = self.run_tool("release-manifest.py", directory, "--verify", VERSION, expected_commit)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual({path.name for path in directory.iterdir()},
                         {*ASSET_PAYLOADS, "release.json", "SHA256SUMS"})
        manifest = json.loads((directory / "release.json").read_text())
        self.assertEqual(set(manifest["artifacts"]), set(ASSET_PAYLOADS))
        sums = (directory / "SHA256SUMS").read_text()
        self.assertNotIn("qemu-check.log", sums)
        self.assertNotIn("./appliance-x86_64-linux-musl\n", sums)
        for forbidden in ("qemu-check.log", "appliance-x86_64-linux-musl"):
            with self.subTest(forbidden=forbidden):
                path = directory / forbidden
                path.write_text("forbidden")
                result = self.run_tool("release-manifest.py", directory, "--verify", VERSION, expected_commit)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Unexpected release asset set", result.stderr)
                path.unlink()

    def test_qemu_summary_ignores_guest_output_and_fixture_password(self):
        binaries = self.root / "bin"
        binaries.mkdir()
        mke2fs = binaries / "mke2fs"
        mke2fs.write_text("#!/bin/sh\nexit 0\n")
        mke2fs.chmod(0o755)
        qemu = binaries / "fake-qemu"
        qemu.write_text(f"""#!{sys.executable}
import sys

print("New password: ", flush=True)
password = sys.stdin.buffer.readline().rstrip(b"\\n")
assert len(password) == 32
sys.stdout.buffer.write(password + b" /private/fixture/path Confirm password: ")
sys.stdout.buffer.flush()
""")
        qemu.chmod(0o755)
        report = self.root / "qemu-summary.txt"
        result = subprocess.run(
            [sys.executable, ROOT / "tools/check-qemu.py", "--project", self.root,
             "--kernel", self.root / "unused-kernel", "--log", self.root / "serial.log",
             "--summary", report],
            env=dict(os.environ, QEMU=str(qemu), PATH=str(binaries) + os.pathsep + os.environ["PATH"]),
            capture_output=True, text=True, timeout=15,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("guest echoed a test credential", result.stderr)
        self.assertNotIn("/private/fixture/path", result.stderr)
        self.assertEqual(report.read_text(), "Preparing QEMU and a disposable data disk.\n"
                         "Primary profile: enrollment, services, networking and shutdown.\n")

    def test_release_publication_checks_assets_and_preserves_public_releases(self):
        script = self.root / "scripts/build/publish-release.sh"
        script.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / "scripts/build/publish-release.sh", script)
        for name in ["Cargo.toml", "Cargo.lock", "crates/appliance-cli/Cargo.toml", "crates/appliance-sdk/Cargo.toml"]:
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, target)
        (self.root / f"docs/release-{VERSION}.md").write_text("Release notes\n")
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        subprocess.run(["git", "-C", str(self.root), "add", "."], check=True)
        subprocess.run(["git", "-C", str(self.root), "-c", "user.name=Release Test",
                        "-c", "user.email=release@example.invalid", "commit", "-qm", "fixture"], check=True)
        commit = subprocess.check_output(["git", "-C", str(self.root), "rev-parse", "HEAD"], text=True).strip()
        assets = self.root / "assets"
        assets.mkdir()
        binaries = self.root / "bin"
        binaries.mkdir()
        gh = binaries / "gh"
        gh.write_text('''#!/bin/sh
printf '%s\\n' "$*" >> "$FAKE_GH_LOG"
case "$1 $2" in
 "release view")
  case "$FAKE_GH_MODE" in
   missing) exit 1 ;;
   published) printf '{"isDraft":false,"assets":[]}\\n' ;;
   old-draft) printf '{"isDraft":true,"assets":[{"name":"qemu-check.log"}]}\\n' ;;
   *) printf '{"isDraft":true,"assets":[{"name":"backend.tar.gz"}]}\\n' ;;
  esac
  ;;
 "release upload")
  if [ "$FAKE_GH_MODE" = upload-error ]; then exit 1; fi
  ;;
esac
''')
        gh.chmod(0o755)
        log = self.root / "gh.log"
        for mode, success in [("missing", True), ("draft", True), ("published", False),
                              ("corrupt", False), ("mismatch", False), ("wrong-version", False),
                              ("upload-error", False), ("old-draft", False), ("extra-raw", False),
                              ("extra-log", False), ("missing-payload", False), ("bad-sums", False)]:
            with self.subTest(mode=mode):
                for path in assets.iterdir():
                    path.unlink()
                write_public_assets(assets, "999.0.0" if mode == "wrong-version" else VERSION,
                                    "0" * 40 if mode == "mismatch" else commit)
                if mode == "corrupt":
                    (assets / "backend.tar.gz").write_bytes(b"corrupt")
                if mode == "extra-raw":
                    (assets / "appliance-x86_64-linux-musl").write_bytes(b"raw")
                if mode == "extra-log":
                    (assets / "qemu-check.log").write_bytes(b"log")
                if mode == "missing-payload":
                    (assets / "LICENSE").unlink()
                if mode == "bad-sums":
                    (assets / "SHA256SUMS").write_text("bad checksum list")
                log.write_text("")
                env = dict(os.environ, PATH=str(binaries) + os.pathsep + os.environ["PATH"],
                           FAKE_GH_LOG=str(log), FAKE_GH_MODE=mode)
                result = subprocess.run(["bash", str(script), TAG, str(assets)],
                                        env=env, capture_output=True, text=True, timeout=20)
                self.assertEqual(result.returncode == 0, success, result.stderr)
                calls = log.read_text().splitlines()
                if mode == "missing":
                    self.assertEqual(len(calls), 2)
                    self.assertTrue(calls[1].startswith(f"release create {TAG} "))
                    self.assertIn("--verify-tag", calls[1])
                    self.assertNotIn("--draft", calls[1])
                elif mode == "draft":
                    self.assertEqual(len(calls), 3)
                    self.assertTrue(calls[1].startswith(f"release upload {TAG} "))
                    self.assertTrue(calls[2].startswith(f"release edit {TAG} --draft=false "))
                elif mode in {"corrupt", "mismatch", "wrong-version", "extra-raw", "extra-log",
                              "missing-payload", "bad-sums"}:
                    self.assertEqual(calls, [])
                elif mode == "old-draft":
                    self.assertEqual(len(calls), 1)
                    self.assertIn("unexpected attachments", result.stderr)
                elif mode == "published":
                    self.assertEqual(len(calls), 1)
                    self.assertIn("already published", result.stderr)
                else:
                    self.assertEqual(len(calls), 2)
                    self.assertFalse(any(call.startswith("release edit ") for call in calls))


if __name__ == "__main__":
    unittest.main()
