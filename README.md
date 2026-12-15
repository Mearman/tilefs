# tilefs

Disk usage that adds up. tilefs scans a directory tree on macOS, Linux or Windows, reports physical sizes with hard links counted once, and reconciles the total against what the volume says is used, listing every path it could not read instead of hiding it.

## Why another disk usage tool

The question is "what is on this disk, and does it add up to what the volume reports used". Answering it with the existing tools means combining several of them, because none covers all of it:

| Tool | Treemap | Headless, JSON, exit codes | Physical size, hard links, firmlinks | Reconciles to volume used | Unreadable paths as data | Persistent store | Cheap repeat rescans | Diff of two scans | macOS, Linux, Windows |
|---|---|---|---|---|---|---|---|---|---|
| [GrandPerspective](https://grandperspectiv.sourceforge.net/HelpDocumentation/HowToIdentifyMiscellaneousUsedSpace.html) | yes (GUI) | no | physical size, hard links once, firmlink hard-coded by name | yes, as a rectangle | partly | gzip XML | FSEvents refresh | manual | macOS only |
| [dua-cli](https://github.com/Byron/dua-cli) | no | partly | clone-aware, firmlink flag | no | partly | binary snapshot | no | no | yes |
| [dust](https://github.com/bootandy/dust) | no | partly | inode de-duplication | no | no | no | no | no | yes |
| [gdu](https://github.com/dundee/gdu) | no | JSON export | partly | no | no | SQLite or Badger | no | no | yes |
| [diskonaut](https://github.com/imsnif/diskonaut) | yes (TUI) | no | no | no | no | no | no | no | yes |
| [ncdu](https://dev.yorhel.nl/ncdu/jsonfmt) | no | JSON export | hard links via `nlink` | no | partly | JSON | no | no | yes |
| tilefs | planned (TUI) | yes | yes | yes | yes | yes | yes (directory pruning; journals planned) | yes | yes |

Rows marked planned are tracked in `docs/claims.toml`, which maps every capability tilefs claims for itself to the test that proves it, and CI fails when a claimed capability has no passing proof.

No tool both draws a treemap and runs headless, none reconciles its total to the volume's used space, and none is built to make repeat rescans cheaper. Use dua-cli if you want the fastest interactive list view today, and GrandPerspective if you want a native macOS GUI.

## Install

Each release attaches installers and standalone binaries with a `SHA256SUMS` file: a macOS pkg and dmg, Linux deb and rpm, a Windows msi, and a single executable per platform that runs with no installer (Linux binaries are statically linked). The macOS binary is signed ad hoc, not notarised.

```sh
brew tap Mearman/tilefs https://github.com/Mearman/tilefs && brew trust mearman/tilefs && brew install --cask tilefs
scoop bucket add tilefs https://github.com/Mearman/tilefs && scoop install tilefs
```

## Use

```sh
tilefs scan /path --json     # totals, reconciliation, unreadable paths
tilefs top /path -c 20       # largest files by physical size
tilefs dirs /path -c 20      # largest directories
tilefs report /path          # reconcile against the volume
tilefs rescan /path --store S [--exact] [--only REL]   # reuse what is still true, rewrite what changed
tilefs diff A B              # files that differ between two stores
```

Exit codes: 0 clean, 1 failure, 2 usage, 3 completed with unreadable paths.

## Licence

MIT OR Apache-2.0.
