import json
import runpy
import tempfile
import unittest
from pathlib import Path

collect = runpy.run_path(str(Path(__file__).resolve().parents[1] / "collect-cargo-notices.py"))["collect"]


class CargoNotices(unittest.TestCase):
    def test_target_graph_and_original_notices(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            packages = {}
            nodes = {}

            def package(name, deps=(), *, workspace=False, proc_macro=False, license_file=None):
                source = root / name
                source.mkdir()
                packages[name] = dict(id=name, name=name, version="1.0.0",
                                      source=None if workspace else "registry+https://example.org/index",
                                      manifest_path=str(source / "Cargo.toml"),
                                      license="MIT OR Apache-2.0", license_file=license_file,
                                      targets=[{"kind": ["proc-macro" if proc_macro else "lib"]}])
                nodes[name] = {"id": name, "deps": [
                    {"pkg": dep, "dep_kinds": [{"kind": kind}]} for dep, kind in deps
                ]}
                return source

            original = b"Original notice\r\n"
            dalek = package("dalek")
            (dalek / "LICENSE").write_bytes(original)
            (dalek / "NOTICE.txt").write_bytes(original)
            package("icu", license_file="missing.txt")
            package("host-tool", proc_macro=True)
            package("test-only")
            package("appliance-cli", [("host-tool", None), ("test-only", "dev")], workspace=True)
            package("appliance-init", [("dalek", None), ("icu", None)], workspace=True)
            metadata = dict(packages=list(packages.values()), resolve={"nodes": list(nodes.values())},
                            workspace_members=["appliance-cli", "appliance-init"])

            first, second = root / "first", root / "second"
            first.mkdir()
            second.mkdir()
            collect(metadata, first)
            metadata["packages"].reverse()
            metadata["resolve"]["nodes"].reverse()
            collect(metadata, second)
            def contents(path):
                return {p.relative_to(path): p.read_bytes() for p in path.rglob("*") if p.is_file()}
            self.assertEqual(contents(first), contents(second))
            inventory = json.loads((first / "inventory.json").read_bytes())["artifacts"]
            self.assertEqual(inventory["appliance-x86_64-linux-musl"], [])
            dalek_entry, icu_entry = inventory["appliance-init"]
            self.assertEqual(dalek_entry["files"], ["LICENSE", "NOTICE.txt"])
            self.assertIn("Alternative license terms require selection", dalek_entry["unresolved"])
            self.assertIn("No original license or notice file found", icu_entry["unresolved"])
            self.assertIn("Notice unavailable within package source: missing.txt", icu_entry["unresolved"])
            self.assertEqual((first / "appliance-init/dalek-1.0.0/NOTICE.txt").read_bytes(), original)
