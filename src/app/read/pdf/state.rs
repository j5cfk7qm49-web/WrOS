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
    /// Set when an existing record could not be read; cleared by the first save that
    /// replaces it once it is gone.
    #[serde(skip)]
    write_inhibited: std::cell::Cell<bool>,
}

impl Record {
    pub fn path(data: &Path, hash: &str) -> Option<PathBuf> {
        (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| data.join("reader").join(format!("{hash}.pdf.json")))
    }

    fn empty(hash: String, write_inhibited: bool) -> Self {
        Self {
            version: VERSION,
            hash,
            last: None,
            graphical_view: None,
            bookmarks: Vec::new(),
            write_inhibited: std::cell::Cell::new(write_inhibited),
        }
    }

    pub fn load(path: &Path, hash: String) -> Self {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Self::empty(hash, false);
            }
            Err(_) => return Self::empty(hash, true),
        };
        let mut bytes = Vec::new();
        if file.take(RECORD_BYTES + 1).read_to_end(&mut bytes).is_err()
            || bytes.len() as u64 > RECORD_BYTES
        {
            return Self::empty(hash, true);
        }
        serde_json::from_slice::<Self>(&bytes)
            .ok()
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
            .unwrap_or_else(|| Self::empty(hash, true))
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        // Never overwrite a record that could not be read while it is still there.
        anyhow::ensure!(
            !(self.write_inhibited.get() && record_still_present(path)),
            "Existing PDF reader record could not be read"
        );
        let folder = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Missing reader directory"))?;
        fs::create_dir_all(folder)?;
        let bytes = serde_json::to_vec(self)?;
        anyhow::ensure!(bytes.len() as u64 <= RECORD_BYTES, "Reader record is full");
        grimoire_core::atomic::write(path, &bytes)?;
        self.write_inhibited.set(false);
        Ok(())
    }
}

/// Whether something other than "nothing" sits at the record path.
fn record_still_present(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(err) => !matches!(
            err.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn rc36_cr249_011() {
        let tmp = tempfile::tempdir().unwrap();
        let record_path = Record::path(tmp.path(), HASH).unwrap();
        fs::create_dir_all(record_path.parent().unwrap()).unwrap();

        let original = b"{invalid pdf sidecar";
        fs::write(&record_path, original).unwrap();
        let mut record = Record::load(&record_path, HASH.to_string());
        record.last = Some(7);
        record.bookmarks.push(Bookmark {
            name: "Intro".to_string(),
            page: 7,
        });
        assert!(record.save(&record_path).is_err());
        assert_eq!(fs::read(&record_path).unwrap(), original);
        assert_eq!(record.last, Some(7));
        assert_eq!(record.bookmarks.len(), 1);

        fs::remove_file(&record_path).unwrap();
        record
            .save(&record_path)
            .expect("once the unreadable record is gone, saving is safe again");
        record
            .save(&record_path)
            .expect("the record this reader wrote may be saved again");
        fs::remove_file(&record_path).unwrap();
        let mut fresh = Record::load(&record_path, HASH.to_string());
        fresh.last = Some(3);
        fresh.save(&record_path).unwrap();
        let reloaded = Record::load(&record_path, HASH.to_string());
        assert_eq!(reloaded.last, Some(3));
        reloaded.save(&record_path).unwrap();
    }
}
