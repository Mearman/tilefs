//! The platform boundary: one trait, a portable implementation and the native ones.

use crate::entry::{EntryFlags, Kind, RawEntry};
use std::io;
use std::path::Path;

/// Reads directories and reports the cost it paid, so scans can state work done.
///
/// Implementations must not follow symlinks and must report per-entry failures in
/// [`RawEntry::error`] rather than failing the whole directory.
pub trait Walker: Send + Sync {
    /// Reads every entry of `dir`. An `Err` means the directory itself could not be listed.
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<RawEntry>>;

    /// The device id of `path` (the filesystem it is on), without following a final symlink.
    fn device_of(&self, path: &Path) -> io::Result<u64>;

    /// Metadata of `path` itself (never following a final symlink) as an entry with an empty name.
    fn stat(&self, path: &Path) -> io::Result<RawEntry>;

    /// Total system calls made through this walker so far (the unit scans report work in).
    fn syscalls(&self) -> u64;
}

/// The best walker for the platform this binary was built for.
pub fn native_walker() -> Box<dyn Walker> {
    #[cfg(target_os = "macos")]
    {
        Box::new(crate::macos::BulkWalker::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(PortableWalker::default())
    }
}

/// `std::fs` based walker that works on every platform, one `lstat` per entry.
///
/// It is the correctness oracle for the native walkers and the only walker on platforms
/// without one.
#[derive(Default)]
pub struct PortableWalker {
    calls: std::sync::atomic::AtomicU64,
}

impl PortableWalker {
    fn bump(&self, n: u64) {
        self.calls
            .fetch_add(n, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(unix)]
fn name_bytes(n: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    n.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn name_bytes(n: &std::ffi::OsStr) -> Vec<u8> {
    n.to_string_lossy().into_owned().into_bytes()
}

impl Walker for PortableWalker {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<RawEntry>> {
        self.bump(2); // open and the first listing batch; later batches are not observable here
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = name_bytes(&entry.file_name());
            self.bump(1);
            match std::fs::symlink_metadata(entry.path()) {
                Ok(md) => out.push(entry_from_metadata(name, &md)),
                Err(e) => out.push(RawEntry {
                    name,
                    kind: Kind::Other,
                    physical: 0,
                    logical: 0,
                    dev: 0,
                    id: 0,
                    nlink: 1,
                    flags: EntryFlags::default(),
                    mtime: 0,
                    error: Some(e.raw_os_error().unwrap_or(-1)),
                }),
            }
        }
        Ok(out)
    }

    fn device_of(&self, path: &Path) -> io::Result<u64> {
        self.bump(1);
        device_id(&std::fs::symlink_metadata(path)?)
    }

    fn stat(&self, path: &Path) -> io::Result<RawEntry> {
        self.bump(1);
        Ok(entry_from_metadata(
            Vec::new(),
            &std::fs::symlink_metadata(path)?,
        ))
    }

    fn syscalls(&self) -> u64 {
        self.calls.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(unix)]
fn device_id(md: &std::fs::Metadata) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(md.dev())
}

#[cfg(not(unix))]
fn device_id(_md: &std::fs::Metadata) -> io::Result<u64> {
    // std exposes no volume serial on this platform; the Windows walker supplies it.
    Ok(0)
}

#[cfg(unix)]
pub(crate) fn entry_from_metadata(name: Vec<u8>, md: &std::fs::Metadata) -> RawEntry {
    use std::os::unix::fs::MetadataExt;
    let ft = md.file_type();
    let kind = if ft.is_dir() {
        Kind::Dir
    } else if ft.is_symlink() {
        Kind::Symlink
    } else if ft.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    // Only regular files carry bytes: a directory's own size is metadata, not content, and the
    // native walkers do not report it either.
    let is_file = kind == Kind::File;
    RawEntry {
        name,
        kind,
        physical: if is_file { md.blocks() * 512 } else { 0 },
        logical: if is_file { md.len() } else { 0 },
        dev: md.dev(),
        id: md.ino(),
        nlink: u32::try_from(md.nlink()).unwrap_or(u32::MAX),
        flags: EntryFlags::default(),
        mtime: md.mtime(),
        error: None,
    }
}

#[cfg(not(unix))]
pub(crate) fn entry_from_metadata(name: Vec<u8>, md: &std::fs::Metadata) -> RawEntry {
    let ft = md.file_type();
    let kind = if ft.is_dir() {
        Kind::Dir
    } else if ft.is_symlink() {
        Kind::Symlink
    } else if ft.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    RawEntry {
        name,
        kind,
        // std has no allocation size on this platform; the logical length is the portable
        // lower bound until the native Windows walker supplies AllocationSize.
        physical: if kind == Kind::File { md.len() } else { 0 },
        logical: if kind == Kind::File { md.len() } else { 0 },
        dev: 0,
        id: 0,
        nlink: 1,
        flags: EntryFlags::default(),
        mtime: 0,
        error: None,
    }
}
