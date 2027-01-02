//! What WrOS asks of a place that keeps copies, and what can go wrong there.

use sha2::{Digest, Sha256};
use std::fmt::{self, Display};
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

pub type Result<T> = std::result::Result<T, Trouble>;

/// Everything WrOS asks of a place that keeps copies. Names have `/` in them,
/// and begin at the place's own top.
pub trait Shelf {
    /// Every file below a folder, however deep, by its name from there. A
    /// folder that isn't there has none. Two files may have the same name.
    /// What an upload left unfinished isn't in it.
    fn list(&self, folder: &str) -> Result<Vec<Entry>>;
    /// Also clear unfinished uploads while the caller holds the copy lock.
    fn list_for_forget(&self, folder: &str, _device: &str) -> Result<Vec<Entry>> {
        self.list(folder)
    }
    /// Put a file there, whole or not at all, in place of one with this name.
    /// What arrived is checked against the mark.
    fn put(&self, from: &Path, name: &str, mark: &Mark) -> Result<()> {
        self.put_over(from, name, mark, 0)
    }
    /// The same where so many `others` have this name too. They go as well,
    /// but only once the new one has arrived: one of them may be the only good
    /// one.
    fn put_over(&self, from: &Path, name: &str, mark: &Mark, others: usize) -> Result<()>;
    /// Get a file that should have this size. Whoever asks for it checks it.
    fn get(&self, name: &str, size: u64, to: &Path) -> Result<()> {
        self.get_matching(name, size, to, None)
    }
    /// Only the duplicate with this size whose checksum begins like this, if
    /// that's known.
    fn get_matching(&self, name: &str, size: u64, to: &Path, sum: Option<&str>) -> Result<()>;
    /// Delete one file with this name for good, and not into a bin.
    fn delete(&self, name: &str) -> Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    /// If the place knows it.
    pub sha256: Option<String>,
}

/// How a file is told from any other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub size: u64,
    pub sha256: String,
}

impl Mark {
    pub fn of(path: &Path) -> Result<Mark> {
        Self::read(path, File::open(path).map_err(Into::into))
    }

    /// Hash a collected pathname, checking all of its parent directories.
    pub(crate) fn of_source(path: &Path) -> Result<Mark> {
        Self::read(path, open_source(path))
    }

    fn read(path: &Path, opened: anyhow::Result<File>) -> Result<Mark> {
        let shut = |e| Trouble::Here(format!("{} can't be read: {e}", path.display()));
        let mut file = opened.map_err(|e| shut(format!("{e:#}")))?;
        let (mut sum, mut size) = (Sha256::new(), 0);
        let mut part = vec![0; 64 * 1024];
        loop {
            let n = file.read(&mut part).map_err(|e| shut(e.to_string()))?;
            if n == 0 {
                break;
            }
            sum.update(&part[..n]);
            size += n as u64;
        }
        Ok(Mark {
            size,
            sha256: hex(&sum.finalize()),
        })
    }

    pub fn of_bytes(bytes: &[u8]) -> Mark {
        Mark {
            size: bytes.len() as u64,
            sha256: hex(&Sha256::digest(bytes)),
        }
    }
}

/// Open the source itself, without following a replacement anywhere below
/// the already resolved root supplied by the collector.
pub(crate) fn open_source(path: &Path) -> anyhow::Result<File> {
    use grimoire_core::book_copy::open_regular;
    #[cfg(target_os = "linux")]
    {
        use anyhow::Context as _;
        let absolute = std::path::absolute(path)?;
        let root = Path::new("/");
        let relative = absolute.strip_prefix(root)?;
        let (_held, parent) = grimoire_core::book_copy::project_folder(
            root,
            relative.parent().context("missing copy source folder")?,
        )?;
        let name = relative.file_name().context("missing copy source name")?;
        open_regular(&parent.join(name))
    }
    #[cfg(not(target_os = "linux"))]
    open_regular(path)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Why a copy wasn't made, or didn't come back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    Offline,
    Full,
    SignedOut,
    /// Too many requests, or too much sent in a day.
    Limited,
    Stopped,
    /// A later version of WrOS wrote it.
    Newer,
    /// Something in the copy isn't what it was, or isn't there.
    Damaged(String),
    /// Something on this computer.
    Here(String),
}

impl Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Trouble::Offline => "it can't be reached just now",
            Trouble::Full => "there is no room left",
            Trouble::SignedOut => "you need to sign in again",
            Trouble::Limited => "it takes no more for now, so WrOS tries again later",
            Trouble::Stopped => "stopped",
            Trouble::Newer => "a newer version of WrOS made this copy. Update WrOS to use it",
            Trouble::Damaged(what) | Trouble::Here(what) => what,
        })
    }
}

impl std::error::Error for Trouble {}
