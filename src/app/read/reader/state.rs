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
    /// Set when an existing record could not be read; cleared by the first save that
    /// replaces it once it is gone.
    #[serde(skip)]
    write_inhibited: std::cell::Cell<bool>,
}

pub(super) fn path(data: &Path, hash: &str) -> Option<PathBuf> {
    if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(data.join("reader").join(format!("{hash}.json")))
    } else {
        None
    }
}

impl Record {
    fn empty(hash: String, write_inhibited: bool) -> Self {
        Self {
            version: 1,
            hash,
            last: None,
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
                record.version == 1 && record.hash == hash && record.bookmarks.len() <= BOOKMARKS
            })
            .unwrap_or_else(|| Self::empty(hash, true))
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        self.save_with_dir_sync(path, |folder| {
            File::open(folder)?.sync_all()?;
            Ok(())
        })
    }

    fn save_with_dir_sync(
        &self,
        path: &Path,
        sync_dir: impl FnOnce(&Path) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        // An unreadable record on open (bad JSON, too big, permission) must never be
        // overwritten. If it is gone by now (the writer moved it, or the folder was
        // a file and has been fixed), there is nothing left to protect.
        anyhow::ensure!(
            !(self.write_inhibited.get() && record_still_present(path)),
            "Existing reader record could not be read"
        );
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
        self.write_inhibited.set(false);
        sync_dir(folder)?;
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
    fn rc36_cr214_032() {
        let tmp = tempfile::tempdir().unwrap();
        let record_path = path(tmp.path(), HASH).unwrap();
        fs::create_dir_all(record_path.parent().unwrap()).unwrap();

        let original = b"{not valid json";
        fs::write(&record_path, original).unwrap();
        let mut record = Record::load(&record_path, HASH.to_string());
        record.bookmarks.push(Bookmark {
            label: "Chapter 1".to_string(),
            place: serde_json::from_str(
                r#"{"href":"ch1.xhtml","version":1,"block":0,"grapheme":0,"element":[],"before":"","excerpt":"","after":""}"#,
            )
            .unwrap(),
        });
        assert!(record.save(&record_path).is_err());
        assert_eq!(fs::read(&record_path).unwrap(), original);
        assert_eq!(record.bookmarks.len(), 1);

        fs::remove_file(&record_path).unwrap();
        record
            .save(&record_path)
            .expect("once the unreadable record is gone, saving is safe again");
        record
            .save(&record_path)
            .expect("the record this reader wrote may be saved again");
        fs::remove_file(&record_path).unwrap();
        let fresh = Record::load(&record_path, HASH.to_string());
        fresh.save(&record_path).unwrap();
        let reloaded = Record::load(&record_path, HASH.to_string());
        reloaded.save(&record_path).unwrap();
    }

    #[test]
    fn rc36_cr256_4955906983_dir_sync_failure_after_persist_still_clears_inhibition() {
        let tmp = tempfile::tempdir().unwrap();
        let record_path = path(tmp.path(), HASH).unwrap();
        fs::create_dir_all(record_path.parent().unwrap()).unwrap();

        fs::write(&record_path, b"{not valid json").unwrap();
        let mut record = Record::load(&record_path, HASH.to_string());
        // Original unreadable file is still protected while present.
        assert!(record.save(&record_path).is_err());

        // User removes the unreadable record; replacement persists, but dir sync fails.
        fs::remove_file(&record_path).unwrap();
        let err = record
            .save_with_dir_sync(&record_path, |_| Err(anyhow::anyhow!("dir sync failed")))
            .unwrap_err();
        assert!(err.to_string().contains("dir sync failed"));
        assert!(record_path.is_file());

        // Subsequent save in the same reader must not be blocked by stale write_inhibited.
        record.bookmarks.push(Bookmark {
            label: "Chapter 2".to_string(),
            place: serde_json::from_str(
                r#"{"href":"ch2.xhtml","version":1,"block":0,"grapheme":0,"element":[],"before":"","excerpt":"","after":""}"#,
            )
            .unwrap(),
        });
        record.save(&record_path).unwrap();
        let reloaded = Record::load(&record_path, HASH.to_string());
        assert_eq!(reloaded.bookmarks.len(), 1);
        assert_eq!(reloaded.bookmarks[0].label, "Chapter 2");
    }
}
