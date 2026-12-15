//! Segmented store: one checksummed file per directory, rewritten only when that directory changed.

use crate::entry::RawEntry;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

/// Bumped on any incompatible change to the segment encoding.
pub const STORE_VERSION: u32 = 1;

/// A directory's mtime only proves "unchanged" when it is at least this many seconds older than
/// the moment the listing was read: a change within the same timestamp tick would otherwise be
/// invisible.
pub const RACY_SECONDS: i64 = 2;

const MAGIC: &[u8; 4] = b"TFS1";

/// One directory's listing and the validation record that decides whether it can be reused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub store_version: u32,
    /// Path relative to the scan root as name bytes joined by `/`; empty for the root.
    pub rel: Vec<u8>,
    pub dir_mtime: i64,
    /// Unix seconds when the listing was read.
    pub scanned_at: i64,
    /// Sorted by name bytes.
    pub entries: Vec<RawEntry>,
}

impl Segment {
    /// True when `dir_mtime` can prove the listing unchanged (see [`RACY_SECONDS`]).
    pub fn trustworthy(&self) -> bool {
        self.dir_mtime + RACY_SECONDS <= self.scanned_at
    }
}

pub enum Load {
    Missing,
    /// The file exists but is truncated, fails its checksum or belongs to another path.
    Corrupt,
    Found(Segment),
}

#[derive(Serialize, Deserialize)]
struct Meta {
    store_version: u32,
    root: String,
}

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn key(rel: &[u8]) -> String {
    format!("{:016x}", fnv1a(rel))
}

impl Store {
    /// Opens the store at `dir` for scans of `root`, creating it when absent.
    ///
    /// # Errors
    /// Fails when the store holds another root or format version, or on I/O errors.
    pub fn open(dir: &Path, root: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir.join("seg"))?;
        let want = Meta {
            store_version: STORE_VERSION,
            root: root.to_string_lossy().into_owned(),
        };
        let meta_path = dir.join("meta.json");
        if meta_path.exists() {
            let have: Meta = serde_json::from_slice(&std::fs::read(&meta_path)?)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if have.store_version != want.store_version || have.root != want.root {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "store at {} holds {} (format {}), not {} (format {})",
                        dir.display(),
                        have.root,
                        have.store_version,
                        want.root,
                        want.store_version
                    ),
                ));
            }
        } else {
            std::fs::write(
                &meta_path,
                serde_json::to_vec(&want).map_err(io::Error::other)?,
            )?;
        }
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    /// Opens an existing store and returns it with the root it was built for.
    ///
    /// # Errors
    /// Fails when `dir` holds no store, a different format version, or on I/O errors.
    pub fn open_existing(dir: &Path) -> io::Result<(Self, PathBuf)> {
        let have: Meta = serde_json::from_slice(&std::fs::read(dir.join("meta.json"))?)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if have.store_version != STORE_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "store format {} is not {}",
                    have.store_version, STORE_VERSION
                ),
            ));
        }
        Ok((
            Self {
                dir: dir.to_path_buf(),
            },
            PathBuf::from(have.root),
        ))
    }

    fn path(&self, rel: &[u8]) -> PathBuf {
        let k = key(rel);
        self.dir.join("seg").join(&k[..2]).join(&k[2..])
    }

    pub fn load(&self, rel: &[u8]) -> Load {
        let Ok(bytes) = std::fs::read(self.path(rel)) else {
            return Load::Missing;
        };
        if bytes.len() < 12 || &bytes[..4] != MAGIC {
            return Load::Corrupt;
        }
        let sum = u64::from_le_bytes(bytes[4..12].try_into().expect("8 bytes"));
        if fnv1a(&bytes[12..]) != sum {
            return Load::Corrupt;
        }
        match postcard::from_bytes::<Segment>(&bytes[12..]) {
            Ok(seg) if seg.rel == rel && seg.store_version == STORE_VERSION => Load::Found(seg),
            _ => Load::Corrupt,
        }
    }

    /// Writes `seg` atomically: a reader sees the old or the new segment, never a torn one.
    ///
    /// # Errors
    /// I/O errors from creating the directory, writing or renaming.
    pub fn save(&self, seg: &Segment) -> io::Result<()> {
        let body = postcard::to_stdvec(seg).map_err(io::Error::other)?;
        let mut out = Vec::with_capacity(body.len() + 12);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&fnv1a(&body).to_le_bytes());
        out.extend_from_slice(&body);
        let path = self.path(&seg.rel);
        std::fs::create_dir_all(path.parent().expect("segment paths have a parent"))?;
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, out)?;
        std::fs::rename(&tmp, &path)
    }

    /// Deletes segments for directories not in `live`; returns how many were removed.
    ///
    /// # Errors
    /// I/O errors while listing or removing.
    pub fn retain(&self, live: &HashSet<Vec<u8>>) -> io::Result<u64> {
        let keep: HashSet<String> = live.iter().map(|r| key(r)).collect();
        let mut removed = 0;
        for shard in std::fs::read_dir(self.dir.join("seg"))? {
            let shard = shard?;
            for f in std::fs::read_dir(shard.path())? {
                let f = f?;
                let name = format!(
                    "{}{}",
                    shard.file_name().to_string_lossy(),
                    f.file_name().to_string_lossy()
                );
                if !keep.contains(&name) {
                    std::fs::remove_file(f.path())?;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }
}
