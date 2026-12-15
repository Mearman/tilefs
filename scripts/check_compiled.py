#!/usr/bin/env python3
"""Fail when a build recompiles anything: every compiler artifact of a no-change build must be fresh."""
import json
import subprocess
import sys

p = subprocess.run(
    ["cargo", "build", "--workspace", "--all-targets", "--message-format=json"],
    capture_output=True, text=True, check=True,
)
arts = [json.loads(l) for l in p.stdout.splitlines() if l.startswith("{")]
arts = [a for a in arts if a.get("reason") == "compiler-artifact"]
stale = [a["target"]["name"] for a in arts if not a.get("fresh")]
if stale or not arts:
    print("compile units rebuilt on a no-change run:", stale or "no artifacts reported")
    sys.exit(1)
print(f"{len(arts)} compile units, all fresh")
