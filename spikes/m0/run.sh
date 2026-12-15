#!/usr/bin/env bash
# Milestone 0 baseline: builds the spike, generates a seeded fixture and measures
# the spike's two walkers plus dua, dust and gdu on the same tree. Run on a fleet host.
set -euo pipefail
FILES="${FILES:-400000}"
SEED="${SEED:-20261215}"
W="$PWD"
FIX="$W/fixture"
OUT="$W/results"
mkdir -p "$OUT"
cargo build --release --manifest-path "$W/Cargo.toml" 2>&1 | tail -2
S="$W/target/release/tilefs-spike-m0"
if [ ! -d "$FIX" ]; then "$S" gen "$FIX" "$SEED" "$FILES" | tee "$OUT/gen.json"; fi
# Remove the unreadable directory's mode restriction at the end (cleanup), not before scanning.
for crate in dua-cli du-dust; do CARGO_INSTALL_ROOT="$W/tools" cargo install --locked "$crate" 2>&1 | tail -1; done
export PATH="$W/tools/bin:$PATH"
{ echo "{\"host\":\"$(hostname -s)\",\"os\":\"$(sw_vers -productVersion 2>/dev/null || uname -sr)\",\"cpus\":$(sysctl -n hw.ncpu),\"files_requested\":$FILES,\"seed\":$SEED}"; } > "$OUT/env.json"
"$S" dirprobe "$FIX" | tee "$OUT/dirprobe.json"
for i in 1 2 3; do
  "$S" lstat "$FIX" >> "$OUT/lstat.jsonl"
  "$S" bulk "$FIX" >> "$OUT/bulk.jsonl"
done
for tool in "dua $FIX" "dust -d 0 $FIX" "gdu -n -p -s $FIX"; do
  name="${tool%% *}"
  /usr/bin/time -l $tool > "$OUT/$name.stdout" 2> "$OUT/$name.time" || true
done
du -sk "$FIX" > "$OUT/du.txt" 2>/dev/null || true
chmod 755 "$FIX"/locked 2>/dev/null || find "$FIX" -name locked -exec chmod 755 {} +
echo done
