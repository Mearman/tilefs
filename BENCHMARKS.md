# Benchmarks

Figures are work done (system calls, bytes), measured on a lightly loaded fleet host with one seeded fixture tree. Wall-clock appears only as a labelled observation. Regenerate with `spikes/m0/run.sh`; milestone 1 replaces the spike with the project's own harness.

## Milestone 0 baseline

Fixture: `spikes/m0` generator, seed 20261215, 400000 files in 10000 directories (410002 entries counting directories and special entries), including one hard link, one symlink and one directory with mode 0. Host: a 16-core Apple silicon Mac on macOS 27.0.1, APFS, 13% disk used.

| Walker | Entries | System calls | Calls per entry | Peak RSS | Wall (observation) |
|---|---|---|---|---|---|
| `lstat` per entry (`std` style) | 410002 | 430005 | 1.049 | 2.4 MB | 3.0 to 3.4 s |
| `getattrlistbulk` | 410002 | 30004 | 0.073 | 2.2 to 2.3 MB | 1.0 s |

Peak RSS for the spike walkers excludes any tree (they only count). Both walkers returned identical totals: 2077253632 physical bytes and 875825232 logical bytes, one unreadable directory, so the bulk walker agrees with the `lstat` walker on this tree. `du -sk` reports 2028568 KiB for the same tree.

Findings that set the design:
- `getattrlistbulk` makes about 14 times fewer calls per entry than `lstat` (0.073 against 1.049) and is about 3 times faster on this tree, in one buffer of 256 KiB per directory.
- `ATTR_DIR_ALLOCSIZE` returned zero for the fixture's root directory on APFS: it is not a usable recursive size, so directory sizes are summed from entries (decision D3).
- Peak RSS of other tools on the same tree: `dust` 215 MB (about 525 bytes per entry), `dua aggregate` 10.7 MB (it does not keep a tree in this mode, so it is not a comparable per-entry figure). The project's tree budget for the arena (`tilefs-core`) is set against dust's figure and is recorded here once the first scan measures it.
- `gdu` was not measured: the `gdu` on the host's PATH is GNU `du` from coreutils, not the Go tool. Install the Go tool under a different name and add it to `run.sh` before the budget is final.
