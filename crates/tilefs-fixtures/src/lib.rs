//! Deterministic fixture trees: the same seed and parameters give the same tree, byte for byte.

use std::io;
use std::path::{Path, PathBuf};

/// Shape of a generated tree.
#[derive(Clone, Debug)]
pub struct Params {
    pub seed: u64,
    pub files: u64,
    /// Average files per directory.
    pub files_per_dir: u64,
    /// Add a hard link, a symlink and (on Unix) a directory with mode 0 at the root.
    pub specials: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            seed: 1,
            files: 200,
            files_per_dir: 20,
            specials: true,
        }
    }
}

/// Names the fixture a parameter set produces, for content-addressed caching.
pub fn cache_key(p: &Params) -> String {
    format!(
        "v1-seed{}-files{}-fpd{}-sp{}",
        p.seed,
        p.files,
        p.files_per_dir,
        u8::from(p.specials)
    )
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Sizes of the files the generator writes: powers of two from 1 byte up to the payload cap,
/// a heavy tail of small files with a few larger ones.
pub const MAX_FILE_BYTES: usize = 16 * 1024;

/// Creates the tree under `root` (which must not exist) and returns the directories created.
///
/// # Errors
/// Any I/O error while creating directories or files.
pub fn generate(root: &Path, p: &Params) -> io::Result<Vec<PathBuf>> {
    let mut rng = Rng(p.seed | 1);
    std::fs::create_dir(root)?;
    let mut dirs = vec![root.to_path_buf()];
    let ndirs = (p.files / p.files_per_dir.max(1)).max(2);
    for i in 0..ndirs {
        let parent = dirs[(rng.next() % dirs.len() as u64) as usize].clone();
        let d = parent.join(format!("d{i:06}"));
        std::fs::create_dir(&d)?;
        dirs.push(d);
    }
    let payload = vec![0x5au8; MAX_FILE_BYTES];
    for i in 0..p.files {
        let d = &dirs[(rng.next() % dirs.len() as u64) as usize];
        let size = 1usize << (rng.next() % 15);
        std::fs::write(
            d.join(format!("f{i:08}")),
            &payload[..size.min(MAX_FILE_BYTES)],
        )?;
    }
    if p.specials {
        std::fs::write(root.join("original"), vec![1u8; 5000])?;
        std::fs::hard_link(root.join("original"), root.join("hardlink-of-original"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink("original", root.join("symlink-to-original"))?;
    }
    Ok(dirs)
}

/// Creates `root/locked/hidden` and removes all permissions from `locked` so listing it fails.
/// Callers restore access with [`unlock`] before the tree is deleted.
///
/// # Errors
/// Any I/O error while creating the directory or changing its mode.
#[cfg(unix)]
pub fn lock_directory(root: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let locked = root.join("locked");
    std::fs::create_dir(&locked)?;
    std::fs::write(locked.join("hidden"), b"x")?;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))?;
    Ok(locked)
}

/// Restores access to a directory made by [`lock_directory`].
///
/// # Errors
/// Any I/O error while changing the mode.
#[cfg(unix)]
pub fn unlock(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
}

/// Sets a directory's modification time. Needed because creating or changing entries stamps a
/// directory with the current time, which a rescan cannot yet trust (see the racy window in the
/// store), so tests move it into the past once the tree is built.
///
/// # Errors
/// Any I/O error while opening the directory or setting the time.
pub fn set_dir_mtime(dir: &Path, when: std::time::SystemTime) -> io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS: required to open a directory handle.
        opts.custom_flags(0x0200_0000).write(true);
    }
    opts.open(dir)?.set_modified(when)
}

/// Moves the mtime of `root` and every directory below it `seconds` into the past.
///
/// # Errors
/// Any I/O error while listing directories or setting times.
pub fn age_tree(root: &Path, seconds: u64) -> io::Result<()> {
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                stack.push(e.path());
            }
        }
        set_dir_mtime(&dir, when)?;
    }
    Ok(())
}
