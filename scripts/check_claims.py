#!/usr/bin/env python3
"""Fail when a shipped claim in docs/claims.toml names a test that does not exist."""
import re
import sys
import tomllib
from pathlib import Path

root = Path(__file__).resolve().parent.parent
claims = tomllib.loads((root / "docs/claims.toml").read_text())["claim"]
bad = []
for c in claims:
    if c["status"] != "shipped":
        continue
    path, _, fn = c.get("test", "").partition("::")
    f = root / path
    if not path or not fn or not f.is_file() or not re.search(rf"fn {re.escape(fn)}\b", f.read_text()):
        bad.append(c["id"])
if bad:
    print("claims without a proving test:", ", ".join(bad))
    sys.exit(1)
print(f"{sum(c['status'] == 'shipped' for c in claims)} shipped claims proven")
