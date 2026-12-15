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
                Ok(md) => {
                    #[allow(unused_mut)]
                    let mut e = entry_from_metadata(name, &md);
                    #[cfg(windows)]
                    enrich(&entry.path(), &mut e);
                    out.push(e);
                }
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
        volume_id(path)
    }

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
                Ok(md) => {
                    #[allow(unused_mut)]
                    let mut e = entry_from_metadata(name, &md);
                    #[cfg(windows)]
                    enrich(&entry.path(), &mut e);
                    out.push(e);
                }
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
        let md = std::fs::symlink_metadata(path)?;
        #[cfg(windows)]
        {
            let _ = &md;
            return Ok(win::info(path)?.volume);
        }
        #[cfg(not(windows))]
        device_id(&md)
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
fn volume_id(path: &Path) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::symlink_metadata(path)?.dev())
}

#[cfg(windows)]
fn volume_id(path: &Path) -> io::Result<u64> {
    Ok(win::info(path)?.volume)
}

#[cfg(not(any(unix, windows)))]
fn volume_id(path: &Path) -> io::Result<u64> {
    std::fs::symlink_metadata(path).map(|_| 0)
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

#[cfg(windows)]
mod win {
    //! NTFS identity and allocation: the calls `std` leaves unstable. Opening with backup
    //! semantics lets directories open; opening the reparse point itself means a symlink or
    //! junction is described, never followed.
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_STANDARD_INFO, FileStandardInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };

    pub struct Info {
        pub links: u32,
        pub volume: u64,
        pub id: u64,
        pub allocated: u64,
    }

    pub fn info(path: &Path) -> io::Result<Info> {
        let f = std::fs::OpenOptions::new()
            .access_mode(0)
            .share_mode(7)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let h = f.as_raw_handle();
        // SAFETY: `h` is a valid open handle for the lifetime of `f`; both out parameters are
        // zeroed plain-old-data structures of the size the calls expect.
        unsafe {
            let mut bh: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            if GetFileInformationByHandle(h.cast(), &mut bh) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut st: FILE_STANDARD_INFO = std::mem::zeroed();
            let size =
                u32::try_from(std::mem::size_of::<FILE_STANDARD_INFO>()).expect("small struct");
            if GetFileInformationByHandleEx(
                h.cast(),
                FileStandardInfo,
                (&mut st as *mut FILE_STANDARD_INFO).cast(),
                size,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Info {
                links: bh.nNumberOfLinks,
                volume: u64::from(bh.dwVolumeSerialNumber),
                id: (u64::from(bh.nFileIndexHigh) << 32) | u64::from(bh.nFileIndexLow),
                allocated: u64::try_from(st.AllocationSize).unwrap_or(0),
            })
        }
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
    let is_file = kind == Kind::File;
    RawEntry {
        name,
        kind,
        physical: if is_file { md.len() } else { 0 },
        logical: if is_file { md.len() } else { 0 },
        dev: 0,
        id: 0,
        nlink: 1,
        flags: EntryFlags::default(),
        mtime: windows_mtime(md),
        error: None,
    }
}

/// Seconds since the Unix epoch of the modification time.
#[cfg(not(unix))]
fn windows_mtime(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Adds the NTFS identity, link count and allocation size `std` does not expose.
#[cfg(windows)]
fn enrich(path: &Path, e: &mut RawEntry) {
    if let Ok(i) = win::info(path) {
        e.dev = i.volume;
        e.id = i.id;
        if e.kind == Kind::File {
            e.nlink = i.links;
            e.physical = i.allocated;
        }
    }
}
