//! Publish EPUBs and edition updates under the Commonplace writer and backup locks.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirEntryExt, MetadataExt};
use std::path::Path;

use grimoire_core::epub::EpubReader;
use grimoire_core::epub_names::{self, AuthorName, collision_key};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::*;
use crate::library::{
    EPUB_FILING_FIELD, MediaKind,
    epub::{Directory, StagedEpub},
};

const INTENT: &str = ".wros-epub-publication-v1";
pub(super) const DAMAGED: &str = ".wros-damaged-epub";
/// Private name a checked removal detaches an entry to before deciding its fate.
const DETACH_PREFIX: &str = ".wros-detach.";
/// Longest file name most filesystems accept, in bytes.
const MAX_NAME_BYTES: usize = 255;
const MAX_INTENT: u64 = 512 * 1024;
const OCCUPIED: &str = "An EPUB path is occupied by an unrelated file";

#[derive(Clone)]
pub enum EpubDestination {
    Existing(EditionKey),
    New(Edition),
}

pub enum EpubImport {
    Saved {
        key: EditionKey,
        media: Media,
        already_attached: bool,
    },
    Duplicate {
        key: EditionKey,
        title: String,
    },
}

pub struct EpubAttachment {
    pub media: Media,
    pub filed_path: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct EpubPaths {
    version: Option<String>,
    moves: Vec<Move>,
}

impl EpubPaths {
    pub fn proposed(&self) -> impl Iterator<Item = &str> {
        self.moves.iter().map(|step| step.after.as_str())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct PublishOutcome {
    cleanup_error: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Intent {
    key: EditionKey,
    before: Option<String>,
    after: String,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    moves: Vec<Move>,
}

#[derive(Deserialize, Serialize)]
struct Link {
    media: Media,
    path: String,
    inode: Inode,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
struct Move {
    media: Media,
    before: String,
    after: String,
    inode: Inode,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
struct Inode {
    device: u64,
    number: u64,
}

impl Inode {
    fn of(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            number: metadata.ino(),
        })
    }
}

impl PagedBrain {
    pub fn edition_with_epub(&self, hash: &str) -> Result<Option<EditionKey>> {
        Ok(self.epub_owner(hash, false)?.map(|(key, _)| key))
    }
    pub fn epub_attachments(&mut self, key: EditionKey) -> Result<Vec<EpubAttachment>> {
        let edition = self.edition(key)?.ok_or("Choose a Library edition first")?;
        edition
            .files
            .into_iter()
            .filter(|file| file.kind == MediaKind::Epub)
            .map(|media| {
                let filed_path = self
                    .epub_owner(&media.sha256, true)?
                    .and_then(|(_, edition)| filing(&edition, &media.sha256).map(str::to_owned));
                Ok(EpubAttachment { media, filed_path })
            })
            .collect()
    }

    pub fn open_epub(&mut self, key: EditionKey, hash: &str) -> Result<EpubReader<File>> {
        let file = self.open_epub_file(key, hash)?;
        let mut book = EpubReader::open(file)?;
        first_readable_spine(&mut book)?;
        Ok(book)
    }

    /// Resolve and verify the attachment before handing its open descriptor to the reader.
    pub fn open_epub_file(&mut self, key: EditionKey, hash: &str) -> Result<File> {
        self.open_epub_file_with_notice(key, hash)
            .map(|(file, _)| file)
    }

    pub fn open_epub_file_with_notice(
        &mut self,
        key: EditionKey,
        hash: &str,
    ) -> Result<(File, Option<String>)> {
        self.recover_epub_publication()?;
        let attachment = self
            .epub_attachments(key)?
            .into_iter()
            .find(|attachment| attachment.media.sha256 == hash)
            .ok_or("This EPUB is no longer attached")?;
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let backup = backup_path(hash);
        let path = attachment.filed_path.as_deref().unwrap_or(&backup);
        let file = match verify_path(&root, path, &attachment.media)? {
            Some(file) => file,
            None if path != backup => {
                let _guard = self.journal.lock_library_publication()?;
                let file = verify_path(&root, &backup, &attachment.media)?
                    .ok_or("The stored EPUB is missing")?;
                let (folder, name) = parent(&root, path, true)?.ok_or("Missing EPUB folder")?;
                folder.link(&file, name)?;
                file
            }
            None => return Err("The stored EPUB is missing".into()),
        };
        if attachment.filed_path.is_none()
            && let Some((owner, mut edition)) = self.epub_owner(hash, false)?
        {
            let surviving = if file.metadata()?.nlink() > 1 {
                match existing_readable(&root, &file) {
                    Ok(found) => found,
                    Err(error) => {
                        return Ok((
                            file,
                            Some(format!(
                                "Reading the saved EPUB; could not determine its readable name · {error}"
                            )),
                        ));
                    }
                }
            } else {
                None
            };
            if surviving.is_none() && !self.epub_was_filed(hash)? {
                // A legacy book has no readable name to restore.
                return Ok((file, None));
            }
            if let Err(error) = self.recover_media_publication() {
                return Ok((
                    file,
                    Some(format!(
                        "Reading the saved EPUB; filing must wait for media recovery · {error}"
                    )),
                ));
            }
            // This only adds an optional link to a durable attachment. No
            // rollback intent is needed: a surviving link is rediscovered on
            // the next open, even if syncing it or recording its name failed.
            let refile = (|| -> Result<()> {
                let guard = self.journal.lock_library_publication()?;
                let inode = Inode::of(&file)?;
                if name_holds(&root, &backup, &inode)? != Some(true) {
                    return Err(OCCUPIED.into());
                }
                let filed = match surviving {
                    Some(path) => {
                        let (folder, _) =
                            parent(&root, &path, false)?.ok_or("Missing EPUB folder")?;
                        folder.file.sync_all()?;
                        path
                    }
                    None => {
                        let path = self.plan_epub_path(&root, &edition, None, &HashSet::new())?;
                        let (folder, name) =
                            parent(&root, &path, true)?.ok_or("Missing EPUB folder")?;
                        folder.link(&file, name)?;
                        #[cfg(test)]
                        if FAIL_REFILE_AFTER_LINK.with(|fail| fail.replace(false)) {
                            return Err(io::Error::other("injected refile sync failure").into());
                        }
                        path
                    }
                };
                if name_holds(&root, &filed, &inode)? != Some(true) {
                    return Err(OCCUPIED.into());
                }
                set_filing(&mut edition, hash, &filed);
                let edit = self.local_edit(Change::PutEdition {
                    key: owner,
                    edition,
                })?;
                let before = self.projection_stamp();
                let update = self.journal.append_with_publication(edit.clone(), &guard)?;
                if !update.is_empty() {
                    let _ = self.advance_projection(&before, &edit);
                }
                Ok(())
            })();
            if let Err(error) = refile {
                self.journal.require_healthy()?;
                return Ok((
                    file,
                    Some(format!(
                        "Reading the saved EPUB; could not restore its readable name · {error}"
                    )),
                ));
            }
        }
        Ok((file, None))
    }

    pub fn restore_epub(
        &mut self,
        key: EditionKey,
        hash: &str,
        replacement: Option<&StagedEpub>,
    ) -> Result<()> {
        self.recover_epub_publication()?;
        let other_recovery = self.recover_media_publication();
        let attachment = self
            .epub_attachments(key)?
            .into_iter()
            .find(|file| file.media.sha256 == hash)
            .ok_or("The EPUB is no longer attached")?;
        if replacement.is_some_and(|staged| {
            staged.media.sha256 != hash || staged.media.size != attachment.media.size
        }) {
            return Err(
                "This is a different EPUB. Add it separately to keep each book's place.".into(),
            );
        }
        let Some((owner, mut edition)) = self.epub_owner(hash, true)? else {
            let root = Directory::open(self.library_root()?)?;
            let path = backup_path(hash);
            let _guard = self.journal.lock_library_publication()?;
            if verify_backup(
                &root,
                hash,
                &attachment.media,
                replacement.map(|staged| &staged.file),
            )?
            .is_none()
            {
                let file = &replacement.ok_or("Locate the original EPUB")?.file;
                let (folder, name) = parent(&root, &path, true)?.ok_or("Missing EPUB folder")?;
                folder.link(file, name)?;
            }
            return Ok(());
        };
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let path = attachment.filed_path.ok_or("Missing EPUB filing path")?;
        let backed = backup_path(hash);
        let guard = self.journal.lock_library_publication()?;
        let readable = verify_path(&root, &path, &attachment.media);
        // Only an occupied name needs a new filing and an edition edit.
        // Restoring a verified link at its saved path is independent.
        if readable.is_err() {
            other_recovery?;
        }
        if let Ok(Some(existing)) = readable {
            // The readable name survived: it can rebuild a missing or damaged
            // backup link under the held publication guard.
            let backup = verify_backup(
                &root,
                hash,
                &attachment.media,
                replacement.map(|_| &existing),
            )?;
            if let Some(backup) = &backup {
                if Inode::of(&existing)? != Inode::of(backup)? {
                    return Err("The readable EPUB and its backup are separate files. Move the readable copy aside, then try restoring again.".into());
                }
            } else {
                let (folder, name) = parent(&root, &backed, true)?.ok_or("Missing EPUB folder")?;
                folder.link(&existing, name)?;
            }
            return Ok(());
        }
        let backup = verify_backup(
            &root,
            hash,
            &attachment.media,
            replacement.map(|staged| &staged.file),
        )?;
        let file = backup
            .as_ref()
            .or_else(|| replacement.map(|staged| &staged.file))
            .ok_or("Locate the original EPUB")?;
        if matches!(readable, Ok(None)) {
            if backup.is_none() {
                let (folder, name) = parent(&root, &backed, true)?.ok_or("Missing EPUB folder")?;
                folder.link(file, name)?;
            }
            let (folder, name) = parent(&root, &path, true)?.ok_or("Missing EPUB folder")?;
            folder.link(file, name)?;
            return Ok(());
        }
        let before = Some(fingerprint(&edition)?);
        // A second app or a manual file can occupy the old path. Reserve it
        // while we choose a distinct path and commit the replacement filing.
        let filed = self.plan_epub_path(
            &root,
            &edition,
            None,
            &HashSet::from([collision_key(&path)]),
        )?;
        set_filing(&mut edition, hash, &filed);
        let after = fingerprint(&edition)?;
        let mut paths = Vec::new();
        if backup.is_none() {
            paths.push(backed);
        }
        paths.push(filed);
        let links = paths
            .into_iter()
            .map(|path| {
                Ok(Link {
                    media: attachment.media.clone(),
                    path,
                    inode: Inode::of(file)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let edit = self.local_edit(Change::PutEdition {
            key: owner,
            edition,
        })?;
        self.publish_epub_with_guard(
            &root,
            Intent {
                key: owner,
                before,
                after,
                links,
                moves: Vec::new(),
            },
            edit,
            Some(file),
            &guard,
        )
    }

    pub fn import_epub(
        &mut self,
        destination: EpubDestination,
        staged: &StagedEpub,
        share: bool,
    ) -> Result<EpubImport> {
        self.recover_epub_publication()?;
        self.recover_media_publication()?;
        self.refresh_view()?;
        let media = &staged.media;
        let current = match &destination {
            EpubDestination::Existing(key) => Some((
                *key,
                self.edition(*key)?
                    .ok_or("Choose a Library edition first")?,
            )),
            EpubDestination::New(_) => None,
        };
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let stored = backup_path(&media.sha256);
        let mut backup = verify_path(&root, &stored, media)?;
        let owner = self.epub_owner(&media.sha256, true)?;
        if let Some((_, owner)) = &owner {
            let path = filing(owner, &media.sha256).ok_or("Invalid EPUB filing")?;
            let mut existing = match verify_path(&root, path, media)? {
                Some(existing) => existing,
                None if backup.is_some() => {
                    // A restore brings back the verified backup but not the
                    // readable link. Rebuild it; an occupied name still fails
                    // the verification above.
                    let _guard = self.journal.lock_library_publication()?;
                    let backup_file = backup
                        .as_ref()
                        .ok_or("Find the missing EPUB again before sharing it")?;
                    let (folder, name) = parent(&root, path, true)?.ok_or("Missing EPUB folder")?;
                    folder.link(backup_file, name)?;
                    verify_path(&root, path, media)?
                        .ok_or("Find the missing EPUB again before sharing it")?
                }
                None => return Err("Find the missing EPUB again before sharing it".into()),
            };
            if backup.is_none() {
                // The readable file verified and `files/<sha256>` is absent
                // (an occupied or mismatched backup already failed above).
                // Rebuild the backup link under the publication lock before
                // continuing to the duplicate dialog.
                #[cfg(test)]
                run_before_backup_relink();
                let _guard = self.journal.lock_library_publication()?;
                // Compare the backup with the readable file it is rebuilt
                // from, even if the readable name changed while we waited.
                existing = verify_path(&root, path, media)?
                    .ok_or("Find the missing EPUB again before sharing it")?;
                let (folder, name) = parent(&root, &stored, true)?.ok_or("Missing EPUB folder")?;
                folder.link(&existing, name)?;
                backup = verify_path(&root, &stored, media)?;
            }
            let Some(backup_file) = &backup else {
                return Err(
                    "The readable EPUB and its backup link differ. Find the EPUB again.".into(),
                );
            };
            if Inode::of(&existing)? != Inode::of(backup_file)? {
                return Err(
                    "The readable EPUB and its backup link differ. Find the EPUB again.".into(),
                );
            }
        }
        let file = backup.as_ref().unwrap_or(&staged.file);
        let inode = Inode::of(file)?;
        let already_attached = current.as_ref().is_some_and(|(_, edition)| {
            edition
                .files
                .iter()
                .any(|existing| existing.sha256 == media.sha256)
        });
        if !already_attached
            && !share
            && let Some((key, edition)) = owner.clone().or(self.epub_owner(&media.sha256, false)?)
        {
            if backup.is_none() {
                return Err("Find the missing EPUB again before sharing it".into());
            }
            return Ok(EpubImport::Duplicate {
                key,
                title: edition.title().into(),
            });
        }
        if already_attached && owner.is_some() {
            let (key, edition) = current.ok_or("Choose a Library edition first")?;
            let media = edition
                .files
                .into_iter()
                .find(|existing| existing.sha256 == media.sha256)
                .ok_or("This EPUB is no longer attached")?;
            return Ok(EpubImport::Saved {
                key,
                media,
                already_attached: true,
            });
        }

        let mut updated = match destination {
            EpubDestination::Existing(_) => current
                .as_ref()
                .ok_or("Choose a Library edition first")?
                .1
                .clone(),
            EpubDestination::New(edition) => edition,
        };
        let mut links = Vec::new();
        if owner.is_none() {
            let filed = self.plan_epub_path(&root, &updated, None, &HashSet::new())?;
            set_filing(&mut updated, &media.sha256, &filed);
            links.push(Link {
                media: media.clone(),
                path: filed,
                inode: Inode::of(file)?,
            });
        }
        if backup.is_none() {
            links.insert(
                0,
                Link {
                    media: media.clone(),
                    path: stored,
                    inode,
                },
            );
        }
        if !already_attached {
            updated.files.push(media.clone());
        }
        if !updated.is_valid() {
            return Err("Check the edition details before adding this EPUB".into());
        }
        let after = fingerprint(&updated)?;
        let (key, edit, before) = if let Some((key, old)) = current {
            let edit = self.local_edit(Change::PutEdition {
                key,
                edition: updated,
            })?;
            (key, edit, Some(fingerprint(&old)?))
        } else {
            let edit = self.local_edit(Change::CreateWork {
                place: Place::default(),
                edition: updated,
            })?;
            (
                EditionKey {
                    work: NodeId::Note(edit.id),
                    edition: edit.id,
                },
                edit,
                None,
            )
        };
        let intent = Intent {
            key,
            before,
            after,
            links,
            moves: Vec::new(),
        };
        self.publish_epub(&root, intent, edit, Some(file))?;
        Ok(EpubImport::Saved {
            key,
            media: media.clone(),
            already_attached,
        })
    }

    pub fn preview_epub_edition(
        &mut self,
        key: EditionKey,
        updated: &Edition,
    ) -> Result<EpubPaths> {
        let current = self
            .edition(key)?
            .ok_or("This Library edition is no longer available")?;
        if !current.bibliography.contains_key(EPUB_FILING_FIELD) {
            return Ok(EpubPaths {
                version: Some(fingerprint(&current)?),
                moves: Vec::new(),
            });
        }
        self.recover_epub_publication()?;
        self.plan_epub_moves(&current, updated)
    }

    pub fn confirm_epub_edition(
        &mut self,
        key: EditionKey,
        updated: Edition,
        paths: EpubPaths,
    ) -> Result<()> {
        let current = self
            .edition(key)?
            .ok_or("This Library edition is no longer available")?;
        self.save_epub_edition(key, current, updated, Some(paths))
    }

    pub(super) fn save_epub_edition(
        &mut self,
        key: EditionKey,
        current: Edition,
        mut updated: Edition,
        preview: Option<EpubPaths>,
    ) -> Result<()> {
        self.recover_epub_publication()?;
        self.recover_media_publication()?;
        let paths = self.plan_epub_moves(&current, &updated)?;
        if preview.as_ref().is_some_and(|preview| preview != &paths) {
            return Err("The proposed EPUB path changed. Review the edition again.".into());
        }
        if let Some(map) = current.bibliography.get(EPUB_FILING_FIELD) {
            updated
                .bibliography
                .insert(EPUB_FILING_FIELD.into(), map.clone());
        }
        for step in &paths.moves {
            set_filing(&mut updated, &step.media.sha256, &step.after);
        }
        if updated == current {
            return Ok(());
        }
        if !updated.is_valid() {
            return Err("Check the edition details before saving".into());
        }
        let before = Some(fingerprint(&current)?);
        let after = fingerprint(&updated)?;
        let edit = self.local_edit(Change::PutEdition {
            key,
            edition: updated,
        })?;
        if paths.moves.is_empty() {
            self.append(edit)?;
        } else {
            let root_path = self.library_root()?.to_owned();
            let root = Directory::open(&root_path)?;
            let intent = Intent {
                key,
                before,
                after,
                links: Vec::new(),
                moves: paths.moves,
            };
            self.publish_epub(&root, intent, edit, None)?;
        }
        Ok(())
    }

    fn plan_epub_moves(&self, current: &Edition, updated: &Edition) -> Result<EpubPaths> {
        let version = Some(fingerprint(current)?);
        if !current.bibliography.contains_key(EPUB_FILING_FIELD)
            || (current.title() == updated.title()
                && filing_details(current) == filing_details(updated))
        {
            return Ok(EpubPaths {
                version,
                moves: Vec::new(),
            });
        }
        let root = Directory::open(self.library_root()?)?;
        let mut reserved = HashSet::new();
        let mut moves = Vec::new();
        for media in &current.files {
            let Some(before) = filing(current, &media.sha256) else {
                continue;
            };
            let after = self.plan_epub_path(&root, updated, Some(before), &reserved)?;
            reserved.insert(collision_key(&after));
            if after != before {
                let old = verify_path(&root, before, media)?
                    .ok_or("Find the missing EPUB again before renaming it")?;
                if let Some(alias) = verify_path(&root, &after, media)?
                    && Inode::of(&alias)? == Inode::of(&old)?
                {
                    return Err("This filesystem cannot change the EPUB's name in place".into());
                }
                let backup = verify_path(&root, &backup_path(&media.sha256), media)?
                    .ok_or("The EPUB's backup link is missing")?;
                let inode = Inode::of(&old)?;
                if Inode::of(&backup)? != inode {
                    return Err("The readable EPUB and its backup link differ".into());
                }
                moves.push(Move {
                    media: media.clone(),
                    before: before.into(),
                    after,
                    inode,
                });
            }
        }
        Ok(EpubPaths { version, moves })
    }

    /// Whether this EPUB was ever filed under a readable name: some saved
    /// version of an edition carries its filing. That is what tells a
    /// restored EPUB whose filing was stripped from a legacy one that only
    /// ever had `files/<sha256>`.
    fn epub_was_filed(&mut self, hash: &str) -> Result<bool> {
        let version = self.version_id().ok_or("Cannot read the Library history")?;
        if let Some((stamp, hashes)) = &self.epub_history
            && *stamp == version
        {
            return Ok(hashes.contains(hash));
        }
        let history = self.journal.graph_history()?;
        let mut hashes = HashSet::new();
        for edit in history.legacy.values() {
            if let Change::CreateWork { edition, .. } | Change::PutEdition { edition, .. } =
                &edit.change
                && let Some(map) = edition
                    .bibliography
                    .get(EPUB_FILING_FIELD)
                    .and_then(Value::as_object)
            {
                hashes.extend(
                    map.iter()
                        .filter(|(_, path)| path.is_string())
                        .map(|(key, _)| key.clone()),
                );
            }
        }
        let filed = hashes.contains(hash);
        self.epub_history = Some((version, hashes));
        Ok(filed)
    }

    fn epub_owner(&self, hash: &str, filed_only: bool) -> Result<Option<(EditionKey, Edition)>> {
        use rusqlite::OptionalExtension;

        let mut query = self.view.prepare_cached(
            "SELECT e.id, e.data FROM library_editions e
             WHERE EXISTS (SELECT 1 FROM json_each(e.data, '$.files') m
                 WHERE json_extract(m.value, '$.sha256') = ?1 AND json_extract(m.value, '$.kind') = 'Epub')
             AND (NOT ?2 OR EXISTS (SELECT 1 FROM json_each(e.data, ?3) f WHERE f.key = ?1))
             ORDER BY e.creation LIMIT 1"
        )?;
        let data: Option<(String, String)> = query
            .query_row(
                params![
                    hash,
                    filed_only,
                    format!("$.bibliography.{EPUB_FILING_FIELD}")
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        data.map(|(key, edition)| {
            Ok((serde_json::from_str(&key)?, serde_json::from_str(&edition)?))
        })
        .transpose()
    }

    fn plan_epub_path(
        &self,
        root: &Directory<'_>,
        edition: &Edition,
        current: Option<&str>,
        reserved: &HashSet<String>,
    ) -> Result<String> {
        let (authors, year, label) = filing_details(edition);
        let books = optional_dir(root, "Books")?;
        let neighbours = books.as_ref().map(names).transpose()?.unwrap_or_default();
        let mut author_candidates = std::iter::once(None).chain((2..=u32::MAX).map(Some));
        let (folder, actual) = loop {
            let number = author_candidates
                .next()
                .ok_or("No free EPUB author folder")?;
            let candidate = epub_names::author_candidate(&authors, number);
            match neighbours
                .get(&collision_key(&candidate))
                .map(Vec::as_slice)
            {
                None => break (candidate, None),
                Some([name]) => {
                    if let Some(books) = &books
                        && let Ok(directory) = books.child(OsStr::new(name), false)
                    {
                        break (name.clone(), Some(directory));
                    }
                }
                _ => {}
            }
        };
        let occupied = actual.as_ref().map(names).transpose()?.unwrap_or_default();
        let prefix = format!("Books/{folder}/");
        let mut query = self.view.prepare_cached(
            "SELECT j.value FROM library_editions e, json_each(e.data, ?1) j WHERE j.type = 'text'",
        )?;
        let mut rows = query.query([format!("$.bibliography.{EPUB_FILING_FIELD}")])?;
        let mut catalogue = HashSet::new();
        let prefix_key = collision_key(&prefix);
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let folded = collision_key(&path);
            if Some(path.as_str()) != current && folded.starts_with(&prefix_key) {
                catalogue.insert(folded);
            }
        }
        for name in epub_names::candidates(edition.title(), year, label) {
            let candidate = format!("{prefix}{name}");
            let key = collision_key(&candidate);
            if reserved.contains(&key) || catalogue.contains(&key) {
                continue;
            }
            match occupied.get(&collision_key(&name)).map(Vec::as_slice) {
                None => return Ok(candidate),
                Some([name]) if Some(format!("{prefix}{name}").as_str()) == current => {
                    return Ok(candidate);
                }
                _ => {}
            }
        }
        Err("No free EPUB filename".into())
    }

    fn publish_epub(
        &mut self,
        root: &Directory<'_>,
        intent: Intent,
        edit: Edit,
        source: Option<&File>,
    ) -> Result<()> {
        let guard = self.journal.lock_library_publication()?;
        self.publish_epub_with_guard(root, intent, edit, source, &guard)
    }

    fn publish_epub_with_guard(
        &mut self,
        root: &Directory<'_>,
        intent: Intent,
        edit: Edit,
        source: Option<&File>,
        guard: &crate::storage::LibraryPublication,
    ) -> Result<()> {
        let _ = self.publish_epub_with_cleanup(root, intent, edit, source, guard, clear_intent)?;
        Ok(())
    }

    fn publish_epub_with_cleanup(
        &mut self,
        root: &Directory<'_>,
        intent: Intent,
        edit: Edit,
        source: Option<&File>,
        guard: &crate::storage::LibraryPublication,
        cleanup: impl Fn(&Directory<'_>) -> Result<()>,
    ) -> Result<PublishOutcome> {
        write_intent(root, &intent)?;
        let mut intent = intent;
        let commit_result = (|| -> Result<()> {
            let mut fresh = None;
            for index in 0..intent.links.len() {
                let link = &intent.links[index];
                let path = link.path.clone();
                let (parent, name) = parent(root, &path, true)?.ok_or("Missing EPUB directory")?;
                let file = fresh.as_ref().or(source).ok_or("Missing staged EPUB")?;
                match parent.link(file, name) {
                    Ok(()) => {}
                    Err(error)
                        if index == 0
                            && error.kind() == ErrorKind::NotFound
                            && file.metadata()?.nlink() == 0 =>
                    {
                        // A rolled-back O_TMPFILE can still be read but cannot
                        // be linked again. Recheck its bytes in a fresh inode
                        // and publish the new identity before the first link.
                        let copy =
                            super::filing::rehydrate_unlinked_source(root, file, &link.media)?;
                        let inode = Inode::of(&copy)?;
                        for planned in &mut intent.links {
                            planned.inode = inode.clone();
                        }
                        save_intent(root, &intent, true)?;
                        parent.link(&copy, name)?;
                        fresh = Some(copy);
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            for step in &intent.moves {
                move_file_with_hook(root, step, true, true, || {
                    #[cfg(test)]
                    run_test_hook(&BEFORE_MOVE_LINK);
                })?;
            }
            let before = self.projection_stamp();
            let update = self.journal.append_with_publication(edit.clone(), guard)?;
            if !update.is_empty() {
                let _ = self.advance_projection(&before, &edit);
            }
            Ok(())
        })();
        match commit_result {
            Ok(()) => {
                // The edition and links are committed; keep intent cleanup
                // separate so a cleanup failure retains recoverable state
                // without reporting the committed import as unsaved.
                let cleanup_error = cleanup(root).err().map(|error| error.to_string());
                Ok(PublishOutcome { cleanup_error })
            }
            Err(error) => {
                // A journal write may have reached disk before reporting an error.
                // Leave its intent for reopen to consult the checked journal.
                if self.journal.require_healthy().is_ok() {
                    let (committed, cleanup_error) =
                        self.reconcile_epub_outcome(root, &intent, File::sync_all, &cleanup)?;
                    if committed {
                        return Ok(PublishOutcome { cleanup_error });
                    }
                }
                Err(error)
            }
        }
    }

    pub(super) fn recover_epub_publication(&self) -> Result<()> {
        let location = self.library_root()?;
        match fs::symlink_metadata(location.join(INTENT)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        let root = Directory::open(location)?;
        let _guard = self.journal.lock_library_publication()?;
        let file = root.open_file(OsStr::new(INTENT))?;
        let mut data = Vec::new();
        file.take(MAX_INTENT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_INTENT {
            return Err("Commonplace EPUB recovery record is too large".into());
        }
        self.reconcile_epub(&root, &serde_json::from_slice(&data)?)
    }

    fn reconcile_epub(&self, root: &Directory<'_>, intent: &Intent) -> Result<()> {
        self.reconcile_epub_with_sync(root, intent, File::sync_all)
    }

    fn reconcile_epub_with_sync(
        &self,
        root: &Directory<'_>,
        intent: &Intent,
        sync: impl Fn(&File) -> io::Result<()>,
    ) -> Result<()> {
        let (_, cleanup_error) = self.reconcile_epub_outcome(root, intent, sync, clear_intent)?;
        if let Some(error) = cleanup_error {
            return Err(error.into());
        }
        Ok(())
    }

    fn reconcile_epub_outcome(
        &self,
        root: &Directory<'_>,
        intent: &Intent,
        sync: impl Fn(&File) -> io::Result<()>,
        cleanup: impl Fn(&Directory<'_>) -> Result<()>,
    ) -> Result<(bool, Option<String>)> {
        let snapshot = self.journal.project()?;
        let current = snapshot
            .recovery_editions()
            .find(|(key, _)| *key == intent.key)
            .map(|(_, edition)| fingerprint(edition))
            .transpose()?;
        let committed = current.as_ref() == Some(&intent.after);
        if !committed && current != intent.before {
            return Err(
                "An edition changed during EPUB recovery. Resolve the Commonplace filing conflict."
                    .into(),
            );
        }
        if committed {
            for step in &intent.moves {
                // A committed destination proves the move completed, not who
                // recreated the source name. Leave that name alone and settle
                // only the private detach below.
                if !matches_inode(root, &step.after, &step.media, &step.inode)? {
                    move_file(root, step, true)?;
                }
            }
            settle_leftover_detaches(root, intent, true)?;
            for link in &intent.links {
                require_inode(root, &link.path, &link.media, &link.inode)?;
            }
        } else {
            for step in intent.moves.iter().rev() {
                move_file(root, step, false)?;
            }
            settle_leftover_detaches(root, intent, false)?;
            for link in intent.links.iter().rev() {
                let referenced = snapshot.recovery_editions().any(|(_, edition)| {
                    filing(edition, &link.media.sha256) == Some(link.path.as_str())
                        || (link.path == backup_path(&link.media.sha256)
                            && edition
                                .files
                                .iter()
                                .any(|file| file.sha256 == link.media.sha256))
                });
                // A pre-existing backup may have been hard-linked here
                // by a restore before our no-replace link ever succeeded.
                // The plan alone cannot prove we created that public name.
                let backup = backup_path(&link.media.sha256);
                if referenced
                    || (link.path != backup
                        && !intent.links.iter().any(|planned| planned.path == backup)
                        && name_holds(root, &backup, &link.inode)? == Some(true))
                {
                    continue;
                }
                // An unrelated file that took the planned name is not ours to
                // remove, even if it arrives after this check.
                if holds_inode(root, &link.path, &link.media, &link.inode)? {
                    let (folder, name) =
                        parent(root, &link.path, false)?.ok_or("Missing EPUB directory")?;
                    remove_checked(root, &folder, name, &link.inode)?;
                    sync(&folder.file)?;
                }
            }
        }
        // A previous attempt may have changed the names before a sync failed.
        // Sync even the paths that needed no further change on this attempt.
        for path in intent
            .moves
            .iter()
            .flat_map(|step| [&step.before, &step.after])
            .chain(intent.links.iter().map(|link| &link.path))
        {
            let (folders, _) = path.rsplit_once('/').ok_or("Invalid stored EPUB path")?;
            if let Some((folder, _)) = parent(root, path, false)? {
                sync(&folder.file)?;
            }
            if folders.starts_with("Books/")
                && let Some(books) = optional_dir(root, "Books")?
            {
                sync(&books.file)?;
            }
        }
        sync(&root.file)?;
        if committed {
            let cleanup_error = cleanup(root).err().map(|error| error.to_string());
            Ok((true, cleanup_error))
        } else {
            cleanup(root)?;
            Ok((false, None))
        }
    }
}

fn first_readable_spine(book: &mut EpubReader<File>) -> Result<()> {
    let mut last = None;
    for index in 0..book.package().spine.len() {
        match book.read_spine_item(index) {
            Ok(_) => return Ok(()),
            Err(error) => last = Some(error),
        }
    }
    Err(last.ok_or("The EPUB has no readable chapters")?.into())
}

#[cfg(test)]
std::thread_local! {
    static BEFORE_BACKUP_RELINK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_before_backup_relink() {
    if let Some(hook) = BEFORE_BACKUP_RELINK.with(|hook| hook.borrow_mut().take()) {
        hook();
    }
}

fn filing<'a>(edition: &'a Edition, hash: &str) -> Option<&'a str> {
    edition
        .bibliography
        .get(EPUB_FILING_FIELD)?
        .get(hash)?
        .as_str()
}

fn set_filing(edition: &mut Edition, hash: &str, path: &str) {
    let map = edition
        .bibliography
        .entry(EPUB_FILING_FIELD)
        .or_insert_with(|| json!({}));
    if !map.is_object() {
        *map = json!({});
    }
    map[hash] = json!(path);
}

fn filing_details(edition: &Edition) -> (Vec<AuthorName>, Option<i32>, Option<&str>) {
    let authors = edition
        .bibliography
        .get("author")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|author| {
            let field = |key: &str| author.get(key).and_then(Value::as_str).map(str::to_owned);
            AuthorName {
                sort_name: field("x-wros-sort-name"),
                family: field("family"),
                given: field("given"),
                literal: field("literal"),
            }
        })
        .collect();
    let label = edition.bibliography.get("edition").and_then(Value::as_str);
    (
        authors,
        edition.year().and_then(|year| i32::try_from(year).ok()),
        label,
    )
}

fn optional_dir<'a>(at: &Directory<'a>, name: &str) -> io::Result<Option<Directory<'a>>> {
    match at.child(OsStr::new(name), false) {
        Ok(directory) => Ok(Some(directory)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn names(directory: &Directory<'_>) -> io::Result<BTreeMap<String, Vec<String>>> {
    let mut result = BTreeMap::<String, Vec<String>>::new();
    for entry in fs::read_dir(directory.fd_path())? {
        if let Ok(name) = entry?.file_name().into_string() {
            result.entry(collision_key(&name)).or_default().push(name);
        }
    }
    Ok(result)
}

fn existing_readable(root: &Directory<'_>, file: &File) -> Result<Option<String>> {
    let Some(books) = optional_dir(root, "Books")? else {
        return Ok(None);
    };
    let inode = Inode::of(file)?;
    let mut found = None;
    for entry in fs::read_dir(books.fd_path())? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(author) = name.to_str().filter(|name| valid_component(name)) else {
            continue;
        };
        let folder = books.child(&name, false)?;
        for entry in fs::read_dir(folder.fd_path())? {
            let entry = entry?;
            if !entry.file_type()?.is_file() || entry.ino() != inode.number {
                continue;
            }
            let name = entry.file_name();
            let Some(name_text) = name.to_str().filter(|name| valid_component(name)) else {
                continue;
            };
            if !crate::library::epub::is_epub(Path::new(name_text)) {
                continue;
            }
            let candidate = folder.open_file(&name)?;
            if Inode::of(&candidate)? == inode {
                if found.is_some() {
                    return Err("Multiple readable names point to this EPUB".into());
                }
                found = Some(format!("Books/{author}/{name_text}"));
            }
        }
    }
    Ok(found)
}

fn valid_component(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part.len() <= epub_names::MAX_COMPONENT_BYTES
        && !part
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | '/'))
}

fn parent<'a, 'p>(
    root: &Directory<'a>,
    path: &'p str,
    create: bool,
) -> Result<Option<(Directory<'a>, &'p str)>> {
    let Some((folders, name)) = path.rsplit_once('/') else {
        return Err("Invalid stored EPUB path".into());
    };
    if !valid_component(name) {
        return Err("Invalid stored EPUB name".into());
    }
    let parts: Vec<_> = folders.split('/').collect();
    if !matches!(parts.as_slice(), ["files"] | ["Books", _])
        || !parts.iter().all(|part| valid_component(part))
    {
        return Err("Invalid stored EPUB folder".into());
    }
    if parts[0] == "files"
        && (name.len() != 64 || !name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return Err("Invalid EPUB fingerprint path".into());
    }
    let mut directory = None;
    for part in parts {
        let at = directory.as_ref().unwrap_or(root);
        directory = if create {
            Some(at.child(OsStr::new(part), true)?)
        } else {
            optional_dir(at, part)?
        };
        if directory.is_none() {
            return Ok(None);
        }
    }
    Ok(directory.map(|at| (at, name)))
}

fn backup_path(hash: &str) -> String {
    format!("files/{hash}")
}

fn verify_path(root: &Directory<'_>, path: &str, media: &Media) -> Result<Option<File>> {
    let Some((folder, name)) = parent(root, path, false)? else {
        return Ok(None);
    };
    match folder.verify(name, media) {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn verified_inode(
    root: &Directory<'_>,
    path: &str,
    media: &Media,
    inode: &Inode,
) -> Result<Option<File>> {
    let Some(file) = verify_path(root, path, media)? else {
        return Ok(None);
    };
    if Inode::of(&file)? != *inode {
        return Err(OCCUPIED.into());
    }
    Ok(Some(file))
}

// None means absent. A symlink is an occupant, never a path to follow.
fn name_holds(root: &Directory<'_>, path: &str, inode: &Inode) -> Result<Option<bool>> {
    let Some((folder, name)) = parent(root, path, false)? else {
        return Ok(None);
    };
    match fs::symlink_metadata(folder.fd_path().join(name)) {
        Ok(meta) => Ok(Some(
            meta.is_file() && meta.dev() == inode.device && meta.ino() == inode.number,
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn matches_inode(root: &Directory<'_>, path: &str, media: &Media, inode: &Inode) -> Result<bool> {
    Ok(verified_inode(root, path, media, inode)?.is_some())
}

/// Like `verified_inode`, but a different file at the path is "not ours", not an error.
fn holds_inode_file(
    root: &Directory<'_>,
    path: &str,
    media: &Media,
    inode: &Inode,
) -> Result<Option<File>> {
    if name_holds(root, path, inode)? != Some(true) {
        return Ok(None);
    }
    match verified_inode(root, path, media, inode) {
        Err(error) if is_unrelated(error.as_ref()) => Ok(None),
        other => other,
    }
}

/// Like `matches_inode`, but a different file at the path is "not ours", not an error.
fn holds_inode(root: &Directory<'_>, path: &str, media: &Media, inode: &Inode) -> Result<bool> {
    Ok(holds_inode_file(root, path, media, inode)?.is_some())
}

fn is_unrelated(error: &(dyn std::error::Error + Send + Sync)) -> bool {
    let text = error.to_string();
    text == OCCUPIED || text == Directory::DIFFERS
}

/// Verify the backup entry under the held publication guard. A damaged entry is
/// preserved in `.wros-damaged-epub` and atomically replaced with the verified
/// original so `files/<sha256>` is never absent.
fn verify_backup(
    root: &Directory<'_>,
    hash: &str,
    media: &Media,
    replacement: Option<&File>,
) -> Result<Option<File>> {
    let path = backup_path(hash);
    // Validate the fingerprint before using it in a staging name.
    let _ = parent(root, &path, false)?;
    if let Some(kept) = optional_dir(root, DAMAGED)? {
        super::retry_repair_link(root, &kept, hash)?;
    }
    match verify_path(root, &path, media) {
        Err(error) if error.to_string() == Directory::DIFFERS => {
            let Some(replacement) = replacement else {
                return Err(error);
            };
            // Backup inventories refuse any name in `files/` that is not a
            // fingerprint, so the damaged copy and staging name live in their
            // own folder while `files/<sha256>` is atomically replaced.
            let (folder, name) = parent(root, &path, false)?.ok_or("Missing EPUB folder")?;
            let damaged = folder.open_file(OsStr::new(name))?;
            let damaged_inode = Inode::of(&damaged)?;
            let kept = root.child(OsStr::new(DAMAGED), true)?;
            let mut number = 0_u32;
            loop {
                let aside = format!("{name}.{number}");
                match kept.link(&damaged, &aside) {
                    Ok(()) => break,
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                    Err(error) => return Err(error.into()),
                }
            }
            let staged_name = format!(".{name}.replace.pending");
            kept.link(replacement, &staged_name)?;
            #[cfg(test)]
            run_test_hook(&AFTER_REPLACEMENT_STAGED);
            let remove_staged = || super::remove_repair_link(&kept, &staged_name);
            // A failed recheck must not leave the hidden staging link behind.
            let current = match folder
                .open_file(OsStr::new(name))
                .and_then(|current| Inode::of(&current))
            {
                Ok(current) => current,
                Err(error) => {
                    remove_staged()?;
                    return Err(error.into());
                }
            };
            if current != damaged_inode {
                remove_staged()?;
                return Err(OCCUPIED.into());
            }
            #[cfg(test)]
            run_test_hook(&BEFORE_BACKUP_SWAP);
            if let Err(error) = exchange_entries(&kept, &staged_name, &folder, name) {
                remove_staged()?;
                return Err(error.into());
            }
            // The staged name now holds whatever `files/<sha256>` held at the
            // swap. Anything other than the damaged copy already kept aside was
            // written by someone else in the meantime: keep it too. Only then is
            // the staged name ours to remove, and only then are the folders
            // synced, so a failing sync can't cost the displaced file its bytes.
            let displaced = kept.open_file(OsStr::new(&staged_name))?;
            if Inode::of(&displaced)? != damaged_inode {
                let mut number = 0_u32;
                loop {
                    let aside = format!("{name}.{number}");
                    match kept.link(&displaced, &aside) {
                        Ok(()) => break,
                        Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                        Err(error) => return Err(error.into()),
                    }
                }
            }
            sync_after_swap(&folder, 0)?;
            sync_after_swap(&kept, 1)?;
            remove_staged()?;
            kept.file.sync_all()?;
            verify_path(root, &path, media)
        }
        other => other,
    }
}

#[cfg(test)]
std::thread_local! {
    static AFTER_REPLACEMENT_STAGED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static BEFORE_BACKUP_SWAP: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static FAIL_SYNC_AFTER_SWAP: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
    static BEFORE_MOVE_LINK: TestHook = const { std::cell::RefCell::new(None) };
    static BEFORE_DETACH: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static FAIL_REFILE_AFTER_LINK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_SYNC_AFTER_DETACH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
type TestHook = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;

#[cfg(test)]
fn run_test_hook(hook: &'static std::thread::LocalKey<TestHook>) {
    if let Some(run) = hook.with(|hook| hook.borrow_mut().take()) {
        run();
    }
}

fn exchange_entries(
    source: &Directory<'_>,
    before: &str,
    target: &Directory<'_>,
    after: &str,
) -> io::Result<()> {
    let before = CString::new(before.as_bytes())?;
    let after = CString::new(after.as_bytes())?;
    // Atomically swap the staged replacement with the backup entry, so no
    // concurrent reader or backup sees a missing `files/<sha256>` entry and
    // the displaced entry survives under the staged name.
    if unsafe {
        libc::renameat2(
            source.file.as_raw_fd(),
            before.as_ptr(),
            target.file.as_raw_fd(),
            after.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    } == -1
    {
        return Err(io::Error::last_os_error());
    }
    // The caller syncs both folders once the displaced entry is safe.
    Ok(())
}

/// Sync a folder after a backup swap. Tests can make sync `which` (0: the
/// backup's folder, 1: the folder of kept copies) fail once.
fn sync_after_swap(folder: &Directory<'_>, which: u8) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_SYNC_AFTER_SWAP.with(|fail| fail.get() == Some(which)) {
        FAIL_SYNC_AFTER_SWAP.with(|fail| fail.set(None));
        return Err(io::Error::other("injected folder sync failure"));
    }
    #[cfg(not(test))]
    let _ = which;
    folder.file.sync_all()
}

fn require_inode(root: &Directory<'_>, path: &str, media: &Media, inode: &Inode) -> Result<()> {
    if !matches_inode(root, path, media, inode)? {
        return Err("A published EPUB went missing during recovery".into());
    }
    Ok(())
}

fn move_file(root: &Directory<'_>, step: &Move, forward: bool) -> Result<()> {
    move_file_with_hook(root, step, forward, false, || {})
}

fn remove_if_holds_inode(root: &Directory<'_>, path: &str, inode: &Inode) -> Result<()> {
    if name_holds(root, path, inode)? == Some(true)
        && let Some((source, name)) = parent(root, path, false)?
    {
        remove_checked(root, &source, name, inode)?;
    }
    Ok(())
}

/// Remove `folder/name` only if it is still the checked inode. Removing by
/// name after a separate check could delete an outside replacement that took
/// the name in between, so the entry is first detached to a private name with
/// a no-replace rename and checked there. An entry that turns out not to be
/// ours goes back to its name, or aside into `.wros-damaged-epub` if the name
/// was taken again meanwhile. Nothing is synced until the detached entry has
/// been removed, restored or set aside, so a failing sync never leaves it
/// under the private name. Returns whether the checked inode was removed.
fn remove_checked(
    root: &Directory<'_>,
    folder: &Directory<'_>,
    name: &str,
    inode: &Inode,
) -> Result<bool> {
    #[cfg(test)]
    run_test_hook(&BEFORE_DETACH);
    let private = detach_name(name, inode);
    match folder.rename_unsynced(name, folder, &private) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    }
    let removed = settle_detached(root, folder, &private, name, inode)?;
    sync_after_detach(folder)?;
    Ok(removed)
}

/// Decide the fate of an entry at `folder/private`: remove it if it is the
/// checked inode, otherwise put it back at `name`, or aside into
/// `.wros-damaged-epub` under a name that fits if `name` is taken.
fn settle_detached(
    root: &Directory<'_>,
    folder: &Directory<'_>,
    private: &str,
    name: &str,
    inode: &Inode,
) -> Result<bool> {
    let detached = fs::symlink_metadata(folder.fd_path().join(private))?;
    if detached.is_file()
        && detached.dev() == inode.device
        && detached.ino() == inode.number
        && super::filing::retire_detach(
            folder,
            private,
            inode.device,
            inode.number,
            detached.nlink() > 1,
        )?
    {
        return Ok(true);
    }
    match folder.rename_unsynced(private, folder, name) {
        Ok(()) => return Ok(false),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    set_aside(root, folder, private, name)?;
    Ok(false)
}

/// `name.number`, with `name` cut short at a character boundary so the whole
/// stays within the filesystem's name limit.
fn aside_name(name: &str, number: u32) -> String {
    let suffix = format!(".{number}");
    let mut end = name.len().min(MAX_NAME_BYTES.saturating_sub(suffix.len()));
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &name[..end])
}

/// Sync a folder once its detached entry is settled. Tests can make it fail once.
fn sync_after_detach(folder: &Directory<'_>) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_SYNC_AFTER_DETACH.with(|fail| fail.replace(false)) {
        return Err(io::Error::other("injected folder sync failure"));
    }
    folder.file.sync_all()
}

// Reconstruct only the private names belonging to this intent. A sibling
// with the same prefix may be unrelated.
fn detach_name(name: &str, inode: &Inode) -> String {
    format!(
        "{DETACH_PREFIX}{}.{}.{:x}",
        inode.device,
        inode.number,
        Sha256::digest(name.as_bytes())
    )
}

fn settle_leftover_detaches(root: &Directory<'_>, intent: &Intent, committed: bool) -> Result<()> {
    let settle = |path: &str, inode: &Inode, media: &Media| -> Result<()> {
        let Some((folder, name)) = parent(root, path, false)? else {
            return Ok(());
        };
        let private = detach_name(name, inode);
        super::filing::clean_detach(
            &folder,
            &private,
            inode.device,
            inode.number,
            media,
            |entry, _| set_aside(root, &folder, entry, name),
        )?;
        Ok(())
    };
    for step in &intent.moves {
        let kept = if committed { &step.after } else { &step.before };
        if name_holds(root, kept, &step.inode)? != Some(true) {
            return Err(OCCUPIED.into());
        }
        settle(&step.before, &step.inode, &step.media)?;
        settle(&step.after, &step.inode, &step.media)?;
    }
    if !committed {
        for link in &intent.links {
            settle(&link.path, &link.inode, &link.media)?;
        }
    }
    Ok(())
}

/// Move `folder/private` into `.wros-damaged-epub` under a name that fits.
fn set_aside(
    root: &Directory<'_>,
    folder: &Directory<'_>,
    private: &str,
    name: &str,
) -> Result<()> {
    let kept = root.child(OsStr::new(DAMAGED), true)?;
    let mut number = 0_u32;
    loop {
        match folder.rename_unsynced(private, &kept, &aside_name(name, number)) {
            Ok(()) => {
                kept.file.sync_all()?;
                return Ok(());
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error.into()),
        }
    }
}

fn move_file_with_hook(
    root: &Directory<'_>,
    step: &Move,
    forward: bool,
    publishing: bool,
    before_publish: impl FnOnce(),
) -> Result<()> {
    let (from, to) = if forward {
        (&step.before, &step.after)
    } else {
        (&step.after, &step.before)
    };
    // Undoing a move that never happened can find an unrelated file at the
    // name it would have moved to. Leave that file alone and keep rolling back.
    let source_file = if forward {
        match verified_inode(root, from, &step.media, &step.inode) {
            // A finished move that kept an outside replacement at the old name:
            // the verified EPUB is already at its destination. Without it, an
            // unrelated file at the source is still a conflict.
            Err(error)
                if is_unrelated(error.as_ref())
                    && matches_inode(root, to, &step.media, &step.inode)? =>
            {
                None
            }
            other => other?,
        }
    } else {
        holds_inode_file(root, from, &step.media, &step.inode)?
    };
    // With a verified descriptor in hand only the directory entries need
    // checking. Without it, replay must verify the contents at the target.
    let at_target = if source_file.is_some() {
        match name_holds(root, to, &step.inode)? {
            Some(false) if !forward => {
                let (folder, name) = parent(root, to, false)?.ok_or("Missing Library folder")?;
                set_aside(root, &folder, name, name)?;
                folder.file.sync_all()?;
                false
            }
            Some(false) => return Err(OCCUPIED.into()),
            other => other.unwrap_or(false),
        }
    } else {
        matches_inode(root, to, &step.media, &step.inode)?
    };
    if at_target && publishing {
        return Err(OCCUPIED.into());
    }
    before_publish();
    match (source_file, at_target) {
        // On rollback an intact original is enough. The intent describes a
        // plan, not proof that our no-clobber link created the other name.
        // Even after a crash, never unlink a possible outside hard link.
        (_, true) if !forward => Ok(()),
        (None, true) => Ok(()),
        (Some(_), true) => remove_if_holds_inode(root, from, &step.inode),
        (Some(verified_source), false) => {
            let (destination, after) = parent(root, to, true)?.ok_or("Missing EPUB folder")?;
            destination.link(&verified_source, after)?;
            if name_holds(root, to, &step.inode)? != Some(true) {
                return Err(OCCUPIED.into());
            }
            remove_if_holds_inode(root, from, &step.inode)?;
            Ok(())
        }
        (None, false) => Err("An EPUB move conflicts with an outside change in Commonplace".into()),
    }
}

fn fingerprint(edition: &Edition) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(edition)?)
    ))
}

fn write_intent(root: &Directory<'_>, intent: &Intent) -> Result<()> {
    save_intent(root, intent, false)
}

fn save_intent(root: &Directory<'_>, intent: &Intent, replace: bool) -> Result<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(root.fd_path())?;
    let data = serde_json::to_vec(intent)?;
    if data.len() as u64 > MAX_INTENT {
        return Err("Too many EPUB paths changed in this edition".into());
    }
    temporary.write_all(&data)?;
    temporary.as_file().sync_all()?;
    if replace {
        temporary.persist(root.fd_path().join(INTENT))?;
    } else {
        temporary.persist_noclobber(root.fd_path().join(INTENT))?;
    }
    root.file.sync_all()?;
    Ok(())
}

fn clear_intent(root: &Directory<'_>) -> Result<()> {
    match fs::remove_file(root.fd_path().join(INTENT)) {
        Ok(()) => root.file.sync_all()?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    use crate::library::epub::stage_local;

    use super::*;

    fn fixture(root: &Path) -> PathBuf {
        let project = root.join("draft");
        let chapter = project.join("manuscript/01-Part/01-Chapter");
        fs::create_dir_all(&chapter).unwrap();
        fs::write(project.join("novel.toml"), "title = \"Tide\"").unwrap();
        fs::write(chapter.join("01-Scene.md"), "The tide turned.").unwrap();
        let project = grimoire_core::project::Project::load(&project).unwrap();
        let report = grimoire_core::export::export(
            &project,
            &grimoire_core::export::ExportOptions {
                docx: false,
                pdf: false,
                epub: true,
                markdown: false,
                paperback: false,
                paperback_pdf: false,
                trim: None,
                parts: None,
                scope: grimoire_core::export::Scope::Whole,
            },
        )
        .unwrap();
        report
            .files
            .into_iter()
            .find(|path| path.extension() == Some(OsStr::new("epub")))
            .unwrap()
    }

    fn edition(title: &str, family: &str) -> Edition {
        Edition::new(
            json!({
                "id": "source", "type": "book", "title": title,
                "author": [{ "family": family, "given": "Mira" }],
                "issued": { "date-parts": [[2019]] }
            })
            .as_object()
            .unwrap()
            .clone(),
            0,
        )
    }

    fn stage(library: &Path, path: &Path) -> StagedEpub {
        stage_local(
            library,
            path.parent().unwrap(),
            path,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap()
    }

    fn saved(outcome: EpubImport) -> (EditionKey, Media) {
        match outcome {
            EpubImport::Saved { key, media, .. } => (key, media),
            EpubImport::Duplicate { .. } => panic!("expected saved EPUB"),
        }
    }

    #[test]
    fn files_and_shares_verified_bytes_without_replacing_a_caseless_neighbour() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let file = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let author = library.join("Books/Rao_Mira");
        fs::create_dir_all(&author).unwrap();
        fs::write(author.join("ALONG_THE_ESTUARY.EPUB"), b"my own file").unwrap();
        let staged = stage(&library, &file);
        assert!(
            stage_local(
                &library,
                file.parent().unwrap(),
                &file,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
        let from = edition("Along the Estuary", "Rao");
        let (key, media) = saved(
            brain
                .import_epub(EpubDestination::New(from), &staged, false)
                .unwrap(),
        );
        let backed = library.join(backup_path(&media.sha256));
        let readable = author.join("Along_the_Estuary_2019.epub");
        assert_eq!(
            fs::metadata(&backed).unwrap().ino(),
            fs::metadata(&readable).unwrap().ino()
        );
        assert_eq!(
            fs::read(author.join("ALONG_THE_ESTUARY.EPUB")).unwrap(),
            b"my own file"
        );
        assert_eq!(
            brain
                .open_epub(key, &media.sha256)
                .unwrap()
                .package()
                .metadata
                .titles[0],
            "Tide"
        );

        let other = brain
            .create_work(Place::default(), edition("Another edition", "Rao"))
            .unwrap();
        assert!(matches!(
            brain.import_epub(EpubDestination::Existing(other), &staged, false).unwrap(),
            EpubImport::Duplicate { key: found, .. } if found == key
        ));
        saved(
            brain
                .import_epub(EpubDestination::Existing(other), &staged, true)
                .unwrap(),
        );
        let mut corrected = brain.edition(key).unwrap().unwrap();
        corrected
            .bibliography
            .insert("title".into(), json!("At High Water"));
        corrected
            .bibliography
            .insert("author".into(), json!([{"family":"Lee","given":"Mira"}]));
        let paths = brain.preview_epub_edition(key, &corrected).unwrap();
        assert_eq!(
            paths.proposed().collect::<Vec<_>>(),
            ["Books/Lee_Mira/At_High_Water.epub"]
        );
        brain.confirm_epub_edition(key, corrected, paths).unwrap();
        assert!(!readable.exists());
        let expected = "Books/Lee_Mira/At_High_Water.epub";
        assert_eq!(
            brain.epub_attachments(other).unwrap()[0]
                .filed_path
                .as_deref(),
            Some(expected)
        );
        assert_eq!(
            fs::metadata(library.join(expected)).unwrap().ino(),
            fs::metadata(backed).unwrap().ino()
        );
        assert!(
            !brain
                .edition(key)
                .unwrap()
                .unwrap()
                .source_bibliography()
                .contains_key(EPUB_FILING_FIELD)
        );
    }

    #[test]
    fn reconciles_interrupted_rename_against_the_durable_edition() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let file = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let staged = stage(&library, &file);
        let (key, media) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Before", "Rao")),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let current = brain.edition(key).unwrap().unwrap();
        let mut corrected = current.clone();
        corrected
            .bibliography
            .insert("title".into(), json!("After"));
        let EpubPaths { moves, .. } = brain.preview_epub_edition(key, &corrected).unwrap();
        let old = moves[0].before.clone();
        let new = moves[0].after.clone();
        set_filing(&mut corrected, &media.sha256, &new);
        let intent = Intent {
            key,
            before: Some(fingerprint(&current).unwrap()),
            after: fingerprint(&corrected).unwrap(),
            links: Vec::new(),
            moves,
        };
        let root = Directory::open(&library).unwrap();
        write_intent(&root, &intent).unwrap();
        move_file(&root, &intent.moves[0], true).unwrap();
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(library.join(&old).is_file());
        assert!(!library.join(&new).exists());
        assert_eq!(brain.edition(key).unwrap(), Some(current));

        let guard = brain.journal.lock_library_publication().unwrap();
        write_intent(&root, &intent).unwrap();
        move_file(&root, &intent.moves[0], true).unwrap();
        let edit = brain
            .local_edit(Change::PutEdition {
                key,
                edition: corrected.clone(),
            })
            .unwrap();
        brain.journal.append_with_publication(edit, &guard).unwrap();
        drop(guard);
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(!library.join(&old).exists());
        assert!(library.join(&new).is_file());
        assert_eq!(brain.edition(key).unwrap(), Some(corrected));
        // A crash left a private detach and another writer restored the old
        // public name. Replaying again must not detach that name a second time.
        let old_path = library.join(&old);
        let private = old_path.with_file_name(detach_name(
            old_path.file_name().unwrap().to_str().unwrap(),
            &intent.moves[0].inode,
        ));
        fs::hard_link(library.join(&new), &private).unwrap();
        fs::hard_link(library.join(&new), &old_path).unwrap();
        write_intent(&root, &intent).unwrap();
        drop(brain);
        let _reopened = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(!private.exists());
        assert!(!library.join(INTENT).exists());
        assert_eq!(
            fs::metadata(old_path).unwrap().ino(),
            intent.moves[0].inode.number
        );
        assert_eq!(
            fs::metadata(library.join(&new)).unwrap().ino(),
            fs::metadata(library.join(backup_path(&media.sha256)))
                .unwrap()
                .ino()
        );
    }

    /// The record as RC36 writes it, byte for byte, and what finishing it does. RC36 can leave
    /// one behind for a later version to finish.
    #[test]
    fn an_interrupted_rc36_move_is_finished_on_open() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let file = fixture(temp.path());
        let staged = stage(&library, &file);
        let (key, media) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Before", "Rao")),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let current = brain.edition(key).unwrap().unwrap();
        let mut updated = current.clone();
        updated.bibliography.insert("title".into(), json!("After"));
        let EpubPaths { moves, .. } = brain.preview_epub_edition(key, &updated).unwrap();
        set_filing(&mut updated, &media.sha256, &moves[0].after);
        let old = library.join("Books/Rao_Mira/Before.epub");
        let new = library.join("Books/Rao_Mira/After.epub");
        let bytes = fs::read(&old).unwrap();
        let entry = fs::metadata(&old).unwrap();
        let OpId { clock, device } = key.edition;
        let record = format!(
            concat!(
                r#"{{"key":{{"work":{{"Note":{{"clock":{clock},"device":{device}}}}},"#,
                r#""edition":{{"clock":{clock},"device":{device}}}}},"#,
                r#""before":"{before}","after":"{after}","links":[],"moves":[{{"#,
                r#""media":{{"sha256":"{hash}","size":{size},"name":"{name}","kind":"Epub"}},"#,
                r#""before":"Books/Rao_Mira/Before.epub","after":"Books/Rao_Mira/After.epub","#,
                r#""inode":{{"device":{disk},"number":{number}}}}}]}}"#
            ),
            clock = clock,
            device = device,
            before = fingerprint(&current).unwrap(),
            after = fingerprint(&updated).unwrap(),
            hash = media.sha256,
            size = media.size,
            name = media.name,
            disk = entry.dev(),
            number = entry.ino(),
        );
        let intent = Intent {
            key,
            before: Some(fingerprint(&current).unwrap()),
            after: fingerprint(&updated).unwrap(),
            links: Vec::new(),
            moves,
        };
        assert_eq!(serde_json::to_string(&intent).unwrap(), record);

        // The edition was saved, but the file hadn't moved yet.
        let edit = brain
            .local_edit(Change::PutEdition {
                key,
                edition: updated.clone(),
            })
            .unwrap();
        let guard = brain.journal.lock_library_publication().unwrap();
        brain.journal.append_with_publication(edit, &guard).unwrap();
        drop(guard);
        drop(brain);
        let marker = library.join(".wros-epub-publication-v1");
        fs::write(&marker, record).unwrap();

        let mut reopened = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(!marker.exists());
        assert!(!old.exists());
        assert_eq!(fs::read(&new).unwrap(), bytes);
        let backup = library.join("files").join(&media.sha256);
        assert_eq!(fs::read(&backup).unwrap(), bytes);
        assert_eq!(fs::metadata(&new).unwrap().ino(), entry.ino());
        assert_eq!(fs::metadata(&backup).unwrap().ino(), entry.ino());
        assert_eq!(reopened.edition(key).unwrap(), Some(updated));
    }

    #[test]
    fn backup_bytes_recreate_a_missing_name_and_repair_preserves_a_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Tide", "Rao")),
                    &stage(&library, &source),
                    false,
                )
                .unwrap(),
        );
        let base = library.join("Books/Rao_Mira/Tide.epub");
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(&base).unwrap();
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        assert_eq!(
            fs::metadata(&base).unwrap().ino(),
            fs::metadata(&backed).unwrap().ino()
        );
        fs::remove_file(&base).unwrap();
        fs::write(&base, b"an unrelated replacement").unwrap();
        assert!(brain.open_epub(key, &media.sha256).is_err());
        brain.restore_epub(key, &media.sha256, None).unwrap();
        assert_eq!(fs::read(&base).unwrap(), b"an unrelated replacement");
        let restored = library.join("Books/Rao_Mira/Tide_2019.epub");
        assert_eq!(
            fs::metadata(restored).unwrap().ino(),
            fs::metadata(&backed).unwrap().ino()
        );
        assert!(brain.open_epub(key, &media.sha256).is_ok());
    }

    #[test]
    fn reopening_rolls_back_uncommitted_import_names_and_keeps_a_committed_import() {
        let temp = tempfile::tempdir().unwrap();
        let source = fixture(temp.path());
        for phase in 0..=3 {
            let library = temp.path().join(format!("library-{phase}"));
            let cache = temp.path().join(format!("cache-{phase}"));
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let staged = stage(&library, &source);
            let media = staged.media().clone();
            let saved = backup_path(&media.sha256);
            let filed = "Books/Rao_Mira/Tide.epub";
            let mut edition = edition("Tide", "Rao");
            set_filing(&mut edition, &media.sha256, filed);
            edition.files.push(media.clone());
            let after = fingerprint(&edition).unwrap();
            brain.refresh_view().unwrap();
            let edit = brain
                .local_edit(Change::CreateWork {
                    place: Place::default(),
                    edition,
                })
                .unwrap();
            let key = EditionKey {
                work: NodeId::Note(edit.id),
                edition: edit.id,
            };
            let links = [saved.as_str(), filed]
                .into_iter()
                .map(|path| Link {
                    media: media.clone(),
                    path: path.into(),
                    inode: Inode::of(&staged.file).unwrap(),
                })
                .collect();
            let intent = Intent {
                key,
                before: None,
                after,
                links,
                moves: Vec::new(),
            };
            let root = Directory::open(&library).unwrap();
            let guard = brain.journal.lock_library_publication().unwrap();
            write_intent(&root, &intent).unwrap();
            for step in intent.links.iter().take(phase) {
                let (folder, name) = parent(&root, &step.path, true).unwrap().unwrap();
                folder.link(&staged.file, name).unwrap();
            }
            let committed = phase == 3;
            if committed {
                brain.journal.append_with_publication(edit, &guard).unwrap();
            }
            drop(guard);
            drop(brain);
            drop(staged);
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            assert_eq!(brain.edition(key).unwrap().is_some(), committed);
            assert_eq!(library.join(filed).exists(), committed);
            assert_eq!(library.join(saved).exists(), committed);
            assert!(!library.join(INTENT).exists());
        }
    }

    fn imported(brain: &mut PagedBrain, library: &Path, source: &Path) -> (EditionKey, Media) {
        saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Tide", "Rao")),
                    &stage(library, source),
                    false,
                )
                .unwrap(),
        )
    }

    #[test]
    fn repair_refuses_separate_copies_then_restores_the_original_name() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let edition = brain.edition(key).unwrap().unwrap();
        let path = library.join(filing(&edition, &media.sha256).unwrap());
        let backup = library.join(backup_path(&media.sha256));
        fs::remove_file(&path).unwrap();
        fs::copy(&source, &path).unwrap();
        let error = brain.restore_epub(key, &media.sha256, None).unwrap_err();
        assert!(error.to_string().contains("separate files"));
        assert!(path.is_file());
        assert_ne!(
            fs::metadata(&backup).unwrap().ino(),
            fs::metadata(&path).unwrap().ino()
        );

        fs::remove_file(&path).unwrap();
        fs::remove_file(&backup).unwrap();
        let staged = stage(&library, &source);
        brain
            .restore_epub(key, &media.sha256, Some(&staged))
            .unwrap();
        assert_eq!(brain.edition(key).unwrap().unwrap(), edition);
        assert_eq!(
            fs::metadata(&backup).unwrap().ino(),
            fs::metadata(&path).unwrap().ino()
        );
    }

    #[test]
    fn filing_recovery_ignores_unusable_path_components() {
        let temp = tempfile::tempdir().unwrap();
        let root = Directory::open(temp.path()).unwrap();
        let good = "Books/Rao/Tide.epub";
        let (folder, name) = parent(&root, good, true).unwrap().unwrap();
        fs::write(folder.fd_path().join(name), b"tide").unwrap();
        let file = folder.open_file(OsStr::new(name)).unwrap();
        let invalid = root
            .child(OsStr::new("Books"), false)
            .unwrap()
            .child(OsStr::new(r"Bad\Folder"), true)
            .unwrap();
        invalid.link(&file, "Tide.epub").unwrap();
        folder.link(&file, r"Bad\Name.epub").unwrap();
        assert_eq!(
            existing_readable(&root, &file).unwrap().as_deref(),
            Some(good)
        );
        fs::remove_file(folder.fd_path().join(name)).unwrap();
        assert_eq!(existing_readable(&root, &file).unwrap(), None);
    }

    #[test]
    fn a_lost_backup_link_is_rebuilt_from_the_readable_name_without_a_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(&backed).unwrap();
        let pending = library.join(".wros-media-publication-v1");
        fs::write(&pending, b"interrupted").unwrap();
        brain.restore_epub(key, &media.sha256, None).unwrap();
        assert_eq!(fs::read(pending).unwrap(), b"interrupted");
        assert_eq!(
            fs::metadata(library.join("Books/Rao_Mira/Tide.epub"))
                .unwrap()
                .ino(),
            fs::metadata(&backed).unwrap().ino()
        );
    }

    #[test]
    fn a_verified_original_repairs_a_damaged_backup_and_keeps_the_damaged_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let base = library.join("Books/Rao_Mira/Tide.epub");
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(&base).unwrap();
        fs::remove_file(&backed).unwrap();
        fs::write(&backed, b"damaged bytes").unwrap();
        assert!(brain.restore_epub(key, &media.sha256, None).is_err());
        let staged = stage(&library, &source);
        brain
            .restore_epub(key, &media.sha256, Some(&staged))
            .unwrap();
        let damaged = library.join(format!("{DAMAGED}/{}.0", media.sha256));
        assert_eq!(fs::read(damaged).unwrap(), b"damaged bytes");
        assert!(brain.open_epub(key, &media.sha256).is_ok());
    }

    #[test]
    fn cr262_4968535303_a_failed_epub_backup_recheck_leaves_no_staging_link() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(library.join("Books/Rao_Mira/Tide.epub")).unwrap();
        fs::remove_file(&backed).unwrap();
        fs::write(&backed, b"damaged bytes").unwrap();

        // The damaged backup disappears after the replacement is staged.
        let gone = backed.clone();
        AFTER_REPLACEMENT_STAGED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || fs::remove_file(&gone).unwrap()));
        });
        let staged = stage(&library, &source);
        assert!(
            brain
                .restore_epub(key, &media.sha256, Some(&staged))
                .is_err()
        );
        let staging: Vec<String> = fs::read_dir(library.join(DAMAGED))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains(".replace."))
            .collect();
        assert!(staging.is_empty(), "stale staging links: {staging:?}");
    }

    #[test]
    fn cr262_4968535315_a_file_written_during_the_epub_backup_swap_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(library.join("Books/Rao_Mira/Tide.epub")).unwrap();
        fs::remove_file(&backed).unwrap();
        fs::write(&backed, b"damaged bytes").unwrap();

        // Another process replaces files/<sha256> after the recheck.
        let late = backed.clone();
        BEFORE_BACKUP_SWAP.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::remove_file(&late).unwrap();
                fs::write(&late, b"written during the swap").unwrap();
            }));
        });
        let staged = stage(&library, &source);
        brain
            .restore_epub(key, &media.sha256, Some(&staged))
            .unwrap();
        assert_eq!(sha256_hex(&backed), media.sha256);
        // The repaired backup holds the original, and the late file is kept.
        let kept: Vec<Vec<u8>> = fs::read_dir(library.join(DAMAGED))
            .unwrap()
            .map(|entry| fs::read(entry.unwrap().path()).unwrap())
            .collect();
        assert!(
            kept.iter().any(|bytes| bytes == b"written during the swap"),
            "the displaced file must be kept"
        );
    }

    #[test]
    fn cr262_4981782584_a_failed_sync_after_the_epub_backup_swap_keeps_the_displaced_file() {
        // Each of the two folder syncs after the swap fails once in turn.
        for which in [0_u8, 1] {
            let temp = tempfile::tempdir().unwrap();
            let library = temp.path().join("Commonplace");
            let cache = temp.path().join("cache");
            let source = fixture(temp.path());
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let (key, media) = imported(&mut brain, &library, &source);
            let backed = library.join(backup_path(&media.sha256));
            fs::remove_file(library.join("Books/Rao_Mira/Tide.epub")).unwrap();
            fs::remove_file(&backed).unwrap();
            fs::write(&backed, b"damaged bytes").unwrap();
            let late = backed.clone();
            BEFORE_BACKUP_SWAP.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    fs::remove_file(&late).unwrap();
                    fs::write(&late, b"written during the swap").unwrap();
                }));
            });
            FAIL_SYNC_AFTER_SWAP.with(|fail| fail.set(Some(which)));
            let staged = stage(&library, &source);
            let result = brain.restore_epub(key, &media.sha256, Some(&staged));
            FAIL_SYNC_AFTER_SWAP.with(|fail| fail.set(None));
            assert!(result.is_err(), "sync {which}: the failed sync is reported");
            let pending = library
                .join(DAMAGED)
                .join(format!(".{}.replace.pending", media.sha256));
            assert!(pending.exists());
            drop(brain);
            let _reopened = PagedBrain::open_library(&library, &cache).unwrap();
            assert!(!pending.exists());
            let kept: Vec<Vec<u8>> = fs::read_dir(library.join(DAMAGED))
                .unwrap()
                .map(|entry| fs::read(entry.unwrap().path()).unwrap())
                .collect();
            assert!(
                kept.iter().any(|bytes| bytes == b"written during the swap"),
                "sync {which}: the displaced file must be kept"
            );
        }
    }

    #[test]
    fn a_restored_book_can_be_shared_before_it_is_opened() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (_, media) = imported(&mut brain, &library, &source);
        fs::remove_file(library.join("Books/Rao_Mira/Tide.epub")).unwrap();
        let outcome = brain
            .import_epub(
                EpubDestination::New(edition("Another", "Lee")),
                &stage(&library, &source),
                false,
            )
            .unwrap();
        assert!(matches!(outcome, EpubImport::Duplicate { .. }));
        assert!(library.join("Books/Rao_Mira/Tide.epub").exists());
        assert_eq!(media.sha256.len(), 64);
    }

    fn second_fixture(root: &Path) -> PathBuf {
        let project = root.join("draft2");
        let chapter = project.join("manuscript/01-Part/01-Chapter");
        fs::create_dir_all(&chapter).unwrap();
        fs::write(project.join("novel.toml"), "title = \"Surf\"").unwrap();
        fs::write(chapter.join("01-Scene.md"), "The surf rose.").unwrap();
        let project = grimoire_core::project::Project::load(&project).unwrap();
        grimoire_core::export::export(
            &project,
            &grimoire_core::export::ExportOptions {
                docx: false,
                pdf: false,
                epub: true,
                markdown: false,
                paperback: false,
                paperback_pdf: false,
                trim: None,
                parts: None,
                scope: grimoire_core::export::Scope::Whole,
            },
        )
        .unwrap()
        .files
        .into_iter()
        .find(|path| path.extension() == Some(OsStr::new("epub")))
        .unwrap()
    }

    fn pending_key(brain: &mut PagedBrain) -> EditionKey {
        brain.refresh_view().unwrap();
        let edit = brain
            .local_edit(Change::CreateWork {
                place: Place::default(),
                edition: edition("Tide", "Rao"),
            })
            .unwrap();
        EditionKey {
            work: NodeId::Note(edit.id),
            edition: edit.id,
        }
    }

    #[test]
    fn rollback_of_a_rename_keeps_going_when_a_later_target_was_taken() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let root = Directory::open(&library).unwrap();
        // The first rename happened; the second target was taken by another file.
        let step = |source: PathBuf, at: &str, before: &str, after: &str| {
            let staged = stage(&library, &source);
            let (folder, name) = parent(&root, at, true).unwrap().unwrap();
            folder.link(&staged.file, name).unwrap();
            Move {
                media: staged.media().clone(),
                before: before.into(),
                after: after.into(),
                inode: Inode::of(&staged.file).unwrap(),
            }
        };
        let first = step(
            fixture(temp.path()),
            "Books/Rao_Mira/Uno.epub",
            "Books/Rao_Mira/One.epub",
            "Books/Rao_Mira/Uno.epub",
        );
        let second = step(
            second_fixture(temp.path()),
            "Books/Rao_Mira/Two.epub",
            "Books/Rao_Mira/Two.epub",
            "Books/Rao_Mira/Deux.epub",
        );
        fs::write(library.join("Books/Rao_Mira/Deux.epub"), b"someone else").unwrap();
        let intent = Intent {
            key: pending_key(&mut brain),
            before: None,
            after: "unused".into(),
            links: Vec::new(),
            moves: vec![first, second],
        };
        write_intent(&root, &intent).unwrap();
        brain.reconcile_epub(&root, &intent).unwrap();
        assert!(library.join("Books/Rao_Mira/One.epub").exists());
        assert!(!library.join("Books/Rao_Mira/Uno.epub").exists());
        assert_eq!(
            fs::read(library.join("Books/Rao_Mira/Deux.epub")).unwrap(),
            b"someone else"
        );
        assert!(!library.join(INTENT).exists());

        // A symlink also counts as an unrelated occupant, even if it points
        // to the EPUB still at its original name.
        move_file(&root, &intent.moves[0], true).unwrap();
        fs::write(library.join(&intent.moves[0].before), b"outside").unwrap();
        let occupied = library.join(&intent.moves[1].after);
        fs::remove_file(&occupied).unwrap();
        std::os::unix::fs::symlink("Two.epub", &occupied).unwrap();
        write_intent(&root, &intent).unwrap();
        brain.reconcile_epub(&root, &intent).unwrap();
        assert!(library.join(&intent.moves[0].before).is_file());
        assert!(!library.join(&intent.moves[0].after).exists());
        assert_eq!(fs::read_link(occupied).unwrap(), Path::new("Two.epub"));
        assert_eq!(
            fs::read(library.join(DAMAGED).join("One.epub.0")).unwrap(),
            b"outside"
        );
        move_file(&root, &intent.moves[0], true).unwrap();
        std::os::unix::fs::symlink("missing", library.join(&intent.moves[0].before)).unwrap();
        move_file(&root, &intent.moves[0], false).unwrap();
        let step = &intent.moves[0];
        require_inode(&root, &step.before, &step.media, &step.inode).unwrap();
        assert!(!library.join(&step.after).try_exists().unwrap());
        assert_eq!(
            fs::read_link(library.join(DAMAGED).join("One.epub.1")).unwrap(),
            Path::new("missing")
        );
        assert!(!library.join(INTENT).exists());
    }

    #[test]
    fn rollback_retries_sync_for_already_restored_and_removed_names() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let staged = stage(&library, &fixture(temp.path()));
        let root = Directory::open(&library).unwrap();
        let before = "Books/Old/Tide.epub";
        let after = "Books/New/Tide.epub";
        let backup = backup_path(&staged.media.sha256);
        for path in [before, after, &backup] {
            parent(&root, path, true).unwrap().unwrap();
        }
        let (folder, name) = parent(&root, before, false).unwrap().unwrap();
        folder.link(&staged.file, name).unwrap();
        let intent = Intent {
            key: pending_key(&mut brain),
            before: None,
            after: "unused".into(),
            links: vec![Link {
                media: staged.media.clone(),
                path: backup,
                inode: Inode::of(&staged.file).unwrap(),
            }],
            moves: vec![Move {
                media: staged.media.clone(),
                before: before.into(),
                after: after.into(),
                inode: Inode::of(&staged.file).unwrap(),
            }],
        };
        write_intent(&root, &intent).unwrap();
        // Simulate a retry after rename/unlink reached the directory entries
        // and their sync failed. Fail each required directory sync in turn.
        for path in ["Books/Old", "Books/New", "Books", "files", "."] {
            let inode = fs::metadata(library.join(path)).unwrap().ino();
            let result = brain.reconcile_epub_with_sync(&root, &intent, |directory| {
                if directory.metadata()?.ino() == inode {
                    return Err(io::Error::other("injected directory sync failure"));
                }
                directory.sync_all()
            });
            assert!(result.is_err(), "{path}");
            assert!(library.join(INTENT).is_file(), "{path}");
        }
        brain.reconcile_epub(&root, &intent).unwrap();
        assert!(library.join(before).is_file());
        assert!(!library.join(after).exists());
        assert!(!library.join(INTENT).exists());
    }

    #[test]
    fn rollback_keeps_an_outside_link_to_a_preexisting_backup() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let mut brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let (key, media) = imported(&mut brain, &library, &fixture(temp.path()));
        let backup = library.join(backup_path(&media.sha256));
        let planned = "Books/Rao_Mira/Restored.epub";
        let root = Directory::open(&library).unwrap();
        let file = File::open(&backup).unwrap();
        let intent = Intent {
            key,
            before: Some(fingerprint(&brain.edition(key).unwrap().unwrap()).unwrap()),
            after: "not committed".into(),
            links: vec![Link {
                media,
                path: planned.into(),
                inode: Inode::of(&file).unwrap(),
            }],
            moves: Vec::new(),
        };
        write_intent(&root, &intent).unwrap();
        fs::hard_link(&backup, library.join(planned)).unwrap();
        let (folder, name) = parent(&root, planned, false).unwrap().unwrap();
        assert_eq!(
            folder.link(&file, name).unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
        brain.reconcile_epub(&root, &intent).unwrap();
        assert_eq!(
            fs::metadata(library.join(planned)).unwrap().ino(),
            file.metadata().unwrap().ino()
        );
        assert!(!library.join(INTENT).exists());
    }

    #[test]
    fn rollback_of_an_import_removes_its_links_even_when_another_file_took_a_name() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let staged = stage(&library, &fixture(temp.path()));
        let root = Directory::open(&library).unwrap();
        let backup = backup_path(&staged.media().sha256);
        let (folder, name) = parent(&root, &backup, true).unwrap().unwrap();
        folder.link(&staged.file, name).unwrap();
        // Keep a link outside the library so the same inode can be published
        // again for the interrupted rollback below.
        fs::hard_link(library.join(&backup), temp.path().join("source.epub")).unwrap();
        fs::create_dir_all(library.join("Books/Rao_Mira")).unwrap();
        fs::write(library.join("Books/Rao_Mira/Tide.epub"), b"someone else").unwrap();
        let links = [backup.as_str(), "Books/Rao_Mira/Tide.epub"]
            .into_iter()
            .map(|path| Link {
                media: staged.media().clone(),
                path: path.into(),
                inode: Inode::of(&staged.file).unwrap(),
            })
            .collect();
        let intent = Intent {
            key: pending_key(&mut brain),
            before: None,
            after: "unused".into(),
            links,
            moves: Vec::new(),
        };
        write_intent(&root, &intent).unwrap();
        brain.reconcile_epub(&root, &intent).unwrap();
        assert!(!library.join(&backup).exists());
        folder.link(&staged.file, name).unwrap();
        let private = folder
            .fd_path()
            .join(detach_name(name, &intent.links[0].inode));
        fs::rename(library.join(&backup), &private).unwrap();
        write_intent(&root, &intent).unwrap();
        brain.reconcile_epub(&root, &intent).unwrap();
        assert!(!private.exists());
        assert_eq!(
            fs::read(library.join("Books/Rao_Mira/Tide.epub")).unwrap(),
            b"someone else"
        );
        assert!(!library.join(INTENT).exists());
    }

    #[test]
    fn cr262_4968535242_backup_is_compared_with_the_readable_file_it_was_rebuilt_from() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let edition = brain.edition(key).unwrap().unwrap();
        let readable = library.join(filing(&edition, &media.sha256).unwrap());
        let backup = library.join(backup_path(&media.sha256));
        fs::remove_file(&backup).unwrap();

        // While the import waits for the publication lock, the readable EPUB
        // is replaced with a byte-identical copy (a new inode).
        let (swap_path, swap_source) = (readable.clone(), source.clone());
        BEFORE_BACKUP_RELINK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::remove_file(&swap_path).unwrap();
                fs::copy(&swap_source, &swap_path).unwrap();
            }));
        });
        let outcome = brain.import_epub(
            EpubDestination::Existing(key),
            &stage(&library, &source),
            false,
        );
        assert!(
            outcome.is_ok(),
            "the rebuilt backup links the readable file it was checked against: {:?}",
            outcome.err()
        );
        assert_eq!(
            fs::metadata(&backup).unwrap().ino(),
            fs::metadata(&readable).unwrap().ino()
        );
    }

    #[test]
    fn cr262_4968535217_opening_a_legacy_epub_leaves_it_unfiled() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let file = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let legacy = import_media(&library, &file).unwrap();
        let key = brain
            .create_work(Place::default(), edition("Legacy", "Rao"))
            .unwrap();
        brain.record_media(key, legacy.clone()).unwrap();
        let before = brain.edition(key).unwrap().unwrap();
        let pending = library.join(".wros-media-publication-v1");
        fs::write(&pending, b"unresolved").unwrap();
        assert!(brain.open_epub(key, &legacy.sha256).is_ok());
        assert_eq!(fs::read(&pending).unwrap(), b"unresolved");
        fs::remove_file(&pending).unwrap();
        assert!(!brain.epub_was_filed(&legacy.sha256).unwrap());
        let stamp = brain.epub_history.as_ref().unwrap().0.clone();
        brain
            .create_work(Place::default(), edition("Another", "Rao"))
            .unwrap();
        assert!(!brain.epub_was_filed(&legacy.sha256).unwrap());
        assert_ne!(stamp, brain.epub_history.as_ref().unwrap().0);
        assert_eq!(
            brain.epub_attachments(key).unwrap()[0].filed_path,
            None,
            "opening a legacy EPUB must not file it under Books/"
        );
        assert!(
            !library.join("Books").exists()
                || fs::read_dir(library.join("Books"))
                    .unwrap()
                    .next()
                    .is_none()
        );
        assert_eq!(brain.edition(key).unwrap().unwrap(), before);
        assert_eq!(
            fs::metadata(library.join(backup_path(&legacy.sha256)))
                .unwrap()
                .nlink(),
            1
        );
    }

    #[test]
    fn refuses_symlinks_outside_paths_and_cancelled_copies_and_keeps_legacy_files() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let file = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let link = temp.path().join("link.epub");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(stage_local(&library, temp.path(), &link, &cancel, |_, _| {}).is_err());
        assert!(stage_local(&library, &library, &file, &cancel, |_, _| {}).is_err());
        assert!(
            stage_local(&library, temp.path(), &file, &cancel, |_, _| {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            })
            .is_err()
        );
        assert!(!fs::read_dir(&library).unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".wros-epub-staged")
        }));
        let legacy = import_media(&library, &file).unwrap();
        let key = brain
            .create_work(Place::default(), edition("Legacy", "Rao"))
            .unwrap();
        brain.record_media(key, legacy.clone()).unwrap();
        assert!(brain.open_epub(key, &legacy.sha256).is_ok());
        assert!(!brain.epub_was_filed(&legacy.sha256).unwrap());
        saved(
            brain
                .import_epub(
                    EpubDestination::Existing(key),
                    &stage(&library, &file),
                    false,
                )
                .unwrap(),
        );
        assert!(brain.epub_was_filed(&legacy.sha256).unwrap());
        assert!(brain.epub_attachments(key).unwrap()[0].filed_path.is_some());
    }

    fn readable_epubs(library: &Path) -> Vec<PathBuf> {
        let books = library.join("Books");
        if !books.exists() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for author in fs::read_dir(&books).unwrap() {
            let author = author.unwrap();
            if !author.file_type().unwrap().is_dir() {
                continue;
            }
            for entry in fs::read_dir(author.path()).unwrap() {
                let entry = entry.unwrap();
                if entry.path().extension() == Some(OsStr::new("epub")) {
                    out.push(entry.path());
                }
            }
        }
        out.sort();
        out
    }

    fn sha256_hex(path: &Path) -> String {
        format!("{:x}", Sha256::digest(fs::read(path).unwrap()))
    }

    fn has_staged_entry(library: &Path) -> bool {
        fs::read_dir(library).unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".wros-epub-staged")
        })
    }

    #[test]
    fn failed_epub_publication_does_not_undo_an_outside_hard_link() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let mut brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let (key, _) = imported(&mut brain, &library, &fixture(temp.path()));
        let mut changed = brain.edition(key).unwrap().unwrap();
        changed.bibliography.insert("title".into(), json!("After"));
        let preview = brain.preview_epub_edition(key, &changed).unwrap();
        let before = library.join(&preview.moves[0].before);
        let after = library.join(&preview.moves[0].after);
        let original = brain.edition(key).unwrap().unwrap();
        let pending = Intent {
            key,
            before: Some(fingerprint(&original).unwrap()),
            after: fingerprint(&changed).unwrap(),
            links: Vec::new(),
            moves: preview.moves.clone(),
        };
        let (from, to) = (before.clone(), after.clone());
        BEFORE_MOVE_LINK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || fs::hard_link(from, to).unwrap()));
        });
        assert!(brain.confirm_epub_edition(key, changed, preview).is_err());
        assert_eq!(
            fs::metadata(&before).unwrap().ino(),
            fs::metadata(&after).unwrap().ino()
        );
        assert!(!library.join(INTENT).exists());
        // Recreate a crash before the collision handler could run.
        write_intent(&Directory::open(&library).unwrap(), &pending).unwrap();
        drop(brain);
        let mut reopened = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        assert_eq!(reopened.edition(key).unwrap().unwrap(), original);
        assert_eq!(
            fs::metadata(&before).unwrap().ino(),
            fs::metadata(&after).unwrap().ino()
        );
        assert!(!library.join(INTENT).exists());
    }

    #[test]
    fn correction_noop_and_case_only_rename() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Along the Estuary", "Rao")),
                    &stage(&library, &source),
                    false,
                )
                .unwrap(),
        );
        let original_path = library.join("Books/Rao_Mira/Along_the_Estuary.epub");
        let backed = library.join(backup_path(&media.sha256));
        let orig_ino = fs::metadata(&original_path).unwrap().ino();
        assert_eq!(orig_ino, fs::metadata(&backed).unwrap().ino());

        // 1a. Exact no-op correction: empty preview, no move, same inode & hash.
        let current = brain.edition(key).unwrap().unwrap();
        let noop_preview = brain.preview_epub_edition(key, &current).unwrap();
        assert_eq!(noop_preview.proposed().count(), 0);
        brain
            .confirm_epub_edition(key, current.clone(), noop_preview)
            .unwrap();
        assert_eq!(fs::metadata(&original_path).unwrap().ino(), orig_ino);
        assert!(!library.join(INTENT).exists());

        // 1b. Change that cleans to the exact same path: empty preview, metadata saved without moving.
        let mut same_clean = current.clone();
        same_clean
            .bibliography
            .insert("title".into(), json!("Along  the  Estuary!"));
        let clean_preview = brain.preview_epub_edition(key, &same_clean).unwrap();
        assert_eq!(clean_preview.proposed().count(), 0);
        brain
            .confirm_epub_edition(key, same_clean, clean_preview)
            .unwrap();
        assert_eq!(
            brain.edition(key).unwrap().unwrap().title(),
            "Along  the  Estuary!"
        );
        assert_eq!(fs::metadata(&original_path).unwrap().ino(), orig_ino);
        assert_eq!(readable_epubs(&library), vec![original_path.clone()]);

        // 1c. Title case-only change: proposes and performs case-only rename on case-sensitive FS.
        let mut upper_title = brain.edition(key).unwrap().unwrap();
        upper_title
            .bibliography
            .insert("title".into(), json!("Along The Estuary"));
        let case_preview = brain.preview_epub_edition(key, &upper_title).unwrap();
        assert_eq!(
            case_preview.proposed().collect::<Vec<_>>(),
            ["Books/Rao_Mira/Along_The_Estuary.epub"]
        );
        brain
            .confirm_epub_edition(key, upper_title, case_preview)
            .unwrap();
        let renamed_path = library.join("Books/Rao_Mira/Along_The_Estuary.epub");
        assert!(!original_path.exists());
        assert!(renamed_path.is_file());
        assert_eq!(fs::metadata(&renamed_path).unwrap().ino(), orig_ino);
        assert_eq!(fs::metadata(&backed).unwrap().ino(), orig_ino);
        assert_eq!(sha256_hex(&renamed_path), media.sha256);
        assert_eq!(readable_epubs(&library), vec![renamed_path.clone()]);
        assert!(brain.open_epub(key, &media.sha256).is_ok());

        // 1d. Author case-only change reuses the equivalent existing author folder (no move).
        let mut upper_author = brain.edition(key).unwrap().unwrap();
        upper_author
            .bibliography
            .insert("author".into(), json!([{"family": "RAO", "given": "Mira"}]));
        let author_case_preview = brain.preview_epub_edition(key, &upper_author).unwrap();
        assert_eq!(author_case_preview.proposed().count(), 0);
        brain
            .confirm_epub_edition(key, upper_author, author_case_preview)
            .unwrap();
        assert_eq!(fs::metadata(&renamed_path).unwrap().ino(), orig_ino);
        assert_eq!(readable_epubs(&library), vec![renamed_path]);
    }

    #[test]
    fn correction_moves_across_author_folders_and_preserves_siblings() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let first_src = fixture(temp.path());
        let second_src = second_fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let (key1, media1) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("First Tide", "Rao")),
                    &stage(&library, &first_src),
                    false,
                )
                .unwrap(),
        );
        let (key2, media2) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Second Surf", "Rao")),
                    &stage(&library, &second_src),
                    false,
                )
                .unwrap(),
        );
        let first_old = library.join("Books/Rao_Mira/First_Tide.epub");
        let second_path = library.join("Books/Rao_Mira/Second_Surf.epub");
        let ino1 = fs::metadata(&first_old).unwrap().ino();
        let ino2 = fs::metadata(&second_path).unwrap().ino();

        let mut moved = brain.edition(key1).unwrap().unwrap();
        moved
            .bibliography
            .insert("author".into(), json!([{"family": "Lee", "given": "Mira"}]));
        let preview = brain.preview_epub_edition(key1, &moved).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            ["Books/Lee_Mira/First_Tide.epub"]
        );
        brain.confirm_epub_edition(key1, moved, preview).unwrap();

        let first_new = library.join("Books/Lee_Mira/First_Tide.epub");
        assert!(!first_old.exists());
        assert!(first_new.is_file());
        assert_eq!(fs::metadata(&first_new).unwrap().ino(), ino1);
        assert_eq!(
            fs::metadata(library.join(backup_path(&media1.sha256)))
                .unwrap()
                .ino(),
            ino1
        );
        assert!(brain.open_epub(key1, &media1.sha256).is_ok());

        // Old author folder and sibling book remain intact.
        assert!(library.join("Books/Rao_Mira").is_dir());
        assert!(second_path.is_file());
        assert_eq!(fs::metadata(&second_path).unwrap().ino(), ino2);
        assert!(brain.open_epub(key2, &media2.sha256).is_ok());
    }

    #[test]
    fn shared_file_correction_follows_first_filing_edition_only() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let staged = stage(&library, &source);
        let (first_key, media) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("First Filing", "Rao")),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let second_key = brain
            .create_work(Place::default(), edition("Second Edition", "Ng"))
            .unwrap();
        saved(
            brain
                .import_epub(EpubDestination::Existing(second_key), &staged, true)
                .unwrap(),
        );

        let initial = library.join("Books/Rao_Mira/First_Filing.epub");
        let orig_ino = fs::metadata(&initial).unwrap().ino();

        // Correcting the non-filing edition changes only its own credits, never the shared path.
        let mut second_edit = brain.edition(second_key).unwrap().unwrap();
        second_edit
            .bibliography
            .insert("title".into(), json!("Second Revised"));
        second_edit.bibliography.insert(
            "author".into(),
            json!([{"family": "Patel", "given": "Mira"}]),
        );
        let second_preview = brain
            .preview_epub_edition(second_key, &second_edit)
            .unwrap();
        assert_eq!(second_preview.proposed().count(), 0);
        brain
            .confirm_epub_edition(second_key, second_edit, second_preview)
            .unwrap();
        assert_eq!(
            brain.edition(second_key).unwrap().unwrap().title(),
            "Second Revised"
        );
        assert_eq!(
            brain.edition(first_key).unwrap().unwrap().title(),
            "First Filing"
        );
        assert!(initial.is_file());
        assert!(!library.join("Books/Patel_Mira").exists());
        assert_eq!(
            brain.epub_attachments(second_key).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Rao_Mira/First_Filing.epub")
        );

        // Correcting the first filing edition moves the shared file for both editions.
        let mut first_edit = brain.edition(first_key).unwrap().unwrap();
        first_edit
            .bibliography
            .insert("title".into(), json!("First Renamed"));
        first_edit
            .bibliography
            .insert("author".into(), json!([{"family": "Lee", "given": "Mira"}]));
        let first_preview = brain.preview_epub_edition(first_key, &first_edit).unwrap();
        assert_eq!(
            first_preview.proposed().collect::<Vec<_>>(),
            ["Books/Lee_Mira/First_Renamed.epub"]
        );
        brain
            .confirm_epub_edition(first_key, first_edit, first_preview)
            .unwrap();
        let moved = library.join("Books/Lee_Mira/First_Renamed.epub");
        assert!(!initial.exists());
        assert_eq!(fs::metadata(&moved).unwrap().ino(), orig_ino);
        assert_eq!(
            brain.epub_attachments(first_key).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Lee_Mira/First_Renamed.epub")
        );
        assert_eq!(
            brain.epub_attachments(second_key).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Lee_Mira/First_Renamed.epub")
        );
        assert_eq!(
            brain.edition(second_key).unwrap().unwrap().title(),
            "Second Revised"
        );
        assert!(brain.open_epub(first_key, &media.sha256).is_ok());
        assert!(brain.open_epub(second_key, &media.sha256).is_ok());
    }

    #[test]
    fn correction_respects_occupied_targets_without_touching_occupants() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let first_src = fixture(temp.path());
        let second_src = second_fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let (key1, media1) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("Alpha", "Rao")),
                    &stage(&library, &first_src),
                    false,
                )
                .unwrap(),
        );
        let (key2, media2) = saved(
            brain
                .import_epub(
                    EpubDestination::New(edition("BookTarget", "Rao")),
                    &stage(&library, &second_src),
                    false,
                )
                .unwrap(),
        );
        let rao = library.join("Books/Rao_Mira");
        let book2_path = rao.join("BookTarget.epub");
        let book2_ino = fs::metadata(&book2_path).unwrap().ino();

        // (a) Occupied by another filed book -> collision-safe name; occupant untouched.
        let mut to_book = brain.edition(key1).unwrap().unwrap();
        to_book
            .bibliography
            .insert("title".into(), json!("BookTarget"));
        let preview = brain.preview_epub_edition(key1, &to_book).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            ["Books/Rao_Mira/BookTarget_2019.epub"]
        );
        brain.confirm_epub_edition(key1, to_book, preview).unwrap();
        assert_eq!(fs::metadata(&book2_path).unwrap().ino(), book2_ino);
        assert!(brain.open_epub(key2, &media2.sha256).is_ok());

        // (b) Occupied by an unrelated regular file -> collision-safe name; occupant untouched.
        let unrelated = rao.join("Unrelated.epub");
        fs::write(&unrelated, b"keep unrelated bytes").unwrap();
        let mut to_unrelated = brain.edition(key1).unwrap().unwrap();
        to_unrelated
            .bibliography
            .insert("title".into(), json!("Unrelated"));
        let preview = brain.preview_epub_edition(key1, &to_unrelated).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            ["Books/Rao_Mira/Unrelated_2019.epub"]
        );
        brain
            .confirm_epub_edition(key1, to_unrelated, preview)
            .unwrap();
        assert_eq!(fs::read(&unrelated).unwrap(), b"keep unrelated bytes");

        // (c) Occupied by a symlink (file and author folder) -> collision-safe name; symlinks untouched.
        let outside = temp.path().join("outside.epub");
        fs::write(&outside, b"outside target").unwrap();
        let symlink_file = rao.join("Linked.epub");
        std::os::unix::fs::symlink(&outside, &symlink_file).unwrap();
        let mut to_link = brain.edition(key1).unwrap().unwrap();
        to_link.bibliography.insert("title".into(), json!("Linked"));
        let preview = brain.preview_epub_edition(key1, &to_link).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            ["Books/Rao_Mira/Linked_2019.epub"]
        );
        brain.confirm_epub_edition(key1, to_link, preview).unwrap();
        assert!(fs::symlink_metadata(&symlink_file).unwrap().is_symlink());
        assert_eq!(fs::read_link(&symlink_file).unwrap(), outside);

        let outside_dir = temp.path().join("outside_dir");
        fs::create_dir_all(&outside_dir).unwrap();
        let symlink_author = library.join("Books/Symlink_Mira");
        std::os::unix::fs::symlink(&outside_dir, &symlink_author).unwrap();
        let mut to_sym_author = brain.edition(key1).unwrap().unwrap();
        to_sym_author.bibliography.insert(
            "author".into(),
            json!([{"family": "Symlink", "given": "Mira"}]),
        );
        let preview = brain.preview_epub_edition(key1, &to_sym_author).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            ["Books/Symlink_Mira_2/Linked.epub"]
        );
        brain
            .confirm_epub_edition(key1, to_sym_author, preview)
            .unwrap();
        assert!(fs::symlink_metadata(&symlink_author).unwrap().is_symlink());
        assert_eq!(fs::read_link(&symlink_author).unwrap(), outside_dir);

        // (d) Occupied by a case-folded twin -> collision-safe name; twin untouched.
        let twin = rao.join("TWIN.EPUB");
        fs::write(&twin, b"caseless twin bytes").unwrap();
        let mut to_twin = brain.edition(key1).unwrap().unwrap();
        to_twin
            .bibliography
            .insert("author".into(), json!([{"family": "Rao", "given": "Mira"}]));
        to_twin.bibliography.insert("title".into(), json!("Twin"));
        let preview = brain.preview_epub_edition(key1, &to_twin).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            ["Books/Rao_Mira/Twin_2019.epub"]
        );
        brain.confirm_epub_edition(key1, to_twin, preview).unwrap();
        assert_eq!(fs::read(&twin).unwrap(), b"caseless twin bytes");

        // (e) Occupant appears after preview and before confirm -> refused; occupant untouched.
        let mut to_race = brain.edition(key1).unwrap().unwrap();
        to_race.bibliography.insert("title".into(), json!("Race"));
        let stale_preview = brain.preview_epub_edition(key1, &to_race).unwrap();
        assert_eq!(
            stale_preview.proposed().collect::<Vec<_>>(),
            ["Books/Rao_Mira/Race.epub"]
        );
        let raced = rao.join("Race.epub");
        fs::write(&raced, b"appeared mid-edit").unwrap();
        assert!(
            brain
                .confirm_epub_edition(key1, to_race, stale_preview)
                .is_err()
        );
        assert_eq!(fs::read(&raced).unwrap(), b"appeared mid-edit");
        assert!(brain.open_epub(key1, &media1.sha256).is_ok());
    }

    #[test]
    fn rename_durable_intent_recovers_from_failure_at_each_step() {
        let temp = tempfile::tempdir().unwrap();
        let source = fixture(temp.path());

        // Phases:
        // 0: crash after intent write (before rename, before commit) -> rolls back to Before
        // 1: crash after rename (before commit) -> rolls back to Before
        // 2: crash after commit (rename not yet run) -> finishes forward to After
        // 3: crash after rename and commit (before clear_intent) -> finishes cleanly at After
        for phase in 0..=3 {
            let library = temp.path().join(format!("rename-phase-{phase}"));
            let cache = temp.path().join(format!("rename-cache-{phase}"));
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let (key, media) = saved(
                brain
                    .import_epub(
                        EpubDestination::New(edition("Before", "Rao")),
                        &stage(&library, &source),
                        false,
                    )
                    .unwrap(),
            );
            let backed = library.join(backup_path(&media.sha256));
            let orig_ino = fs::metadata(&backed).unwrap().ino();
            let current = brain.edition(key).unwrap().unwrap();
            let mut corrected = current.clone();
            corrected
                .bibliography
                .insert("title".into(), json!("After"));
            corrected
                .bibliography
                .insert("author".into(), json!([{"family": "Lee", "given": "Mira"}]));
            let EpubPaths { moves, .. } = brain.preview_epub_edition(key, &corrected).unwrap();
            let old = moves[0].before.clone();
            let new = moves[0].after.clone();
            set_filing(&mut corrected, &media.sha256, &new);
            let intent = Intent {
                key,
                before: Some(fingerprint(&current).unwrap()),
                after: fingerprint(&corrected).unwrap(),
                links: Vec::new(),
                moves,
            };

            let root = Directory::open(&library).unwrap();
            let guard = brain.journal.lock_library_publication().unwrap();
            write_intent(&root, &intent).unwrap();
            if phase == 1 || phase == 3 {
                move_file(&root, &intent.moves[0], true).unwrap();
            }
            let committed = phase >= 2;
            if committed {
                let edit = brain
                    .local_edit(Change::PutEdition {
                        key,
                        edition: corrected.clone(),
                    })
                    .unwrap();
                brain.journal.append_with_publication(edit, &guard).unwrap();
            }
            drop(guard);
            drop(brain);

            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let expected_rel = if committed { &new } else { &old };
            let absent_rel = if committed { &old } else { &new };
            let expected_path = library.join(expected_rel);
            assert!(expected_path.is_file(), "phase {phase}");
            assert!(!library.join(absent_rel).exists(), "phase {phase}");
            assert!(!library.join(INTENT).exists(), "phase {phase}");
            assert_eq!(
                readable_epubs(&library),
                vec![expected_path.clone()],
                "phase {phase}"
            );
            assert_eq!(
                fs::metadata(&expected_path).unwrap().ino(),
                orig_ino,
                "phase {phase}"
            );
            assert_eq!(
                fs::metadata(&backed).unwrap().ino(),
                orig_ino,
                "phase {phase}"
            );
            assert_eq!(sha256_hex(&expected_path), media.sha256, "phase {phase}");
            assert_eq!(
                brain.edition(key).unwrap(),
                Some(if committed { corrected } else { current }),
                "phase {phase}"
            );
            assert!(brain.open_epub(key, &media.sha256).is_ok(), "phase {phase}");
        }
    }

    #[test]
    fn failed_import_leaves_no_staged_file_intent_or_catalogue_change() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let valid_src = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        // (a) Invalid EPUB bytes fail during staging.
        let bad_src = temp.path().join("not-an-epub.epub");
        fs::write(&bad_src, b"not a zip archive").unwrap();
        assert!(
            stage_local(
                &library,
                temp.path(),
                &bad_src,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
        assert!(!has_staged_entry(&library));
        assert!(!library.join(INTENT).exists());
        assert!(readable_epubs(&library).is_empty());

        // (b) Invalid edition fails before publishing.
        let staged = stage(&library, &valid_src);
        let invalid_edition = Edition::new(serde_json::Map::new(), 0);
        assert!(
            brain
                .import_epub(EpubDestination::New(invalid_edition), &staged, false)
                .is_err()
        );
        // (c) Missing destination edition fails before publishing.
        let missing = pending_key(&mut brain);
        assert!(
            brain
                .import_epub(EpubDestination::Existing(missing), &staged, false)
                .is_err()
        );
        let media = staged.media().clone();
        drop(staged);
        assert!(!has_staged_entry(&library));
        assert!(!library.join(INTENT).exists());
        assert!(!library.join(backup_path(&media.sha256)).exists());
        assert!(readable_epubs(&library).is_empty());
        assert_eq!(brain.edition_with_epub(&media.sha256).unwrap(), None);

        // (d) Failure mid-publish (target name occupied) rolls back backup link, intent & catalogue.
        let staged = stage(&library, &valid_src);
        let root = Directory::open(&library).unwrap();
        fs::create_dir_all(library.join("Books/Rao_Mira")).unwrap();
        let occupant = library.join("Books/Rao_Mira/Tide.epub");
        fs::write(&occupant, b"occupant").unwrap();
        let saved_backup = backup_path(&media.sha256);
        let filed = "Books/Rao_Mira/Tide.epub";
        let mut ed = edition("Tide", "Rao");
        set_filing(&mut ed, &media.sha256, filed);
        ed.files.push(media.clone());
        let after = fingerprint(&ed).unwrap();
        brain.refresh_view().unwrap();
        let edit = brain
            .local_edit(Change::CreateWork {
                place: Place::default(),
                edition: ed,
            })
            .unwrap();
        let key = EditionKey {
            work: NodeId::Note(edit.id),
            edition: edit.id,
        };
        let links = [saved_backup.as_str(), filed]
            .into_iter()
            .map(|p| Link {
                media: media.clone(),
                path: p.into(),
                inode: Inode::of(&staged.file).unwrap(),
            })
            .collect();
        let intent = Intent {
            key,
            before: None,
            after,
            links,
            moves: Vec::new(),
        };
        assert!(
            brain
                .publish_epub(&root, intent, edit, Some(&staged.file))
                .is_err()
        );
        assert!(!has_staged_entry(&library));
        assert!(!library.join(INTENT).exists());
        assert!(!library.join(&saved_backup).exists());
        assert_eq!(fs::read(&occupant).unwrap(), b"occupant");
        assert_eq!(brain.edition(key).unwrap(), None);
        assert_eq!(brain.edition_with_epub(&media.sha256).unwrap(), None);

        fs::remove_file(&occupant).unwrap();
        let (key, _) = saved(
            brain
                .import_epub(EpubDestination::New(edition("Tide", "Rao")), &staged, false)
                .unwrap(),
        );
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        assert_eq!(
            fs::metadata(&occupant).unwrap().ino(),
            fs::metadata(library.join(saved_backup)).unwrap().ino()
        );
    }

    #[test]
    fn empty_epub_preview_rejects_intervening_attachment() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let file = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let key = brain
            .create_work(Place::default(), edition("Along the Estuary", "Rao"))
            .unwrap();

        // Preview a metadata-only publisher edit while the edition has no EPUB yet.
        let mut stale_edit = brain.edition(key).unwrap().unwrap();
        stale_edit
            .bibliography
            .insert("publisher".into(), json!("North Press"));
        let stale_preview = brain.preview_epub_edition(key, &stale_edit).unwrap();
        assert_eq!(stale_preview.proposed().count(), 0);

        // Intervening import attaches a filed EPUB to the same edition.
        let staged = stage(&library, &file);
        let (_, media) = saved(
            brain
                .import_epub(EpubDestination::Existing(key), &staged, false)
                .unwrap(),
        );
        drop(staged);

        // Confirming the stale empty preview must fail without dropping the new attachment.
        assert!(
            brain
                .confirm_epub_edition(key, stale_edit, stale_preview)
                .is_err(),
            "stale empty preview must be rejected after an intervening EPUB attachment"
        );

        // Reopen the store and verify the attachment is still intact and readable.
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let attachments = brain.epub_attachments(key).unwrap();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].media.sha256, media.sha256);
        assert!(attachments[0].filed_path.is_some());
        assert!(brain.open_epub(key, &media.sha256).is_ok());

        // A fresh preview on the current edition succeeds and keeps the attachment.
        let mut fresh_edit = brain.edition(key).unwrap().unwrap();
        fresh_edit
            .bibliography
            .insert("publisher".into(), json!("North Press"));
        let fresh_preview = brain.preview_epub_edition(key, &fresh_edit).unwrap();
        assert_eq!(fresh_preview.proposed().count(), 0);
        brain
            .confirm_epub_edition(key, fresh_edit, fresh_preview)
            .unwrap();
        assert_eq!(
            brain
                .edition(key)
                .unwrap()
                .unwrap()
                .bibliography
                .get("publisher"),
            Some(&json!("North Press"))
        );
        assert_eq!(brain.epub_attachments(key).unwrap().len(), 1);

        // Repeat for a metadata-only intervening change on the filed edition.
        let mut stale_meta = brain.edition(key).unwrap().unwrap();
        stale_meta
            .bibliography
            .insert("publisher".into(), json!("West Press"));
        let stale_meta_preview = brain.preview_epub_edition(key, &stale_meta).unwrap();
        assert_eq!(stale_meta_preview.proposed().count(), 0);

        let mut intervening = brain.edition(key).unwrap().unwrap();
        intervening
            .bibliography
            .insert("publisher".into(), json!("South Press"));
        let intervening_preview = brain.preview_epub_edition(key, &intervening).unwrap();
        brain
            .confirm_epub_edition(key, intervening, intervening_preview)
            .unwrap();

        assert!(
            brain
                .confirm_epub_edition(key, stale_meta, stale_meta_preview)
                .is_err(),
            "stale empty preview must be rejected after an intervening metadata edit"
        );
        assert_eq!(
            brain
                .edition(key)
                .unwrap()
                .unwrap()
                .bibliography
                .get("publisher"),
            Some(&json!("South Press"))
        );

        let mut final_edit = brain.edition(key).unwrap().unwrap();
        final_edit
            .bibliography
            .insert("publisher".into(), json!("East Press"));
        let final_preview = brain.preview_epub_edition(key, &final_edit).unwrap();
        brain
            .confirm_epub_edition(key, final_edit, final_preview)
            .unwrap();
        assert_eq!(
            brain
                .edition(key)
                .unwrap()
                .unwrap()
                .bibliography
                .get("publisher"),
            Some(&json!("East Press"))
        );
        assert!(brain.open_epub(key, &media.sha256).is_ok());
    }

    #[test]
    fn rc36_cr214_014() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let readable = library.join("Books/Rao_Mira/Tide.epub");
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(&readable).unwrap();
        fs::remove_file(&backed).unwrap();
        fs::write(&backed, b"damaged bytes").unwrap();

        let staged = stage(&library, &source);
        let publish_lock = File::open(library.join("store/publish.lock")).unwrap();
        publish_lock.lock_shared().unwrap();

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let hash = media.sha256.clone();
        let handle = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let result = brain.restore_epub(key, &hash, Some(&staged));
            (brain, result)
        });
        started_rx.recv().unwrap();

        // While a backup holds the shared publication lock, repair must not
        // quarantine or remove files/<sha256> out from under it.
        let mut saw_missing = false;
        let mut saw_quarantined = false;
        let damaged = library.join(format!("{DAMAGED}/{}.0", media.sha256));
        for _ in 0..30 {
            if !backed.exists() {
                saw_missing = true;
            }
            if damaged.exists() {
                saw_quarantined = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(publish_lock);

        let (mut brain, result) = handle.join().unwrap();
        result.unwrap();

        assert!(
            !saw_missing,
            "files/<sha256> vanished while backup held the shared publication lock"
        );
        assert!(
            !saw_quarantined,
            "damaged backup was quarantined before acquiring the publication lock"
        );
        assert_eq!(fs::read(&damaged).unwrap(), b"damaged bytes");
        assert_eq!(sha256_hex(&backed), media.sha256);
        assert_eq!(
            fs::metadata(&backed).unwrap().ino(),
            fs::metadata(&readable).unwrap().ino()
        );
        assert!(brain.open_epub(key, &media.sha256).is_ok());
    }

    #[test]
    fn rc36_cr214_006() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let before = "Books/Rao_Mira/Tide.epub";
        let after = "Books/Lee_Mira/After.epub";
        let before_path = library.join(before);
        let after_path = library.join(after);
        let orig_inode = Inode::of(&File::open(&before_path).unwrap()).unwrap();
        let step = Move {
            media: media.clone(),
            before: before.into(),
            after: after.into(),
            inode: orig_inode.clone(),
        };

        let root = Directory::open(&library).unwrap();
        let swapped = library.join("Books/Rao_Mira/.swap-tmp");
        move_file_with_hook(&root, &step, true, true, || {
            // Simulate another local operation replacing the source entry after
            // the inode check and before publication.
            fs::write(&swapped, b"outside replacement bytes").unwrap();
            fs::rename(&swapped, &before_path).unwrap();
        })
        .unwrap();

        // The destination must hold the verified EPUB inode, never the replacement.
        assert_eq!(sha256_hex(&after_path), media.sha256);
        assert!(Inode::of(&File::open(&after_path).unwrap()).unwrap() == orig_inode);
        // The replacement that took the old name must not be moved or deleted.
        assert_eq!(
            fs::read(&before_path).unwrap(),
            b"outside replacement bytes"
        );
        let mut book = EpubReader::open(File::open(&after_path).unwrap()).unwrap();
        assert!(first_readable_spine(&mut book).is_ok());
        let _ = key;
    }

    #[test]
    fn cr262_4975348088_a_late_source_replacement_is_never_unlinked() {
        // Both ways a move removes its old name: after publishing the verified
        // EPUB, and when the destination already holds it.
        for published in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let library = temp.path().join("Commonplace");
            let cache = temp.path().join("cache");
            let source = fixture(temp.path());
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let (_key, media) = imported(&mut brain, &library, &source);
            let before = "Books/Rao_Mira/Tide.epub";
            let after = "Books/Lee_Mira/After.epub";
            let before_path = library.join(before);
            let after_path = library.join(after);
            let orig_inode = Inode::of(&File::open(&before_path).unwrap()).unwrap();
            if published {
                fs::create_dir_all(after_path.parent().unwrap()).unwrap();
                fs::hard_link(&before_path, &after_path).unwrap();
            }
            let step = Move {
                media: media.clone(),
                before: before.into(),
                after: after.into(),
                inode: orig_inode.clone(),
            };
            let root = Directory::open(&library).unwrap();
            let swapped = library.join("Books/Rao_Mira/.swap-tmp");
            let (from, to) = (swapped.clone(), before_path.clone());
            // Another local operation replaces the old name after the final
            // inode check and before it is removed.
            BEFORE_DETACH.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    fs::write(&from, b"late outside replacement").unwrap();
                    fs::rename(&from, &to).unwrap();
                }));
            });
            move_file(&root, &step, true).unwrap();
            BEFORE_DETACH.with(|hook| hook.borrow_mut().take());
            assert!(Inode::of(&File::open(&after_path).unwrap()).unwrap() == orig_inode);
            assert_eq!(sha256_hex(&after_path), media.sha256);
            assert_eq!(fs::read(&before_path).unwrap(), b"late outside replacement");
            let stray = fs::read_dir(library.join("Books/Rao_Mira"))
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().starts_with(".wros-detach"))
                .count();
            assert_eq!(stray, 0, "no private name is left behind");
        }
    }

    #[test]
    fn cr262_4981782560_a_failed_sync_after_a_detach_leaves_no_hidden_entry() {
        for published in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let library = temp.path().join("Commonplace");
            let cache = temp.path().join("cache");
            let source = fixture(temp.path());
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let (_key, media) = imported(&mut brain, &library, &source);
            let before = "Books/Rao_Mira/Tide.epub";
            let after = "Books/Lee_Mira/After.epub";
            let before_path = library.join(before);
            let after_path = library.join(after);
            let orig_inode = Inode::of(&File::open(&before_path).unwrap()).unwrap();
            if published {
                fs::create_dir_all(after_path.parent().unwrap()).unwrap();
                fs::hard_link(&before_path, &after_path).unwrap();
            }
            let step = Move {
                media: media.clone(),
                before: before.into(),
                after: after.into(),
                inode: orig_inode.clone(),
            };
            let root = Directory::open(&library).unwrap();
            let swapped = library.join("Books/Rao_Mira/.swap-tmp");
            let (from, to) = (swapped.clone(), before_path.clone());
            BEFORE_DETACH.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    fs::write(&from, b"late outside replacement").unwrap();
                    fs::rename(&from, &to).unwrap();
                }));
            });
            FAIL_SYNC_AFTER_DETACH.with(|fail| fail.set(true));
            let result = move_file(&root, &step, true);
            FAIL_SYNC_AFTER_DETACH.with(|fail| fail.set(false));
            BEFORE_DETACH.with(|hook| hook.borrow_mut().take());
            assert!(result.is_err(), "the failed sync is reported");
            assert_eq!(fs::read(&before_path).unwrap(), b"late outside replacement");
            assert!(Inode::of(&File::open(&after_path).unwrap()).unwrap() == orig_inode);
            let stray = fs::read_dir(library.join("Books/Rao_Mira"))
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().starts_with(DETACH_PREFIX))
                .count();
            assert_eq!(stray, 0, "no private name is left behind");
        }
    }

    #[test]
    fn cr262_arch_detach_recovery_settles_entries_left_under_a_private_name() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let before = "Books/Rao_Mira/Tide.epub";
        let after = "Books/Lee_Mira/After.epub";
        let before_path = library.join(before);
        let after_path = library.join(after);
        let orig_inode = Inode::of(&File::open(&before_path).unwrap()).unwrap();
        // A move published its destination, detached the old name and stopped;
        // an outside file was also left detached at the other end.
        fs::create_dir_all(after_path.parent().unwrap()).unwrap();
        fs::hard_link(&before_path, &after_path).unwrap();
        let folder = library.join("Books/Rao_Mira");
        fs::rename(
            &before_path,
            folder.join(detach_name("Tide.epub", &orig_inode)),
        )
        .unwrap();
        fs::write(
            after_path
                .parent()
                .unwrap()
                .join(detach_name("After.epub", &orig_inode)),
            b"outside work",
        )
        .unwrap();
        fs::write(folder.join(format!("{DETACH_PREFIX}1")), b"unrelated").unwrap();
        let intent = Intent {
            key,
            before: None,
            after: String::new(),
            links: Vec::new(),
            moves: vec![Move {
                media: media.clone(),
                before: before.into(),
                after: after.into(),
                inode: orig_inode.clone(),
            }],
        };
        let root = Directory::open(&library).unwrap();
        settle_leftover_detaches(&root, &intent, true).unwrap();
        let stray = fs::read_dir(&folder)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(DETACH_PREFIX))
            .count();
        assert_eq!(stray, 1);
        assert_eq!(
            fs::read(folder.join(format!("{DETACH_PREFIX}1"))).unwrap(),
            b"unrelated"
        );
        assert!(Inode::of(&File::open(&after_path).unwrap()).unwrap() == orig_inode);
        let kept: Vec<Vec<u8>> = fs::read_dir(library.join(DAMAGED))
            .unwrap()
            .map(|entry| fs::read(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(
            kept,
            vec![b"outside work".to_vec()],
            "the outside file is set aside"
        );
    }

    #[test]
    fn cr262_4981782569_an_aside_name_fits_the_filesystem_limit() {
        let long = format!("{}.epub", "é".repeat(125));
        assert_eq!(long.len(), 255);
        for number in [0, 7, 12345] {
            let aside = aside_name(&long, number);
            assert!(aside.len() <= MAX_NAME_BYTES, "{} bytes", aside.len());
            assert!(aside.ends_with(&format!(".{number}")));
        }
        assert_eq!(aside_name("Tide.epub", 3), "Tide.epub.3");
        // A late replacement under a 255-byte name, whose name is taken again,
        // still goes aside instead of staying hidden.
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        fs::create_dir_all(library.join("Books/Rao_Mira")).unwrap();
        let root = Directory::open(&library).unwrap();
        let (folder, _) = parent(&root, &format!("Books/Rao_Mira/{long}"), false)
            .unwrap()
            .unwrap();
        let dir = library.join("Books/Rao_Mira");
        fs::write(dir.join(format!("{DETACH_PREFIX}0")), b"replacement").unwrap();
        fs::write(dir.join(&long), b"taken again").unwrap();
        let unrelated = Inode {
            device: 0,
            number: 0,
        };
        assert!(
            !settle_detached(
                &root,
                &folder,
                &format!("{DETACH_PREFIX}0"),
                &long,
                &unrelated
            )
            .unwrap()
        );
        assert!(!dir.join(format!("{DETACH_PREFIX}0")).exists());
        assert_eq!(
            fs::read(library.join(DAMAGED).join(aside_name(&long, 0))).unwrap(),
            b"replacement"
        );
    }

    #[test]
    fn cr262_4975348100_committed_replay_accepts_a_kept_source_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (_key, media) = imported(&mut brain, &library, &source);
        let before = "Books/Rao_Mira/Tide.epub";
        let after = "Books/Lee_Mira/After.epub";
        let before_path = library.join(before);
        let after_path = library.join(after);
        let orig_inode = Inode::of(&File::open(&before_path).unwrap()).unwrap();
        let step = Move {
            media: media.clone(),
            before: before.into(),
            after: after.into(),
            inode: orig_inode.clone(),
        };
        let root = Directory::open(&library).unwrap();
        // A move that finished while keeping an outside file at the old name.
        fs::create_dir_all(after_path.parent().unwrap()).unwrap();
        fs::hard_link(&before_path, &after_path).unwrap();
        fs::remove_file(&before_path).unwrap();
        fs::write(&before_path, b"outside replacement").unwrap();
        // Replaying the committed move accepts it and leaves both files alone.
        move_file(&root, &step, true).unwrap();
        assert!(Inode::of(&File::open(&after_path).unwrap()).unwrap() == orig_inode);
        assert_eq!(fs::read(&before_path).unwrap(), b"outside replacement");
        // Without the verified destination it is still a conflict.
        fs::remove_file(&after_path).unwrap();
        assert!(move_file(&root, &step, true).is_err());
        assert_eq!(fs::read(&before_path).unwrap(), b"outside replacement");
    }

    #[test]
    fn rc36_cr214_001() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let backed = library.join(backup_path(&media.sha256));
        let original = library.join("Books/Rao_Mira/Tide.epub");

        // Simulate rc35 stripping the private filing field and a restore that
        // kept files/<sha256> without its Books/ link (while an unrelated file
        // occupies the old readable name).
        let mut stripped = brain.edition(key).unwrap().unwrap();
        stripped.bibliography.remove(EPUB_FILING_FIELD);
        let edit = brain
            .local_edit(Change::PutEdition {
                key,
                edition: stripped,
            })
            .unwrap();
        brain.append(edit).unwrap();
        fs::remove_file(&original).unwrap();
        fs::write(&original, b"unrelated occupant").unwrap();
        assert_eq!(fs::metadata(&backed).unwrap().nlink(), 1);
        assert_eq!(brain.epub_attachments(key).unwrap()[0].filed_path, None);

        let pending = library.join(".wros-media-publication-v1");
        fs::write(&pending, b"unresolved").unwrap();
        let (saved, notice) = brain
            .open_epub_file_with_notice(key, &media.sha256)
            .unwrap();
        assert!(notice.unwrap().contains("media recovery"));
        assert_eq!(
            saved.metadata().unwrap().ino(),
            fs::metadata(&backed).unwrap().ino()
        );
        assert_eq!(fs::read(&pending).unwrap(), b"unresolved");
        assert_eq!(brain.epub_attachments(key).unwrap()[0].filed_path, None);
        fs::remove_file(&pending).unwrap();
        let first = original.with_file_name("First.epub");
        let second = original.with_file_name("Second.epub");
        fs::hard_link(&backed, &first).unwrap();
        fs::hard_link(&backed, &second).unwrap();
        for _ in 0..2 {
            let (_, warning) = brain
                .open_epub_file_with_notice(key, &media.sha256)
                .unwrap();
            assert!(warning.unwrap().contains("Multiple readable names"));
            assert_eq!(fs::metadata(&backed).unwrap().nlink(), 3);
            assert!(brain.epub_attachments(key).unwrap()[0].filed_path.is_none());
        }
        fs::remove_file(&first).unwrap();
        let books = library.join("Books");
        let moved = library.join("aside");
        fs::rename(&books, &moved).unwrap();
        fs::write(&books, b"occupied").unwrap();
        let (saved, warning) = brain
            .open_epub_file_with_notice(key, &media.sha256)
            .unwrap();
        assert!(warning.unwrap().contains("readable name"));
        assert_eq!(
            saved.metadata().unwrap().ino(),
            fs::metadata(&backed).unwrap().ino()
        );
        assert!(!library.join(INTENT).exists());
        fs::remove_file(&books).unwrap();
        fs::rename(&moved, &books).unwrap();
        fs::remove_file(&second).unwrap();
        FAIL_REFILE_AFTER_LINK.with(|fail| fail.set(true));
        let (opened, notice) = brain
            .open_epub_file_with_notice(key, &media.sha256)
            .unwrap();
        assert!(notice.unwrap().contains("injected refile sync failure"));
        assert_eq!(
            opened.metadata().unwrap().ino(),
            fs::metadata(&backed).unwrap().ino()
        );
        assert!(!library.join(INTENT).exists());
        assert_eq!(brain.epub_attachments(key).unwrap()[0].filed_path, None);
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        let refiled = brain.epub_attachments(key).unwrap()[0]
            .filed_path
            .clone()
            .expect("open_epub must refile the verified backup when no readable name survived");
        assert_ne!(refiled, "Books/Rao_Mira/Tide.epub");
        assert_eq!(fs::read(&original).unwrap(), b"unrelated occupant");
        let refiled_path = library.join(&refiled);
        assert!(refiled_path.is_file());
        assert_eq!(
            fs::metadata(&refiled_path).unwrap().ino(),
            fs::metadata(&backed).unwrap().ino()
        );
        assert_eq!(sha256_hex(&refiled_path), media.sha256);
    }

    #[test]
    fn rc36_cr214_012() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let (key, media) = imported(&mut brain, &library, &source);
        let readable = library.join("Books/Rao_Mira/Tide.epub");
        let backed = library.join(backup_path(&media.sha256));
        let other = brain
            .create_work(Place::default(), edition("Another edition", "Rao"))
            .unwrap();

        // Remove files/<sha256> while the verified readable file remains.
        fs::remove_file(&backed).unwrap();
        let staged = stage(&library, &source);
        let outcome = brain
            .import_epub(EpubDestination::Existing(other), &staged, false)
            .expect("missing backup link must be rebuilt from verified readable file");
        assert!(matches!(
            outcome,
            EpubImport::Duplicate { key: found, .. } if found == key
        ));
        assert!(backed.is_file());
        assert_eq!(
            fs::metadata(&backed).unwrap().ino(),
            fs::metadata(&readable).unwrap().ino()
        );
        assert_eq!(sha256_hex(&backed), media.sha256);

        // Sharing now succeeds.
        saved(
            brain
                .import_epub(EpubDestination::Existing(other), &staged, true)
                .unwrap(),
        );

        // Keep rejecting an occupied (corrupt) backup path.
        let third = brain
            .create_work(Place::default(), edition("Third edition", "Rao"))
            .unwrap();
        fs::remove_file(&backed).unwrap();
        fs::write(&backed, b"wrong bytes").unwrap();
        assert!(
            brain
                .import_epub(EpubDestination::Existing(third), &staged, false)
                .is_err()
        );

        // Keep rejecting a separate-inode copy at the backup path.
        fs::remove_file(&backed).unwrap();
        fs::copy(&source, &backed).unwrap();
        assert_ne!(
            fs::metadata(&backed).unwrap().ino(),
            fs::metadata(&readable).unwrap().ino()
        );
        assert!(
            brain
                .import_epub(EpubDestination::Existing(third), &staged, false)
                .is_err()
        );
    }

    #[test]
    fn rc36_cr214_013() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let staged = stage(&library, &source);
        let media = staged.media().clone();
        let root = Directory::open(&library).unwrap();
        let saved_backup = backup_path(&media.sha256);
        let filed = "Books/Rao_Mira/Tide.epub";
        let mut ed = edition("Tide", "Rao");
        set_filing(&mut ed, &media.sha256, filed);
        ed.files.push(media.clone());
        let after = fingerprint(&ed).unwrap();
        brain.refresh_view().unwrap();
        let edit = brain
            .local_edit(Change::CreateWork {
                place: Place::default(),
                edition: ed,
            })
            .unwrap();
        let key = EditionKey {
            work: NodeId::Note(edit.id),
            edition: edit.id,
        };
        let links = [saved_backup.as_str(), filed]
            .into_iter()
            .map(|p| Link {
                media: media.clone(),
                path: p.into(),
                inode: Inode::of(&staged.file).unwrap(),
            })
            .collect();
        let intent = Intent {
            key,
            before: None,
            after,
            links,
            moves: Vec::new(),
        };

        let guard = brain.journal.lock_library_publication().unwrap();
        let outcome = brain
            .publish_epub_with_cleanup(&root, intent, edit, Some(&staged.file), &guard, |_| {
                Err("simulated intent removal failure".into())
            })
            .expect("committed import must not fail when only intent cleanup fails");
        drop(guard);
        drop(staged);

        assert!(
            outcome
                .cleanup_error
                .as_deref()
                .is_some_and(|msg| msg.contains("simulated intent removal failure")),
            "cleanup failure must be reported separately: {outcome:?}"
        );
        // The committed edition and both links are already saved, and the intent
        // stays on disk as recoverable state until cleanup can succeed.
        assert!(brain.edition(key).unwrap().is_some());
        assert!(library.join(INTENT).is_file());
        assert_eq!(
            fs::metadata(library.join(&saved_backup)).unwrap().ino(),
            fs::metadata(library.join(filed)).unwrap().ino()
        );

        // Hiding a work before cleanup must not turn a committed import
        // into a rollback. Both deletion paths must still allow restoration.
        let record = fs::read(library.join(INTENT)).unwrap();
        let deletion = brain.delete_note(key.work).unwrap();
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(!library.join(INTENT).exists());
        brain.restore_deletion(deletion).unwrap();
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        fs::write(library.join(INTENT), record).unwrap();
        brain.delete_everywhere(key.work).unwrap();
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(!library.join(INTENT).exists());
        brain.restore_item(key.work).unwrap();
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(!library.join(INTENT).exists());
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        assert_eq!(sha256_hex(&library.join(filed)), media.sha256);
    }

    #[test]
    fn cr262_4968535255_a_pdf_added_after_a_stuck_epub_intent_still_reopens() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let source = fixture(temp.path());
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let staged = stage(&library, &source);
        let media = staged.media().clone();
        let root = Directory::open(&library).unwrap();
        let saved_backup = backup_path(&media.sha256);
        let filed = "Books/Rao_Mira/Tide.epub";
        let mut ed = edition("Tide", "Rao");
        set_filing(&mut ed, &media.sha256, filed);
        ed.files.push(media.clone());
        let after = fingerprint(&ed).unwrap();
        brain.refresh_view().unwrap();
        let edit = brain
            .local_edit(Change::CreateWork {
                place: Place::default(),
                edition: ed,
            })
            .unwrap();
        let key = EditionKey {
            work: NodeId::Note(edit.id),
            edition: edit.id,
        };
        let links = [saved_backup.as_str(), filed]
            .into_iter()
            .map(|p| Link {
                media: media.clone(),
                path: p.into(),
                inode: Inode::of(&staged.file).unwrap(),
            })
            .collect();
        let intent = Intent {
            key,
            before: None,
            after,
            links,
            moves: Vec::new(),
        };
        let guard = brain.journal.lock_library_publication().unwrap();
        brain
            .publish_epub_with_cleanup(&root, intent, edit, Some(&staged.file), &guard, |_| {
                Err("simulated intent removal failure".into())
            })
            .unwrap();
        drop(guard);
        drop(staged);
        assert!(library.join(INTENT).is_file());

        // The next save on the same edition is a PDF import.
        let pdf = temp.path().join("Tide.pdf");
        fs::write(&pdf, "%PDF-1.7\n%tide\n%%EOF\n").unwrap();
        let staged_pdf = crate::library::filing::stage_local_media(
            &library,
            temp.path(),
            &pdf,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        brain
            .import_media_staged(
                crate::bounded_store::MediaDestination::Existing(key),
                &staged_pdf,
                false,
            )
            .unwrap();
        drop(staged_pdf);

        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache)
            .expect("Commonplace reopens after the EPUB intent and a later PDF import");
        assert!(!library.join(INTENT).exists());
        assert!(brain.open_epub(key, &media.sha256).is_ok());
        let edition = brain.edition(key).unwrap().unwrap();
        assert_eq!(edition.files.len(), 2, "both attachments stay saved");
    }
}
