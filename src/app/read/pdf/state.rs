use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub(super) const BOOKMARKS: usize = 128;
pub(super) const NAME_CHARS: usize = 120;
const VERSION: u32 = 1;
const RECORD_BYTES: u64 = 128 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Bookmark {
    pub name: String,
    pub page: u32,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    version: u32,
    hash: String,
    pub last: Option<u32>,
    #[serde(default)]
    pub graphical_view: Option<super::page::ViewMode>,
    pub bookmarks: Vec<Bookmark>,
}

impl Record {
    pub fn path(data: &Path, hash: &str) -> Option<PathBuf> {
        (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| data.join("reader").join(format!("{hash}.pdf.json")))
    }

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
                record.version == VERSION
                    && record.hash == hash
                    && record.bookmarks.len() <= BOOKMARKS
                    && record.bookmarks.iter().all(|bookmark| {
                        !bookmark.name.trim().is_empty()
                            && bookmark.name.chars().count() <= NAME_CHARS
                            && !bookmark.name.chars().any(char::is_control)
                    })
            })
            .unwrap_or(Self {
                version: VERSION,
                hash,
                last: None,
                graphical_view: None,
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
        grimoire_core::atomic::write(path, &bytes)
    }
}
