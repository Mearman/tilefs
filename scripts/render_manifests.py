#!/usr/bin/env python3
"""Render the Homebrew cask and the Scoop manifest for a release from its SHA256SUMS file.

usage: render_manifests.py <version> <SHA256SUMS> [--out DIR]

The two manifests are the only files the release workflow rewrites after a release, and they are
rendered from the release's own checksums, so what a user installs always matches what was built.
"""
import json
import sys
from pathlib import Path

REPO = "Mearman/tilefs"
DESC = "Disk usage that adds up: scan, rank and reconcile a directory tree against its volume"


def checksums(path: Path) -> dict[str, str]:
    out = {}
    for line in path.read_text().splitlines():
        if line.strip():
            digest, name = line.split(None, 1)
            out[name.strip().lstrip("*")] = digest
    return out


def asset(version: str, suffix: str) -> str:
    return f"tilefs-{version}-{suffix}"


def url(version: str, name: str) -> str:
    return f"https://github.com/{REPO}/releases/download/v{version}/{name}"


def cask(version: str, sums: dict[str, str]) -> str:
    name = asset(version, "macos-universal.tar.gz")
    return f'''# Rendered by scripts/render_manifests.py from the release's SHA256SUMS. Do not edit by hand.
cask "tilefs" do
  version "{version}"
  sha256 "{sums[name]}"

  url "{url('#{version}', asset('#{version}', 'macos-universal.tar.gz'))}"
  name "tilefs"
  desc "{DESC}"
  homepage "https://github.com/{REPO}"

  binary "tilefs"

  # The binary is ad-hoc signed, not notarised: clear the download quarantine so it runs.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{{staged_path}}/tilefs"],
                   must_succeed: false
  end
end
'''


def scoop(version: str, sums: dict[str, str]) -> str:
    name = asset(version, "windows-x86_64.zip")
    return json.dumps(
        {
            "version": version,
            "description": DESC,
            "homepage": f"https://github.com/{REPO}",
            "license": "MIT OR Apache-2.0",
            "architecture": {"64bit": {"url": url(version, name), "hash": sums[name]}},
            "bin": "tilefs.exe",
            "checkver": {"github": f"https://github.com/{REPO}"},
            "autoupdate": {
                "architecture": {"64bit": {"url": f"https://github.com/{REPO}/releases/download/v$version/tilefs-$version-windows-x86_64.zip"}},
                "hash": {"url": f"https://github.com/{REPO}/releases/download/v$version/SHA256SUMS"},
            },
        },
        indent=2,
    ) + "\n"


def main() -> int:
    args = sys.argv[1:]
    out = Path(args[args.index("--out") + 1]) if "--out" in args else Path(__file__).resolve().parent.parent
    version, sums_path = args[0], Path(args[1])
    sums = checksums(sums_path)
    (out / "Casks").mkdir(parents=True, exist_ok=True)
    (out / "bucket").mkdir(parents=True, exist_ok=True)
    (out / "Casks/tilefs.rb").write_text(cask(version, sums))
    (out / "bucket/tilefs.json").write_text(scoop(version, sums))
    return 0


if __name__ == "__main__":
    sys.exit(main())
