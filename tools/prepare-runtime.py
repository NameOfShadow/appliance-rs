#!/usr/bin/env python3
"""Point a copied runtime workload at the exact backend archive under test."""
import sys
from pathlib import Path

project = Path(sys.argv[1])
version, digest = sys.argv[2:]
values = {"platform": version, "backend": f"cache:{version}", "backend-sha256": digest}
manifest = project / "appliance.toml"
lines = []
seen = set()
for line in manifest.read_text().splitlines():
    key = line.partition("=")[0].strip()
    if key in values:
        line = f'{key} = "{values[key]}"'
        seen.add(key)
    lines.append(line)
for key, value in values.items():
    if key not in seen:
        lines.append(f'{key} = "{value}"')
manifest.write_text("\n".join(lines) + "\n")
cargo = project / "Cargo.toml"
cargo.write_text(cargo.read_text().replace("../../crates/appliance-sdk", ".appliance/sdk"))
