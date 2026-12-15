//! The plan's rescan acceptance checks, each pass or fail in work done (directories and calls),
//! never in time: fraction-of-change, a churn sequence, and a property test of equivalence.

use proptest::prelude::*;
use std::path::PathBuf;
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

fn fx(files: u64) -> Fx {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("t");
    let dirs = generate(
        &root,
        &Params {
            files,
            files_per_dir: 5,
            specials: false,
            ..Params::default()
        },
    )
    .unwrap();
    age_tree(&root, 7200).unwrap();
    Fx {
        store: t.path().join("store"),
        _t: t,
        root,
        dirs,
    }
}

fn rescan(f: &Fx, mode: Mode) -> Scan {
    let store = Store::open(&f.store, &f.root).unwrap();
    let opts = ScanOptions {
        threads: 4,
        ..ScanOptions::default()
    };
    scan_incremental(
        &PortableWalker::default(),
        &f.root,
        &opts,
        &Incremental {
            store: &store,
            mode,
            scope: Scope::All,
        },
    )
    .unwrap()
}

/// Every change gets a distinct, old modification time for the directory, as a real change that
/// happened some time ago would have, so no rescan reads it as too recent to trust.
struct Clock(u64);

impl Clock {
    fn stamp(&mut self, dir: &std::path::Path) {
        self.0 += 1;
        set_dir_mtime(dir, SystemTime::now() - Duration::from_secs(3600 + self.0)).unwrap();
    }
}

fn touch_dir(dir: &std::path::Path, name: &str, clock: &mut Clock) {
    std::fs::write(dir.join(name), vec![9u8; 2000]).unwrap();
    clock.stamp(dir);
}

#[test]
fn rescan_rereads_no_more_than_the_changed_fraction_plus_ancestors() {
    let f = fx(1000);
    let first = rescan(&f, Mode::Fast);
    let total = first.stats.directories_read;
    for percent in [1u64, 10] {
        let k = usize::try_from((total * percent / 100).max(1)).unwrap();
        let mut clock = Clock(percent * 1000);
        for (i, d) in f.dirs.iter().take(k).enumerate() {
            touch_dir(d, &format!("churn-{percent}-{i}"), &mut clock);
        }
        let r = rescan(&f, Mode::Fast);
        // Adding a file changes only its own directory, so the bound is the changed directories
        // themselves, which is the fraction f of the tree, with no ancestor re-read.
        assert_eq!(
            r.stats.directories_read as usize, k,
            "{percent}% of {total} directories changed"
        );
        assert_eq!(r.stats.directories_reused + r.stats.directories_read, total);
        assert!(
            r.stats.directories_read * 100 <= total * percent + 100,
            "re-read fraction exceeds {percent}%"
        );
    }
}

#[test]
fn a_renamed_directory_rereads_only_its_parent() {
    let f = fx(400);
    let first = rescan(&f, Mode::Fast);
    let leaf = f
        .dirs
        .iter()
        .rev()
        .find(|d| {
            *d != &f.root
                && std::fs::read_dir(d)
                    .unwrap()
                    .flatten()
                    .all(|e| !e.file_type().unwrap().is_dir())
        })
        .unwrap()
        .clone();
    let parent = leaf.parent().unwrap().to_path_buf();
    std::fs::rename(&leaf, parent.join("renamed-leaf")).unwrap();
    Clock(50).stamp(&parent);
    let r = rescan(&f, Mode::Fast);
    // The parent's listing changed. The renamed directory is a new path, so it is read once;
    // nothing else is.
    assert_eq!(r.stats.directories_read, 2);
    assert_eq!(r.stats.segments_removed, 1);
    assert_eq!(
        r.stats.directories_reused + r.stats.directories_read,
        first.stats.directories_read
    );
}

#[test]
fn validation_work_over_twenty_churn_rounds_never_grows() {
    let f = fx(600);
    let first = rescan(&f, Mode::Fast);
    let total = first.stats.directories_read;
    let hot: Vec<&PathBuf> = f.dirs.iter().take(4).collect();
    let mut clock = Clock(0);
    let mut per_round = Vec::new();
    for round in 0..20 {
        for (i, d) in hot.iter().enumerate() {
            touch_dir(d, &format!("round-{round}-{i}"), &mut clock);
        }
        // What re-reading the hot directories must cost this round: the portable walker pays two
        // calls per listing and one per entry in it. Everything else the rescan does is one stat
        // per directory plus the root's filesystem check.
        let hot_reads: u64 = hot
            .iter()
            .map(|d| 2 + std::fs::read_dir(d).unwrap().count() as u64)
            .sum();
        let r = rescan(&f, Mode::Fast);
        per_round.push((
            r.stats.directories_read,
            r.stats.directories_stat_checked,
            r.stats.syscalls,
            hot_reads,
        ));
    }
    for (read, stat_checks, calls, hot_reads) in &per_round {
        assert_eq!(
            *read as usize,
            hot.len(),
            "only the churned directories are re-read, every round"
        );
        assert_eq!(
            *stat_checks, total,
            "validating the rest costs one stat per directory, every round"
        );
        assert_eq!(
            *calls,
            total + 1 + hot_reads,
            "no call beyond validation and the churned listings"
        );
    }
    // The validation share of the work (everything except re-reading what changed) is constant,
    // hence non-increasing, over the sequence.
    let validation: Vec<u64> = per_round
        .iter()
        .map(|(_, _, calls, hot_reads)| calls - hot_reads)
        .collect();
    assert!(
        validation.windows(2).all(|w| w[1] <= w[0]),
        "validation work grew: {validation:?}"
    );
    // A rescan is cheaper than the first read of the tree, and re-reads under half the directories.
    assert!(
        per_round[0].2 < first.stats.syscalls,
        "a rescan must cost fewer calls than the first scan"
    );
    assert!(per_round.iter().all(|(read, ..)| *read < total / 2));
}

#[derive(Clone, Debug)]
enum Op {
    AddFile { dir: usize, size: usize },
    RemoveFile { dir: usize },
    AddDir { dir: usize },
    RemoveLeaf,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..40, 1usize..6000).prop_map(|(dir, size)| Op::AddFile { dir, size }),
        (0usize..40).prop_map(|dir| Op::RemoveFile { dir }),
        (0usize..40).prop_map(|dir| Op::AddDir { dir }),
        Just(Op::RemoveLeaf),
    ]
}

fn is_leaf(d: &std::path::Path) -> bool {
    std::fs::read_dir(d).is_ok_and(|rd| rd.flatten().all(|e| !e.file_type().unwrap().is_dir()))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// After any sequence of changes, an incremental rescan equals a fresh scan of the same
    /// filesystem, in fast mode (structure changes only here, which is what fast mode promises)
    /// and in exact mode.
    #[test]
    fn incremental_equals_fresh_after_any_change_sequence(ops in proptest::collection::vec(op(), 1..12), exact in any::<bool>()) {
        let f = fx(200);
        rescan(&f, Mode::Fast);
        let mut clock = Clock(1);
        let mut live: Vec<PathBuf> = f.dirs.clone();
        for (n, op) in ops.iter().enumerate() {
            match op {
                Op::AddFile { dir, size } => {
                    let d = &live[dir % live.len()];
                    std::fs::write(d.join(format!("p{n}")), vec![3u8; *size]).unwrap();
                    clock.stamp(d);
                }
                Op::RemoveFile { dir } => {
                    let d = live[dir % live.len()].clone();
                    if let Some(e) = std::fs::read_dir(&d).unwrap().flatten().find(|e| e.file_type().unwrap().is_file()) {
                        std::fs::remove_file(e.path()).unwrap();
                        clock.stamp(&d);
                    }
                }
                Op::AddDir { dir } => {
                    let d = live[dir % live.len()].clone();
                    let nd = d.join(format!("q{n}"));
                    std::fs::create_dir(&nd).unwrap();
                    std::fs::write(nd.join("inner"), vec![4u8; 700]).unwrap();
                    clock.stamp(&nd);
                    clock.stamp(&d);
                    live.push(nd);
                }
                Op::RemoveLeaf => {
                    if let Some(i) = (1..live.len()).rev().find(|&i| live[i].exists() && is_leaf(&live[i])) {
                        let leaf = live.remove(i);
                        let parent = leaf.parent().unwrap().to_path_buf();
                        std::fs::remove_dir_all(&leaf).unwrap();
                        clock.stamp(&parent);
                    }
                }
            }
        }
        let inc = rescan(&f, if exact { Mode::Exact } else { Mode::Fast });
        let fresh = scan(&PortableWalker::default(), &f.root, &ScanOptions::default()).unwrap();
        prop_assert!(diff(&inc.tree, &fresh.tree).is_empty());
        prop_assert_eq!(inc.tree.node(Tree::ROOT).physical, fresh.tree.node(Tree::ROOT).physical);
        prop_assert_eq!(inc.stats.entries, fresh.stats.entries);
    }
}
