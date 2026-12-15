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
- Peak resident memory on the same tree (410,003 entries once the unlocked directory's file is counted): `dust` 215 MB (about 525 bytes per entry), `gdu` v6.0.0 (Go) 39.2 to 39.9 MB (about 96 bytes per entry, 2.6 s wall observation), `tilefs scan` (release build, native bulk walker, full arena tree) 42.0 to 43.0 MB (about 102 bytes per entry, 2.2 to 2.4 s wall observation, 40009 system calls, 0.098 per entry). `dua aggregate` peaked at 10.7 MB, but it keeps no tree in that mode, so it is not comparable per entry (0.6 s wall observation).
- The tilefs figure includes the process baseline, the walker threads' buffers and the finished tree. The arena budget the plan asked for is therefore set against `gdu`: the tree itself must stay under gdu's per-entry figure, and the scan's peak is tracked by this table on each release.
- Totals agree: `tilefs scan` reports 2077257728 physical bytes, the spike's `getattrlistbulk` walker 2077253632 (the 4096-byte difference is the file inside the previously locked directory, now readable).
