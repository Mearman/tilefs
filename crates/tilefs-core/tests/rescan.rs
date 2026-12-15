//! Acceptance checks for incremental rescans: each is pass or fail, in work done.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tilefs_core::{
    Incremental, Mode, PortableWalker, Scan, ScanOptions, Scope, Store, Tree, diff, scan,
    scan_incremental,
};
use tilefs_fixtures::{Params, age_tree, generate, set_dir_mtime};

struct Fx {
    _t: tempfile::TempDir,
    root: PathBuf,
    store: PathBuf,
    dirs: Vec<PathBuf>,
}

fn fx() -> Fx {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("t");
    let dirs = generate(
        &root,
        &Params {
            files: 400,
            files_per_dir: 8,
            ..Params::default()
        },
    )
    .unwrap();
    age_tree(&root, 3600).unwrap();
    let store = t.path().join("store");
    Fx {
        _t: t,
        root,
        store,
        dirs,
    }
}

fn run(f: &Fx, mode: Mode, scope: Scope) -> Scan {
    let store = Store::open(&f.store, &f.root).unwrap();
    let w = PortableWalker::default();
    let opts = ScanOptions {
        threads: 4,
        ..ScanOptions::default()
    };
    scan_incremental(
        &w,
        &f.root,
        &opts,
        &Incremental {
            store: &store,
            mode,
            scope,
        },
    )
    .unwrap()
}

/// Adds a file to `dir`, then puts the directory's mtime back into the past as a real, older
/// change would have left it.
fn add_file(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), vec![7u8; 3000]).unwrap();
    set_dir_mtime(dir, SystemTime::now() - Duration::from_secs(1800)).unwrap();
}

#[test]
fn no_change_rescan_checks_directories_not_entries() {
    let f = fx();
    let first = run(&f, Mode::Fast, Scope::All);
    let dirs = first.stats.directories_read;
    assert_eq!(first.stats.segments_written, dirs);
    let second = run(&f, Mode::Fast, Scope::All);
    assert_eq!(second.stats.directories_read, 0);
    assert_eq!(second.stats.directories_reused, dirs);
    assert_eq!(second.stats.directories_stat_checked, dirs);
    assert_eq!(second.stats.segments_written, 0);
    // The walker is new per run, so its count is this run's work: one stat per directory plus the
    // one that identifies the root's filesystem. No entry is touched.
    assert_eq!(second.stats.syscalls, dirs + 1);
    assert_eq!(
        first.tree.node(Tree::ROOT).physical,
        second.tree.node(Tree::ROOT).physical
    );
}

#[test]
fn rescan_rereads_only_changed_directories() {
    let f = fx();
    let first = run(&f, Mode::Fast, Scope::All);
    let dirs = first.stats.directories_read;
    add_file(&f.dirs[3], "new-file");
    add_file(&f.dirs[9], "another-new-file");
    let second = run(&f, Mode::Fast, Scope::All);
    assert_eq!(second.stats.directories_read, 2);
    assert_eq!(second.stats.directories_reused, dirs - 2);
    assert_eq!(second.stats.segments_written, 2);
    assert_eq!(
        second.tree.node(Tree::ROOT).physical,
        first.tree.node(Tree::ROOT).physical + 8192
    );
}

#[test]
fn incremental_result_equals_a_fresh_scan() {
    let f = fx();
    run(&f, Mode::Fast, Scope::All);
    add_file(&f.dirs[1], "a");
    add_file(&f.dirs[5], "b");
    std::fs::remove_file(f.dirs[7].join("f00000007")).ok();
    set_dir_mtime(&f.dirs[7], SystemTime::now() - Duration::from_secs(1700)).unwrap();
    let inc = run(&f, Mode::Fast, Scope::All);
    let fresh = scan(&PortableWalker::default(), &f.root, &ScanOptions::default()).unwrap();
    assert!(diff(&inc.tree, &fresh.tree).is_empty());
    assert_eq!(
        inc.tree.node(Tree::ROOT).physical,
        fresh.tree.node(Tree::ROOT).physical
    );
    assert_eq!(inc.stats.entries, fresh.stats.entries);
}

#[test]
fn subtree_rescan_leaves_other_directories_untouched() {
    let f = fx();
    let first = run(&f, Mode::Fast, Scope::All);
    let dirs = first.stats.directories_read;
    let target = &f.dirs[4];
    let rel = target
        .strip_prefix(&f.root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    add_file(target, "inside");
    let outside = f
        .dirs
        .iter()
        .find(|d| !d.starts_with(target) && *d != &f.root && !target.starts_with(d))
        .unwrap();
    add_file(outside, "outside");
    let second = run(&f, Mode::Fast, Scope::Under(rel.into_bytes()));
    assert_eq!(
        second.stats.directories_read, 1,
        "only the changed directory in scope is re-read"
    );
    assert!(second.stats.directories_frozen > 0);
    assert_eq!(
        second.stats.directories_frozen
            + second.stats.directories_reused
            + second.stats.directories_read,
        dirs
    );
    let names: Vec<String> = (0..second.tree.nodes.len() as u32)
        .map(|i| String::from_utf8_lossy(second.tree.name(i)).into_owned())
        .collect();
    assert!(names.contains(&"inside".to_owned()));
    assert!(
        !names.contains(&"outside".to_owned()),
        "a change outside the scope is not seen"
    );
}

#[test]
fn exact_sees_in_place_growth_that_fast_cannot() {
    let f = fx();
    let first = run(&f, Mode::Fast, Scope::All);
    let before = std::fs::metadata(&f.dirs[2]).unwrap().modified().unwrap();
    let victim = f.dirs[2]
        .read_dir()
        .unwrap()
        .flatten()
        .find(|e| e.file_type().unwrap().is_file())
        .unwrap()
        .path();
    {
        use std::io::Write;
        let mut h = std::fs::OpenOptions::new()
            .append(true)
            .open(&victim)
            .unwrap();
        h.write_all(&vec![1u8; 20_000]).unwrap();
    }
    // Put the directory's mtime back to exactly what is stored, as if the file grew without any
    // entry change.
    set_dir_mtime(&f.dirs[2], before).unwrap();
    let fast = run(&f, Mode::Fast, Scope::All);
    assert_eq!(
        fast.tree.node(Tree::ROOT).physical,
        first.tree.node(Tree::ROOT).physical
    );
    let exact = run(&f, Mode::Exact, Scope::All);
    assert!(exact.tree.node(Tree::ROOT).physical > first.tree.node(Tree::ROOT).physical);
    assert_eq!(exact.stats.directories_read, first.stats.directories_read);
}

#[test]
fn corrupt_segment_is_reread_and_counted() {
    let f = fx();
    run(&f, Mode::Fast, Scope::All);
    let seg = walk_files(&f.store.join("seg")).pop().unwrap();
    std::fs::write(&seg, b"garbage").unwrap();
    let second = run(&f, Mode::Fast, Scope::All);
    assert_eq!(second.stats.segments_corrupt, 1);
    assert_eq!(second.stats.directories_read, 1);
}

#[test]
fn removed_directory_drops_its_segment() {
    let f = fx();
    let first = run(&f, Mode::Fast, Scope::All);
    let leaf = f
        .dirs
        .iter()
        .rev()
        .find(|d| {
            std::fs::read_dir(d)
                .unwrap()
                .flatten()
                .all(|e| !e.file_type().unwrap().is_dir())
        })
        .unwrap()
        .clone();
    std::fs::remove_dir_all(&leaf).unwrap();
    let parent = leaf.parent().unwrap();
    set_dir_mtime(parent, SystemTime::now() - Duration::from_secs(1500)).unwrap();
    let second = run(&f, Mode::Fast, Scope::All);
    assert_eq!(second.stats.segments_removed, 1);
    assert!(
        second.stats.directories_read + second.stats.directories_reused
            < first.stats.directories_read + 1
    );
}

#[test]
fn a_store_for_another_root_is_refused() {
    let f = fx();
    run(&f, Mode::Fast, Scope::All);
    assert!(Store::open(&f.store, Path::new("/somewhere/else")).is_err());
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            out.extend(walk_files(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out.sort();
    out
}
