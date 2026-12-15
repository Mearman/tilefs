#!/usr/bin/env python3
"""Render the manifests from a synthetic checksum file and check their structure."""
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
v = "1.2.3"
names = [f"tilefs-{v}-macos-universal.tar.gz", f"tilefs-{v}-windows-x86_64.zip"]
with tempfile.TemporaryDirectory() as d:
    d = Path(d)
    sums = d / "SHA256SUMS"
    sums.write_text("".join(f"{str(i) * 64}  {n}\n" for i, n in enumerate(names)))
    subprocess.run([sys.executable, str(root / "scripts/render_manifests.py"), v, str(sums), "--out", str(d)], check=True)
    cask = (d / "Casks/tilefs.rb").read_text()
    manifest = json.loads((d / "bucket/tilefs.json").read_text())
    assert f'version "{v}"' in cask and "0" * 64 in cask, cask
    assert 'url "https://github.com/Mearman/tilefs/releases/download/v#{version}/tilefs-#{version}-macos-universal.tar.gz"' in cask, cask
    assert re.search(r'^cask "tilefs" do$', cask, re.M) and "binary \"tilefs\"" in cask
    assert manifest["version"] == v and manifest["architecture"]["64bit"]["hash"] == "1" * 64
    assert manifest["architecture"]["64bit"]["url"].endswith(names[1])
    assert manifest["bin"] == "tilefs.exe"
# Once a release has committed them, the manifests must parse too.
if (root / "bucket/tilefs.json").exists():
    json.loads((root / "bucket/tilefs.json").read_text())
if (root / "Casks/tilefs.rb").exists():
    assert (root / "Casks/tilefs.rb").read_text().startswith("#")
print("manifest rendering ok")
