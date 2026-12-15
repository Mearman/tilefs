//! Parallel scan: workers read directories, one builder thread owns the tree.

use crate::entry::{EntryFlags, Kind, RawEntry};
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
    pub directories_read: u64,
    pub syscalls: u64,
    pub mount_points_skipped: u64,
    pub hard_link_duplicates: u64,
}

pub struct Scan {
    pub tree: Tree,
    pub unreadable: Vec<Unreadable>,
    pub stats: ScanStats,
}

type Task = (NodeId, PathBuf);
type Done = (NodeId, PathBuf, io::Result<Vec<RawEntry>>);

fn worker(walker: &dyn Walker, tasks: &crossbeam_channel::Receiver<Task>, done: &Sender<Done>) {
    while let Ok((id, path)) = tasks.recv() {
        let result = walker.read_dir(&path);
        if done.send((id, path, result)).is_err() {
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
    let root_dev = walker.device_of(root)?;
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

    let (task_tx, task_rx) = unbounded::<Task>();
    let (done_tx, done_rx) = unbounded::<Done>();
    task_tx
        .send((Tree::ROOT, root.to_path_buf()))
        .expect("receiver alive");
    let mut outstanding = 1usize;

    std::thread::scope(|s| {
        let handles: Vec<_> = (0..opts.threads.max(1))
            .map(|_| {
                let rx = task_rx.clone();
                let tx = done_tx.clone();
                s.spawn(move || worker(walker, &rx, &tx))
            })
            .collect();
        drop(done_tx);
        while outstanding > 0 {
            // A worker that panicked never reports its task, so a plain `recv` would wait
            // forever: poll, and fail loudly as soon as any worker has exited early.
            let (id, path, result) = loop {
                match done_rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    Ok(done) => break done,
                    Err(_) => assert!(
                        handles.iter().all(|h| !h.is_finished()),
                        "a scan worker exited while directories were outstanding"
                    ),
                }
            };
            outstanding -= 1;
            stats.directories_read += 1;
            let mut entries = match result {
                Ok(e) => e,
                Err(e) => {
                    unreadable.push(Unreadable {
                        path: path.to_string_lossy().into_owned(),
                        errno: e.raw_os_error().unwrap_or(-1),
                    });
                    continue;
                }
            };
            entries.sort_by(|a, b| a.name.cmp(&b.name));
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
                    } else if opts.cross_filesystems || allowed.contains(&e.dev) {
                        true
                    } else {
                        flags.0 |= EntryFlags::MOUNT_SKIPPED;
                        stats.mount_points_skipped += 1;
                        false
                    }
                };
                let dataless = flags.has(EntryFlags::DATALESS);
                let physical = if dataless { 0 } else { e.physical };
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
                    task_tx
                        .send((nid, path.join(os_name(&e.name))))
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
