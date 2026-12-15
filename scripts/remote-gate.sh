#!/usr/bin/env bash
# Runs the full gate on a fleet host from the pushed branch. Usage: remote-gate.sh <host>
set -euo pipefail
host="$1"
ssh -o BatchMode=yes "$host" 'export PATH=/opt/homebrew/bin:$HOME/.cargo/bin:$HOME/.local/share/mise/shims:$PATH
cd ~/Developer/Mearman/tilefs && git pull -q --ff-only
command -v cargo-nextest >/dev/null || cargo install --locked cargo-nextest 2>&1 | tail -1
command -v just >/dev/null || brew install just 2>&1 | tail -1
just gate; echo GATE_EXIT=$?'
