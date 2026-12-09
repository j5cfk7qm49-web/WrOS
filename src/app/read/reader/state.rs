use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use grimoire_core::epub::reading::Place;
use serde::{Deserialize, Serialize};

pub(super) const BOOKMARKS: usize = 128;
pub(super) const LABEL_GRAPHEMES: usize = 120;
const RECORD_BYTES: u64 = 512 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Bookmark {
    pub label: String,
    pub place: Place,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    version: u32,
    pub(super) hash: String,
    pub last: Option<Place>,
    pub bookmarks: Vec<Bookmark>,
}

pub(super) fn path(data: &Path, hash: &str) -> Option<PathBuf> {
    if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(data.join("reader").join(format!("{hash}.json")))
    } else {
        None
    }
}

impl Record {
    pub fn load(path: &Path, hash: String) -> Self {
        let record = File::open(path).ok().and_then(|file| {
            let mut bytes = Vec::new();
            file.take(RECORD_BYTES + 1).read_to_end(&mut bytes).ok()?;
            if bytes.len() as u64 > RECORD_BYTES {
                return None;
            }
            serde_json::from_slice::<Self>(&bytes).ok()
        });
        record
            .filter(|record| {
                record.version == 1 && record.hash == hash && record.bookmarks.len() <= BOOKMARKS
            })
            .unwrap_or(Self {
                version: 1,
                hash,
                last: None,
                bookmarks: Vec::new(),
            })
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let folder = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Missing reader directory"))?;
        fs::create_dir_all(folder)?;
        let bytes = serde_json::to_vec(self)?;
        anyhow::ensure!(bytes.len() as u64 <= RECORD_BYTES, "Reader record is full");
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        File::open(folder)?.sync_all()?;
        Ok(())
    }
}
