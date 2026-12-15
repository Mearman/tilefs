#!/usr/bin/env python3
"""Run a task unless its inputs are unchanged since it last passed.

usage: memo.py <task> <input-glob>... -- <command...>

The key is a hash of the toolchain pin, the lockfile, the task name, the command and the content of every
file matching the globs (relative to the repository root). A pass is recorded under target/.memo; a
failure records nothing, so a failing task always reruns. With MEMO_REQUIRE_SKIP=1 a task that would
execute fails instead, which is how the gate proves a no-change rerun does no work.
"""
import hashlib
import os
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
sep = sys.argv.index("--")
task, globs, cmd = sys.argv[1], sys.argv[2:sep], sys.argv[sep + 1 :]
h = hashlib.sha256()
for part in [task, *cmd]:
    h.update(part.encode() + b"\0")
for fixed in ("rust-toolchain.toml", "Cargo.lock"):
    h.update((root / fixed).read_bytes())
files = sorted({p for g in globs for p in root.glob(g) if p.is_file()})
for p in files:
    h.update(str(p.relative_to(root)).encode() + b"\0" + p.read_bytes())
marker = root / "target" / ".memo" / f"{task}-{h.hexdigest()[:20]}"
if marker.exists():
    print(f"memo: {task} skipped (inputs unchanged)")
    sys.exit(0)
if os.environ.get("MEMO_REQUIRE_SKIP") == "1":
    print(f"memo: {task} would run but no change was made since it last passed", file=sys.stderr)
    sys.exit(1)
code = subprocess.call(cmd, cwd=root)
if code == 0:
    marker.parent.mkdir(parents=True, exist_ok=True)
    for old in marker.parent.glob(f"{task}-*"):
        old.unlink()
    marker.touch()
sys.exit(code)
