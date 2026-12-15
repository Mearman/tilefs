//! Parallel scan: workers read directories, one builder thread owns the tree.

use crate::entry::{EntryFlags, Kind, RawEntry};
use crate::store::{Load, STORE_VERSION, Segment, Store};
use crate::tree::{NodeId, NodeInit, Tree};
use crate::walker::Walker;
use crossbeam_channel::{Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ScanOptions {
    pub threads: usize,
    /// Descend into directories on other filesystems (mount points).
    pub cross_filesystems: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            threads: std::thread::available_parallelism().map_or(4, usize::from),
            cross_filesystems: false,
        }
    }
}

/// A path the scan could not read, with the platform error code. Reported as data, never dropped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unreadable {
    pub path: String,
    pub errno: i32,
}

/// Work done by a scan, the unit performance is reported in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanStats {
    pub entries: u64,
    /// Directories listed through the walker.
    pub directories_read: u64,
    /// Directories whose stored listing was reused after a stat showed them unchanged.
    pub directories_reused: u64,
    /// Directories taken from the store without any filesystem call (outside the rescan scope).
    pub directories_frozen: u64,
    /// `stat` calls made only to validate a stored listing or read a directory's own mtime.
    pub directories_stat_checked: u64,
    /// Segments written because a listing or mtime changed.
    pub segments_written: u64,
    /// Segments that failed their checksum and were treated as missing.
    pub segments_corrupt: u64,
    /// Segments deleted because their directory no longer exists.
    pub segments_removed: u64,
    pub syscalls: u64,
    pub mount_points_skipped: u64,
    pub hard_link_duplicates: u64,
}

/// How a rescan decides that a stored directory listing is still true.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Trust a directory's mtime: exact for structure (entries added, removed or renamed), may
    /// miss a file that grew in place, because that does not change its directory's mtime.
    Fast,
    /// List every directory and compare: sees in-place growth, costs a listing per directory.
    Exact,
}

/// Which directories a rescan revalidates; the rest come from the store untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The whole tree.
    All,
    /// This directory and everything below it, as a path relative to the scan root in name bytes
    /// joined by `/` (empty for the root).
    Under(Vec<u8>),
    /// Nothing: assemble the tree from the store without touching the filesystem.
    Nothing,
}

impl Scope {
    fn contains(&self, rel: &[u8]) -> bool {
        match self {
            Scope::All => true,
            Scope::Nothing => false,
            Scope::Under(s) => {
                s.is_empty()
                    || rel == s.as_slice()
                    || (rel.starts_with(s) && rel.get(s.len()) == Some(&b'/'))
            }
        }
    }
}

/// A scan backed by a [`Store`]: unchanged directories are reused, changed ones rewritten.
pub struct Incremental<'a> {
    pub store: &'a Store,
    pub mode: Mode,
    pub scope: Scope,
}

pub struct Scan {
    pub tree: Tree,
    pub unreadable: Vec<Unreadable>,
    pub stats: ScanStats,
}

type Task = (NodeId, PathBuf, Vec<u8>);

enum How {
    Read,
    Reused,
    Frozen,
}

struct Outcome {
    result: io::Result<Vec<RawEntry>>,
    how: How,
    stat_checks: u64,
    wrote: bool,
    corrupt: bool,
    store_error: Option<io::Error>,
}

type Done = (NodeId, PathBuf, Vec<u8>, Outcome);

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn read_sorted(walker: &dyn Walker, path: &Path) -> io::Result<Vec<RawEntry>> {
    let mut entries = walker.read_dir(path)?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

fn outcome(result: io::Result<Vec<RawEntry>>, how: How) -> Outcome {
    Outcome {
        result,
        how,
        stat_checks: 0,
        wrote: false,
        corrupt: false,
        store_error: None,
    }
}

/// Produces one directory's entries, from the store when its record proves them current.
fn process(walker: &dyn Walker, inc: Option<&Incremental>, path: &Path, rel: &[u8]) -> Outcome {
    let Some(inc) = inc else {
        return outcome(read_sorted(walker, path), How::Read);
    };
    let stored = inc.store.load(rel);
    let corrupt = matches!(stored, Load::Corrupt);
    let found = match stored {
        Load::Found(seg) => Some(seg),
        _ => None,
    };
    let mut out = if !inc.scope.contains(rel) {
        match &found {
            Some(seg) => {
                return Outcome {
                    corrupt,
                    ..outcome(Ok(seg.entries.clone()), How::Frozen)
                };
            }
            None if inc.scope == Scope::Nothing => {
                return Outcome {
                    corrupt,
                    ..outcome(Err(io::Error::other("directory not in store")), How::Frozen)
                };
            }
            None => outcome(Ok(Vec::new()), How::Read),
        }
    } else {
        outcome(Ok(Vec::new()), How::Read)
    };
    out.corrupt = corrupt;
    let stat = match walker.stat(path) {
        Ok(st) => st,
        Err(e) => {
            return Outcome {
                result: Err(e),
                ..out
            };
        }
    };
    out.stat_checks = 1;
    if let Some(seg) = &found
        && inc.mode == Mode::Fast
        && seg.trustworthy()
        && seg.dir_mtime == stat.mtime
    {
        out.result = Ok(found.expect("matched Some above").entries);
        out.how = How::Reused;
        return out;
    }
    let scanned_at = now_secs();
    let entries = match read_sorted(walker, path) {
        Ok(e) => e,
        Err(e) => {
            return Outcome {
                result: Err(e),
                ..out
            };
        }
    };
    let unchanged = found
        .as_ref()
        .is_some_and(|seg| seg.entries == entries && seg.dir_mtime == stat.mtime);
    if !unchanged {
        let seg = Segment {
            store_version: STORE_VERSION,
            rel: rel.to_vec(),
            dir_mtime: stat.mtime,
            scanned_at,
            entries,
        };
        match inc.store.save(&seg) {
            Ok(()) => out.wrote = true,
            Err(e) => out.store_error = Some(e),
        }
        out.result = Ok(seg.entries);
    } else {
        out.result = Ok(entries);
    }
    out
}

fn worker(
    walker: &dyn Walker,
    inc: Option<&Incremental>,
    tasks: &crossbeam_channel::Receiver<Task>,
    done: &Sender<Done>,
) {
    while let Ok((id, path, rel)) = tasks.recv() {
        let out = process(walker, inc, &path, &rel);
        if done.send((id, path, rel, out)).is_err() {
            return;
        }
    }
}

/// Scans `root` and returns the finished tree.
///
/// Directory order of arrival depends on thread timing, so the result is made deterministic
/// afterwards: entries within a directory are sorted by name bytes and hard-link ownership is
/// decided in sorted depth-first order, never by which thread read a link first.
///
/// # Errors
/// Fails only when `root` itself cannot be examined; every deeper failure is returned in
/// [`Scan::unreadable`].
pub fn scan(walker: &dyn Walker, root: &Path, opts: &ScanOptions) -> io::Result<Scan> {
    run(walker, root, opts, None)
}

/// Scans `root` through a store, reusing what is still true and rewriting what changed.
///
/// With [`Scope::All`] and no store failure, segments of directories that no longer exist are
/// removed.
///
/// # Errors
/// As [`scan`], and any failure to write the store.
pub fn scan_incremental(
    walker: &dyn Walker,
    root: &Path,
    opts: &ScanOptions,
    inc: &Incremental,
) -> io::Result<Scan> {
    run(walker, root, opts, Some(inc))
}

fn run(
    walker: &dyn Walker,
    root: &Path,
    opts: &ScanOptions,
    inc: Option<&Incremental>,
) -> io::Result<Scan> {
    let root_dev = if inc.is_some_and(|i| i.scope == Scope::Nothing) {
        0
    } else {
        walker.device_of(root)?
    };
    let mut tree = Tree::default();
    let root_name = root.as_os_str().to_string_lossy().into_owned();
    tree.push(
        root_name.as_bytes(),
        0,
        NodeInit {
            kind: Kind::Dir,
            flags: EntryFlags::default(),
            mtime: 0,
            physical: 0,
            logical: 0,
        },
    );

    let mut allowed: HashSet<u64> = HashSet::from([root_dev]);
    let mut unreadable = Vec::new();
    let mut stats = ScanStats::default();
    let mut link_keys: HashMap<NodeId, (u64, u64)> = HashMap::new();
    let mut live: HashSet<Vec<u8>> = HashSet::new();
    let mut store_error: Option<io::Error> = None;

    let (task_tx, task_rx) = unbounded::<Task>();
    let (done_tx, done_rx) = unbounded::<Done>();
    task_tx
        .send((Tree::ROOT, root.to_path_buf(), Vec::new()))
        .expect("receiver alive");
    let mut outstanding = 1usize;

    std::thread::scope(|s| {
        let handles: Vec<_> = (0..opts.threads.max(1))
            .map(|_| {
                let rx = task_rx.clone();
                let tx = done_tx.clone();
                s.spawn(move || worker(walker, inc, &rx, &tx))
            })
            .collect();
        drop(done_tx);
        while outstanding > 0 {
            // A worker that panicked never reports its task, so a plain `recv` would wait
            // forever: poll, and fail loudly as soon as any worker has exited early.
            let (id, path, rel, out) = loop {
                match done_rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    Ok(done) => break done,
                    Err(_) => assert!(
                        handles.iter().all(|h| !h.is_finished()),
                        "a scan worker exited while directories were outstanding"
                    ),
                }
            };
            outstanding -= 1;
            match out.how {
                How::Read => stats.directories_read += 1,
                How::Reused => stats.directories_reused += 1,
                How::Frozen => stats.directories_frozen += 1,
            }
            stats.directories_stat_checked += out.stat_checks;
            stats.segments_written += u64::from(out.wrote);
            stats.segments_corrupt += u64::from(out.corrupt);
            if store_error.is_none() {
                store_error = out.store_error;
            }
            live.insert(rel.clone());
            let entries = match out.result {
                Ok(e) => e,
                Err(e) => {
                    unreadable.push(Unreadable {
                        path: path.to_string_lossy().into_owned(),
                        errno: e.raw_os_error().unwrap_or(-1),
                    });
                    continue;
                }
            };
            let first = NodeId::try_from(tree.nodes.len()).expect("more than u32::MAX entries");
            for e in &entries {
                if let Some(code) = e.error {
                    unreadable.push(Unreadable {
                        path: path.join(os_name(&e.name)).to_string_lossy().into_owned(),
                        errno: code,
                    });
                }
                let mut flags = e.flags;
                let descend = e.kind == Kind::Dir && e.error.is_none() && {
                    if flags.has(EntryFlags::FIRMLINK) {
                        allowed.insert(e.dev);
                        true
                    } else if opts.cross_filesystems || allowed.contains(&e.dev) || root_dev == 0 {
                        true
                    } else {
                        flags.0 |= EntryFlags::MOUNT_SKIPPED;
                        stats.mount_points_skipped += 1;
                        false
                    }
                };
                let physical = if flags.has(EntryFlags::DATALESS) {
                    0
                } else {
                    e.physical
                };
                let nid = tree.push(
                    &e.name,
                    id,
                    NodeInit {
                        kind: e.kind,
                        flags,
                        mtime: e.mtime,
                        physical,
                        logical: e.logical,
                    },
                );
                if e.kind == Kind::File && e.nlink > 1 {
                    link_keys.insert(nid, (e.dev, e.id));
                }
                if descend {
                    outstanding += 1;
                    let mut child_rel = rel.clone();
                    if !child_rel.is_empty() {
                        child_rel.push(b'/');
                    }
                    child_rel.extend_from_slice(&e.name);
                    task_tx
                        .send((nid, path.join(os_name(&e.name)), child_rel))
                        .expect("workers alive");
                }
            }
            let n = &mut tree.nodes[id as usize];
            n.first_child = first;
            n.child_count = u32::try_from(entries.len()).expect("directory over u32::MAX entries");
            stats.entries += entries.len() as u64;
        }
        drop(task_tx);
    });

    if let Some(e) = store_error {
        return Err(e);
    }
    if let Some(inc) = inc
        && inc.scope == Scope::All
    {
        stats.segments_removed = inc.store.retain(&live)?;
    }
    stats.hard_link_duplicates = dedupe_hard_links(&mut tree, &link_keys);
    tree.finish();
    unreadable.sort_by(|a, b| a.path.cmp(&b.path));
    stats.syscalls = walker.syscalls();
    Ok(Scan {
        tree,
        unreadable,
        stats,
    })
}

/// Zeroes the bytes of every hard link after the first in sorted depth-first order.
fn dedupe_hard_links(tree: &mut Tree, keys: &HashMap<NodeId, (u64, u64)>) -> u64 {
    if keys.is_empty() {
        return 0;
    }
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut dupes = 0;
    let mut stack = vec![Tree::ROOT];
    while let Some(id) = stack.pop() {
        if let Some(key) = keys.get(&id)
            && !seen.insert(*key)
        {
            let n = &mut tree.nodes[id as usize];
            n.own_physical = 0;
            n.physical = 0;
            n.flags.0 |= EntryFlags::LINK_DUPLICATE;
            dupes += 1;
        }
        // Children are sorted by name; push in reverse so the smallest name pops first.
        for c in tree.children(id).rev() {
            stack.push(c);
        }
    }
    dupes
}

#[cfg(unix)]
fn os_name(b: &[u8]) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(b.to_vec())
}

#[cfg(not(unix))]
fn os_name(b: &[u8]) -> std::ffi::OsString {
    String::from_utf8_lossy(b).into_owned().into()
}
