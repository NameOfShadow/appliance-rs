"""Check the profile handoff without building Linux or starting a VM."""
import importlib.util
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "ci_kernels", Path(__file__).resolve().parents[1] / "ci-kernels.py")
KERNELS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(KERNELS)


class KernelInputs(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "artifacts"
        self.root.mkdir()
        self.destination = Path(temp.name) / "dist"
        self.common = {"commit": "a" * 40, "run_id": "10", "version": "0.3.0",
                       "toolchain": {"gcc": "gcc 13"}, "event": "push", "ref": "refs/heads/main"}
        for profile in reversed(KERNELS.PROFILES):
            directory = self.root / f"release-kernel-{profile}"
            directory.mkdir()
            image, config, checksum = KERNELS.names(profile)
            (directory / image).write_text(f"fixture kernel {profile}\n")
            fragments = KERNELS.ROOT / "config/kernel"
            (directory / config).write_text(
                (fragments / "base.config").read_text() + (fragments / f"{profile}.config").read_text())
            (directory / checksum).write_text(KERNELS.sha256(directory / image) + "\n")
            data = KERNELS.manifest(directory, self.common, profile)
            (directory / "kernel.json").write_text(json.dumps(data))

    def test_installs_exact_profiles(self):
        KERNELS.install(self.root, self.common, self.destination)
        self.assertEqual(len(list(self.destination.iterdir())), 12)
        for profile in KERNELS.PROFILES:
            for name in KERNELS.names(profile):
                artifact = self.root / f"release-kernel-{profile}" / name
                self.assertEqual((self.destination / name).read_bytes(), artifact.read_bytes())

    def test_rejects_provenance_mismatches_before_staging(self):
        for key, changed in (("commit", "b" * 40), ("run_id", "11"), ("version", "0.4.0"),
                             ("toolchain", {"gcc": "gcc 14"}), ("event", "pull_request")):
            with self.subTest(key=key):
                with self.assertRaisesRegex(ValueError, "provenance or input mismatch"):
                    KERNELS.install(self.root, {**self.common, key: changed}, self.destination)
                self.assertFalse(self.destination.exists())

    def test_rejects_corrupted_image_and_forged_sidecar(self):
        image, _, checksum = KERNELS.names("minimal")
        directory = self.root / "release-kernel-minimal"
        (directory / image).write_text("wrong")
        with self.assertRaisesRegex(ValueError, "Bad kernel checksum"):
            KERNELS.install(self.root, self.common, self.destination)
        (directory / checksum).write_text(KERNELS.sha256(directory / image) + "\n")
        with self.assertRaisesRegex(ValueError, "provenance or input mismatch"):
            KERNELS.install(self.root, self.common, self.destination)
        self.assertFalse(self.destination.exists())

    def test_rejects_resolved_config_missing_required_setting(self):
        _, config, _ = KERNELS.names("storage")
        directory = self.root / "release-kernel-storage"
        path = directory / config
        path.write_text(path.read_text().replace("CONFIG_EXT4_FS=y", "# CONFIG_EXT4_FS is not set"))
        with self.assertRaises(subprocess.CalledProcessError):
            KERNELS.install(self.root, self.common, self.destination)
        self.assertFalse(self.destination.exists())

    def test_rejects_missing_or_extra_profiles(self):
        directory = self.root / "release-kernel-storage"
        directory.rename(self.root / "release-kernel-other")
        with self.assertRaisesRegex(ValueError, "exactly the four"):
            KERNELS.install(self.root, self.common, self.destination)
        self.assertFalse(self.destination.exists())
