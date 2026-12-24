//! Shared publication, readable filing, rename preview/confirm, and crash
//! recovery for PDF, audio, and mixed-format Library editions.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{
    DirBuilderExt, DirEntryExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt,
};
use std::path::Path;

use grimoire_core::epub_names::{self, AuthorName, collision_key};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::*;
use crate::library::{
    EPUB_FILING_FIELD, MEDIA_FILING_FIELD, MediaKind,
    epub::Directory,
    filing::{
        StagedMedia, extension_for, file_candidates, filing_field_for, folder_for, is_audio,
        is_pdf, max_bytes_for,
    },
};

const INTENT: &str = ".wros-media-publication-v1";
pub(super) const DAMAGED: &str = ".wros-damaged-media";
const MAX_INTENT: u64 = 512 * 1024;
const OCCUPIED: &str = "A Library path is occupied by an unrelated file";
pub const MISSING_ATTACHMENT: &str = "The stored attachment is missing";
/// A filed PDF or audio file whose readable copy has the wrong size still
/// opens from its verified `files/` copy. The readable copy is left alone.
pub const READABLE_COPY_DIFFERS: &str = "The readable copy under Books or Audio differs from the saved file. WrOS left the readable copy unchanged.";

#[derive(Clone)]
pub enum MediaDestination {
    Existing(EditionKey),
    New(Edition),
}

pub enum MediaImport {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiledAttachment {
    pub media: Media,
    pub filed_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilingPaths {
    version: Option<String>,
    links: Vec<Link>,
    moves: Vec<Move>,
}

impl FilingPaths {
    pub fn proposed(&self) -> impl Iterator<Item = &str> {
        self.links
            .iter()
            .map(|link| link.path.as_str())
            .chain(self.moves.iter().map(|step| step.after.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.moves.is_empty()
    }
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Link {
    media: Media,
    path: String,
    inode: Inode,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Move {
    media: Media,
    before: String,
    after: String,
    inode: Inode,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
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

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublishCheckpoint {
    Intent,
    Link(usize),
    Move(usize),
    Journal,
}

impl PagedBrain {
    pub fn edition_with_media(
        &mut self,
        hash: &str,
        kind: MediaKind,
    ) -> Result<Option<EditionKey>> {
        self.refresh_view()?;
        Ok(self.media_owner(hash, kind, false)?.map(|(key, _)| key))
    }

    pub fn media_attachments(&mut self, key: EditionKey) -> Result<Vec<FiledAttachment>> {
        let edition = self.edition(key)?.ok_or("Choose a Library edition first")?;
        edition
            .files
            .into_iter()
            .map(|media| {
                let filed_path = self
                    .media_owner(&media.sha256, media.kind, true)?
                    .and_then(|(_, owner)| filing(&owner, &media).map(str::to_owned));
                Ok(FiledAttachment { media, filed_path })
            })
            .collect()
    }

    /// Resolve and verify an attached PDF or audio file before handing its open
    /// descriptor to a reader or caller. Legacy attachments open by hash;
    /// filed attachments rebuild a missing readable link from the verified
    /// `files/<sha256>` compatibility link.
    pub fn open_filed_media(
        &mut self,
        key: EditionKey,
        hash: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<File> {
        self.recover_media_publication()?;
        let attachment = self
            .media_attachments(key)?
            .into_iter()
            .find(|attachment| attachment.media.sha256 == hash)
            .ok_or("This attachment is no longer attached")?;
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let backup = backup_path(hash);
        let path = attachment.filed_path.as_deref().unwrap_or(&backup);
        let file = match verify_path_until(&root, path, &attachment.media, &cancelled)? {
            Some(file) => file,
            None if path != backup => {
                let _guard = self.journal.lock_library_publication()?;
                let file = verify_path_until(&root, &backup, &attachment.media, &cancelled)?
                    .ok_or(MISSING_ATTACHMENT)?;
                // This descriptor-only API has no notice channel.
                try_repair_link(&root, path, &file)?;
                file
            }
            None => return Err(MISSING_ATTACHMENT.into()),
        };
        if attachment.filed_path.is_none()
            && attachment.media.kind != MediaKind::Epub
            && file.metadata()?.nlink() > 1
            && let Some(found) = existing_readable(&root, &file, attachment.media.kind)?
            && let Some((owner, mut edition)) =
                self.media_owner(hash, attachment.media.kind, false)?
        {
            if self.recover_epub_publication().is_err() {
                self.journal.require_healthy()?;
                return Ok(file);
            }
            set_filing(&mut edition, &attachment.media, &found);
            let edit = self.local_edit(Change::PutEdition {
                key: owner,
                edition,
            })?;
            self.append(edit)?;
        }
        Ok(file)
    }

    /// Require both links for Library Drop. Only a reader can use a
    /// verified descriptor in place of a missing link.
    pub fn ensure_media_available(
        &mut self,
        key: EditionKey,
        hash: &str,
    ) -> Result<Option<&'static str>> {
        let (notice, fallback) = self.prepare_media_read(key, hash)?;
        if fallback.is_some() {
            return Err(notice.unwrap_or("Cannot restore the Library link.").into());
        }
        Ok(notice)
    }

    /// A missing link normally gets repaired. If write permissions prevent
    /// that write, hand the reader the verified file without reopening a name.
    pub fn prepare_media_read(
        &mut self,
        key: EditionKey,
        hash: &str,
    ) -> Result<(Option<&'static str>, Option<File>)> {
        self.recover_media_publication()?;
        let attachment = self
            .media_attachments(key)?
            .into_iter()
            .find(|attachment| attachment.media.sha256 == hash)
            .ok_or("This attachment is no longer attached")?;
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let backup = backup_path(hash);
        let backup_file = open_existing(&root, &backup)?;
        if let Some(filed) = attachment.filed_path.as_deref() {
            let filed_file = open_existing(&root, filed)?;
            match (backup_file, filed_file) {
                (None, Some(_)) => {
                    let _guard = self.journal.lock_library_publication()?;
                    if open_existing(&root, &backup)?.is_none() {
                        let readable = verify_path(&root, filed, &attachment.media)?
                            .ok_or(MISSING_ATTACHMENT)?;
                        if !try_repair_link(&root, &backup, &readable)? {
                            return Ok((
                                Some("Cannot restore the backup link. Check Library write access."),
                                Some(readable),
                            ));
                        }
                    }
                }
                (Some(_), None) => {
                    let _guard = self.journal.lock_library_publication()?;
                    if open_existing(&root, filed)?.is_none() {
                        let stored = verify_path(&root, &backup, &attachment.media)?
                            .ok_or(MISSING_ATTACHMENT)?;
                        if !try_repair_link(&root, filed, &stored)? {
                            return Ok((
                                Some(
                                    "Cannot restore the readable link. Check Library write access.",
                                ),
                                Some(stored),
                            ));
                        }
                    }
                }
                (Some(backup_file), Some(filed_file)) => {
                    if backup_file.metadata()?.len() != attachment.media.size {
                        return Err(Directory::DIFFERS.into());
                    }
                    if Inode::of(&backup_file)? != Inode::of(&filed_file)?
                        && filed_file.metadata()?.len() != attachment.media.size
                    {
                        return Ok((Some(READABLE_COPY_DIFFERS), None));
                    }
                }
                (None, None) => return Err(MISSING_ATTACHMENT.into()),
            }
        } else {
            let backup_file = backup_file.ok_or(MISSING_ATTACHMENT)?;
            if backup_file.metadata()?.len() != attachment.media.size {
                return Err(Directory::DIFFERS.into());
            }
        }
        Ok((None, None))
    }

    /// The readable copy that background work should still compare with the
    /// saved file. A separate copy may have changed size since preflight;
    /// the worker reports that mismatch too. Nothing is hashed here.
    pub fn readable_copy_to_check(
        &mut self,
        key: EditionKey,
        hash: &str,
    ) -> Result<Option<String>> {
        let Some(attachment) = self
            .media_attachments(key)?
            .into_iter()
            .find(|attachment| attachment.media.sha256 == hash)
        else {
            return Ok(None);
        };
        let Some(filed) = attachment.filed_path else {
            return Ok(None);
        };
        let root = Directory::open(self.library_root()?)?;
        let (Some(backup), Some(readable)) = (
            open_existing(&root, &backup_path(hash))?,
            open_existing(&root, &filed)?,
        ) else {
            return Ok(None);
        };
        if Inode::of(&backup)? == Inode::of(&readable)? {
            return Ok(None);
        }
        Ok(Some(filed))
    }

    pub fn restore_media(
        &mut self,
        key: EditionKey,
        hash: &str,
        replacement: Option<&StagedMedia>,
    ) -> Result<()> {
        let other_recovery = self.recover_epub_publication();
        self.recover_media_publication()?;
        let attachment = self
            .media_attachments(key)?
            .into_iter()
            .find(|file| file.media.sha256 == hash)
            .ok_or("This attachment is no longer attached")?;
        if replacement.is_some_and(|staged| {
            staged.media.sha256 != hash || staged.media.size != attachment.media.size
        }) {
            return Err(
                "This is a different file. Add it separately to keep each item's place.".into(),
            );
        }
        let Some((owner, mut edition)) = self.media_owner(hash, attachment.media.kind, true)?
        else {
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
                let file = &replacement.ok_or("Locate the original file")?.file;
                let (folder, name) =
                    parent(&root, &path, true)?.ok_or("Missing Library files folder")?;
                folder.link(file, name)?;
            }
            return Ok(());
        };
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let path = attachment.filed_path.ok_or("Missing filing path")?;
        let backed = backup_path(hash);
        let guard = self.journal.lock_library_publication()?;
        let readable = verify_path(&root, &path, &attachment.media);
        // Only an occupied name needs a new filing and an edition edit.
        // Restoring a verified link at its saved path is independent.
        if readable.is_err() {
            other_recovery?;
        }
        if let Ok(Some(existing)) = readable {
            let backup = verify_backup(
                &root,
                hash,
                &attachment.media,
                replacement.map(|_| &existing),
            )?;
            if let Some(backup) = &backup {
                if Inode::of(&existing)? != Inode::of(backup)? {
                    return Err("The readable file and its backup are separate files. Move the readable copy aside, then try restoring again.".into());
                }
            } else {
                let (folder, name) =
                    parent(&root, &backed, true)?.ok_or("Missing Library files folder")?;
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
            .ok_or("Locate the original file")?;
        if matches!(readable, Ok(None)) {
            if backup.is_none() {
                let (folder, name) =
                    parent(&root, &backed, true)?.ok_or("Missing Library files folder")?;
                folder.link(file, name)?;
            }
            let (folder, name) =
                parent(&root, &path, true)?.ok_or("Missing Library media folder")?;
            folder.link(file, name)?;
            return Ok(());
        }
        let before = Some(fingerprint(&edition)?);
        let filed = self.plan_media_path(
            &root,
            &edition,
            &attachment.media,
            None,
            &HashSet::from([collision_key(&path)]),
        )?;
        set_filing(&mut edition, &attachment.media, &filed);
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
        self.publish_media_with_guard(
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

    pub fn import_media_staged(
        &mut self,
        destination: MediaDestination,
        staged: &StagedMedia,
        share: bool,
    ) -> Result<MediaImport> {
        self.import_media_staged_inner(destination, staged, share, None)
    }

    fn import_media_staged_inner(
        &mut self,
        destination: MediaDestination,
        staged: &StagedMedia,
        share: bool,
        #[cfg(test)] stop_at: Option<PublishCheckpoint>,
        #[cfg(not(test))] _stop_at: Option<()>,
    ) -> Result<MediaImport> {
        self.recover_epub_publication()?;
        self.recover_media_publication()?;
        self.refresh_view()?;
        let media = &staged.media;
        let current = match &destination {
            MediaDestination::Existing(key) => Some((
                *key,
                self.edition(*key)?
                    .ok_or("Choose a Library edition first")?,
            )),
            MediaDestination::New(_) => None,
        };
        let root_path = self.library_root()?.to_owned();
        let root = Directory::open(&root_path)?;
        let stored = backup_path(&media.sha256);
        let backup = verify_path(&root, &stored, media)?;
        let owner = self.media_owner(&media.sha256, media.kind, true)?;
        let file = backup.as_ref().unwrap_or(&staged.file);
        let inode = Inode::of(file)?;
        if let Some((_, owner_edition)) = &owner {
            let path = filing(owner_edition, media).ok_or("Invalid media filing")?;
            let existing = match verify_path(&root, path, media)? {
                Some(existing) => existing,
                None if backup.is_some() => {
                    let _guard = self.journal.lock_library_publication()?;
                    let (folder, name) =
                        parent(&root, path, true)?.ok_or("Missing Library media folder")?;
                    folder.link(file, name)?;
                    verify_path(&root, path, media)?
                        .ok_or("Find the missing file again before sharing it")?
                }
                None => return Err("Find the missing file again before sharing it".into()),
            };
            if backup.is_none() || Inode::of(&existing)? != inode {
                return Err(
                    "The readable file and its backup link differ. Find the file again.".into(),
                );
            }
        }
        let already_attached = current.as_ref().is_some_and(|(_, edition)| {
            edition
                .files
                .iter()
                .any(|existing| existing.sha256 == media.sha256)
        });
        if !already_attached
            && !share
            && let Some((key, edition)) =
                owner
                    .clone()
                    .or(self.media_owner(&media.sha256, media.kind, false)?)
        {
            if backup.is_none() {
                return Err("Find the missing file again before sharing it".into());
            }
            return Ok(MediaImport::Duplicate {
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
                .ok_or("This attachment is no longer attached")?;
            return Ok(MediaImport::Saved {
                key,
                media,
                already_attached: true,
            });
        }

        let mut updated = match destination {
            MediaDestination::Existing(_) => current
                .as_ref()
                .ok_or("Choose a Library edition first")?
                .1
                .clone(),
            MediaDestination::New(edition) => edition,
        };
        let mut links = Vec::new();
        if owner.is_none() {
            let filed = self.plan_media_path(&root, &updated, media, None, &HashSet::new())?;
            set_filing(&mut updated, media, &filed);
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
            return Err("Check the edition details before adding this file".into());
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
        #[cfg(test)]
        if let Some(checkpoint) = stop_at {
            return self
                .publish_media_stop_at(&root, intent, edit, Some(file), checkpoint)
                .map(|()| MediaImport::Saved {
                    key,
                    media: media.clone(),
                    already_attached,
                });
        }
        self.publish_media(&root, intent, edit, Some(file))?;
        Ok(MediaImport::Saved {
            key,
            media: media.clone(),
            already_attached,
        })
    }

    /// Preview readable filename updates for an edition edit across EPUB, PDF,
    /// and audio attachments, including offering readable filing for legacy
    /// (hash-only) PDF and audio attachments owned by no other edition.
    pub fn preview_edition_filing(
        &mut self,
        key: EditionKey,
        updated: &Edition,
    ) -> Result<FilingPaths> {
        let current = self
            .edition(key)?
            .ok_or("This Library edition is no longer available")?;
        self.recover_epub_publication()?;
        self.recover_media_publication()?;
        self.refresh_view()?;
        self.plan_filing_changes(&current, updated, true)
    }

    pub fn confirm_edition_filing(
        &mut self,
        key: EditionKey,
        updated: Edition,
        paths: FilingPaths,
    ) -> Result<()> {
        let current = self
            .edition(key)?
            .ok_or("This Library edition is no longer available")?;
        self.save_edition_filing(key, current, updated, Some(paths))
    }

    pub(super) fn save_edition_filing(
        &mut self,
        key: EditionKey,
        current: Edition,
        mut updated: Edition,
        preview: Option<FilingPaths>,
    ) -> Result<()> {
        self.recover_epub_publication()?;
        self.recover_media_publication()?;
        let offer_legacy = preview.is_some();
        let paths = self.plan_filing_changes(&current, &updated, offer_legacy)?;
        if preview.as_ref().is_some_and(|preview| preview != &paths) {
            return Err("The proposed filename changed. Review the edition again.".into());
        }
        for field in [EPUB_FILING_FIELD, MEDIA_FILING_FIELD] {
            if let Some(map) = current.bibliography.get(field) {
                updated.bibliography.insert(field.into(), map.clone());
            }
        }
        for link in &paths.links {
            set_filing(&mut updated, &link.media, &link.path);
        }
        for step in &paths.moves {
            set_filing(&mut updated, &step.media, &step.after);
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
        if paths.is_empty() {
            self.append(edit)?;
        } else {
            let root_path = self.library_root()?.to_owned();
            let root = Directory::open(&root_path)?;
            let intent = Intent {
                key,
                before,
                after,
                links: paths.links,
                moves: paths.moves,
            };
            self.publish_media(&root, intent, edit, None)?;
        }
        Ok(())
    }

    fn plan_filing_changes(
        &self,
        current: &Edition,
        updated: &Edition,
        offer_legacy: bool,
    ) -> Result<FilingPaths> {
        let version = Some(fingerprint(current)?);
        let details_changed = current.title() != updated.title()
            || filing_details(current) != filing_details(updated);
        let has_filed = current.bibliography.contains_key(EPUB_FILING_FIELD)
            || current.bibliography.contains_key(MEDIA_FILING_FIELD);
        let has_legacy_candidate = offer_legacy
            && current
                .files
                .iter()
                .any(|media| is_legacy_filing_candidate(current, media));
        if (!has_filed || !details_changed) && !has_legacy_candidate {
            return Ok(FilingPaths {
                version,
                links: Vec::new(),
                moves: Vec::new(),
            });
        }
        let root = Directory::open(self.library_root()?)?;
        let mut reserved = HashSet::new();
        let mut links = Vec::new();
        let mut moves = Vec::new();

        for media in &current.files {
            if let Some(before) = filing(current, media) {
                if !details_changed {
                    continue;
                }
                let after = self.plan_media_path(&root, updated, media, Some(before), &reserved)?;
                reserved.insert(collision_key(&after));
                if after != before {
                    let old = verify_path(&root, before, media)?
                        .ok_or("Find the missing file again before renaming it")?;
                    if let Some(alias) = verify_path(&root, &after, media)?
                        && Inode::of(&alias)? == Inode::of(&old)?
                    {
                        return Err("This filesystem cannot change the file's name in place".into());
                    }
                    let backup =
                        verify_same_inode_or_path(&root, &backup_path(&media.sha256), media, &old)?
                            .ok_or("The file's backup link is missing")?;
                    let inode = Inode::of(&old)?;
                    if Inode::of(&backup)? != inode {
                        return Err("The readable file and its backup link differ".into());
                    }
                    moves.push(Move {
                        media: media.clone(),
                        before: before.into(),
                        after,
                        inode,
                    });
                }
            } else if offer_legacy
                && is_legacy_filing_candidate(current, media)
                && self.media_owner(&media.sha256, media.kind, true)?.is_none()
                && let Some(backup) = verify_path(&root, &backup_path(&media.sha256), media)?
            {
                let filed = self.plan_media_path(&root, updated, media, None, &reserved)?;
                reserved.insert(collision_key(&filed));
                links.push(Link {
                    media: media.clone(),
                    path: filed,
                    inode: Inode::of(&backup)?,
                });
            }
        }
        Ok(FilingPaths {
            version,
            links,
            moves,
        })
    }

    fn media_owner(
        &self,
        hash: &str,
        kind: MediaKind,
        filed_only: bool,
    ) -> Result<Option<(EditionKey, Edition)>> {
        use rusqlite::OptionalExtension;

        let kind_name = match kind {
            MediaKind::Epub => "Epub",
            MediaKind::Pdf => "Pdf",
            MediaKind::Audio => "Audio",
        };
        let field_path = format!("$.bibliography.{}", filing_field_for(kind));
        let mut query = self.view.prepare_cached(
            "SELECT e.id, e.data FROM library_editions e
             WHERE EXISTS (SELECT 1 FROM json_each(e.data, '$.files') m
                 WHERE json_extract(m.value, '$.sha256') = ?1 AND json_extract(m.value, '$.kind') = ?2)
             AND (NOT ?3 OR EXISTS (SELECT 1 FROM json_each(e.data, ?4) f WHERE f.key = ?1))
             ORDER BY e.creation LIMIT 1",
        )?;
        let data: Option<(String, String)> = query
            .query_row(params![hash, kind_name, filed_only, field_path], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        data.map(|(key, edition)| {
            Ok((serde_json::from_str(&key)?, serde_json::from_str(&edition)?))
        })
        .transpose()
    }

    fn plan_media_path(
        &self,
        root: &Directory<'_>,
        edition: &Edition,
        media: &Media,
        current: Option<&str>,
        reserved: &HashSet<String>,
    ) -> Result<String> {
        let ext = extension_for(media).ok_or("Unsupported attachment extension")?;
        let top = folder_for(media.kind);
        let (authors, year, label) = filing_details(edition);
        let top_dir = optional_dir(root, top)?;
        let neighbours = top_dir.as_ref().map(names).transpose()?.unwrap_or_default();
        let mut author_candidates = std::iter::once(None).chain((2..=u32::MAX).map(Some));
        let (folder, actual) = loop {
            let number = author_candidates.next().ok_or("No free author folder")?;
            let candidate = epub_names::author_candidate(&authors, number);
            match neighbours
                .get(&collision_key(&candidate))
                .map(Vec::as_slice)
            {
                None => break (candidate, None),
                Some([name]) => {
                    if let Some(dir) = &top_dir
                        && let Ok(directory) = dir.child(OsStr::new(name), false)
                    {
                        break (name.clone(), Some(directory));
                    }
                }
                _ => {}
            }
        };
        let occupied = actual.as_ref().map(names).transpose()?.unwrap_or_default();
        let prefix = format!("{top}/{folder}/");
        let prefix_key = collision_key(&prefix);
        let mut catalogue = HashSet::new();
        let mut query = self.view.prepare_cached(
            "SELECT j.value FROM library_editions e, json_each(e.data, ?1) j WHERE j.type = 'text'",
        )?;
        for field in [EPUB_FILING_FIELD, MEDIA_FILING_FIELD] {
            let mut rows = query.query([format!("$.bibliography.{field}")])?;
            while let Some(row) = rows.next()? {
                let path: String = row.get(0)?;
                let folded = collision_key(&path);
                if Some(path.as_str()) != current && folded.starts_with(&prefix_key) {
                    catalogue.insert(folded);
                }
            }
        }
        for name in file_candidates(edition.title(), year, label, &ext) {
            let candidate = format!("{prefix}{name}");
            let key = collision_key(&candidate);
            if reserved.contains(&key) || catalogue.contains(&key) {
                continue;
            }
            match occupied.get(&collision_key(&name)).map(Vec::as_slice) {
                None => return Ok(candidate),
                Some([existing]) if Some(format!("{prefix}{existing}").as_str()) == current => {
                    return Ok(candidate);
                }
                _ => {}
            }
        }
        Err("No free filename".into())
    }

    fn publish_media(
        &mut self,
        root: &Directory<'_>,
        intent: Intent,
        edit: Edit,
        source: Option<&File>,
    ) -> Result<()> {
        let guard = self.journal.lock_library_publication()?;
        self.publish_media_with_guard(root, intent, edit, source, &guard)
    }

    fn publish_media_with_guard(
        &mut self,
        root: &Directory<'_>,
        mut intent: Intent,
        edit: Edit,
        source: Option<&File>,
        guard: &crate::storage::LibraryPublication,
    ) -> Result<()> {
        write_intent(root, &intent)?;
        let result = (|| -> Result<()> {
            let mut rehydrated: Option<File> = None;
            for index in 0..intent.links.len() {
                let active = rehydrated.as_ref().or(source);
                match link_entry(root, &intent.links[index], active) {
                    Ok(()) => {}
                    Err(error)
                        if index == 0
                            && rehydrated.is_none()
                            && error
                                .downcast_ref::<io::Error>()
                                .is_some_and(|err| err.kind() == ErrorKind::NotFound)
                            && let Some(src) = source
                            && src.metadata()?.nlink() == 0 =>
                    {
                        // A prior rollback unlinked the O_TMPFILE's only link,
                        // clearing I_LINKABLE so linkat returns ENOENT. Clone
                        // the still-open verified descriptor into a fresh
                        // O_TMPFILE and update the intent before linking.
                        let fresh = rehydrate_unlinked_source(root, src, &intent.links[0].media)?;
                        let fresh_inode = Inode::of(&fresh)?;
                        for link in &mut intent.links {
                            link.inode = fresh_inode.clone();
                        }
                        clear_intent(root)?;
                        write_intent(root, &intent)?;
                        rehydrated = Some(fresh);
                        link_entry(root, &intent.links[0], rehydrated.as_ref())?;
                    }
                    Err(error) => return Err(error),
                }
            }
            for step in &intent.moves {
                move_file(root, step, true)?;
            }
            let before = self.projection_stamp();
            let update = self.journal.append_with_publication(edit.clone(), guard)?;
            if !update.is_empty() {
                let _ = self.advance_projection(&before, &edit);
            }
            clear_intent(root)?;
            Ok(())
        })();
        if let Err(error) = result {
            if self.journal.require_healthy().is_ok() {
                self.reconcile_media(root, &intent)?;
            }
            return Err(error);
        }
        Ok(())
    }

    /// Test-only helper that simulates an abrupt stop at a specific publication
    /// checkpoint without running inline cleanup, leaving the durable intent
    /// file on disk for `recover_media_publication` to reconcile on reopen.
    #[cfg(test)]
    fn publish_media_stop_at(
        &mut self,
        root: &Directory<'_>,
        intent: Intent,
        edit: Edit,
        source: Option<&File>,
        stop_at: PublishCheckpoint,
    ) -> Result<()> {
        let guard = self.journal.lock_library_publication()?;
        write_intent(root, &intent)?;
        if stop_at == PublishCheckpoint::Intent {
            return Err("injected stop after intent".into());
        }
        for (index, link) in intent.links.iter().enumerate() {
            link_entry(root, link, source)?;
            if stop_at == PublishCheckpoint::Link(index) {
                return Err("injected stop after link".into());
            }
        }
        for (index, step) in intent.moves.iter().enumerate() {
            move_file(root, step, true)?;
            if stop_at == PublishCheckpoint::Move(index) {
                return Err("injected stop after move".into());
            }
        }
        self.journal.append_with_publication(edit, &guard)?;
        if stop_at == PublishCheckpoint::Journal {
            return Err("injected stop after journal".into());
        }
        clear_intent(root)?;
        Ok(())
    }

    pub(super) fn recover_media_publication(&self) -> Result<()> {
        let location = self.library_root()?;
        match fs::symlink_metadata(location.join(INTENT)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        // Replay can change filing state. A read with no media intent
        // can repair a link without changing an edition or replaying EPUBs.
        self.recover_epub_publication()?;
        let root = Directory::open(location)?;
        let _guard = self.journal.lock_library_publication()?;
        let file = root.open_file(OsStr::new(INTENT))?;
        let mut data = Vec::new();
        file.take(MAX_INTENT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_INTENT {
            return Err("Commonplace media recovery record is too large".into());
        }
        self.reconcile_media(&root, &serde_json::from_slice(&data)?)
    }

    fn reconcile_media(&self, root: &Directory<'_>, intent: &Intent) -> Result<()> {
        self.reconcile_media_with_sync(root, intent, File::sync_all)
    }

    fn reconcile_media_with_sync(
        &self,
        root: &Directory<'_>,
        intent: &Intent,
        sync: impl Fn(&File) -> io::Result<()>,
    ) -> Result<()> {
        let snapshot = self.journal.project()?;
        let current = snapshot
            .recovery_editions()
            .find(|(key, _)| *key == intent.key)
            .map(|(_, edition)| fingerprint(edition))
            .transpose()?;
        let committed = current.as_ref() == Some(&intent.after);
        if !committed && current != intent.before {
            return Err(
                "An edition changed during Library recovery. Resolve the Commonplace filing conflict."
                    .into(),
            );
        }
        if committed {
            for step in &intent.moves {
                move_file(root, step, true)?;
            }
            for link in &intent.links {
                require_inode(root, &link.path, &link.media, &link.inode)?;
            }
        } else {
            for step in intent.moves.iter().rev() {
                move_file(root, step, false)?;
            }
            for link in intent.links.iter().rev() {
                let referenced = snapshot.recovery_editions().any(|(_, edition)| {
                    filing(edition, &link.media) == Some(link.path.as_str())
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
                let retain_public = referenced
                    || (link.path != backup
                        && !intent.links.iter().any(|planned| planned.path == backup)
                        && name_holds(root, &backup, &link.inode)? == Some(true));
                rollback_link(root, link, retain_public)?;
            }
        }
        for path in intent
            .moves
            .iter()
            .flat_map(|step| [&step.before, &step.after])
            .chain(intent.links.iter().map(|link| &link.path))
        {
            let (folders, _) = path.rsplit_once('/').ok_or("Invalid stored media path")?;
            if let Some((folder, _)) = parent(root, path, false)? {
                sync(&folder.file)?;
            }
            for top in ["Books", "Audio"] {
                if folders.starts_with(&format!("{top}/"))
                    && let Some(dir) = optional_dir(root, top)?
                {
                    sync(&dir.file)?;
                }
            }
        }
        sync(&root.file)?;
        clear_intent(root)
    }
}

pub(super) fn rehydrate_unlinked_source(
    root: &Directory<'_>,
    source: &File,
    media: &Media,
) -> Result<File> {
    crate::library::epub::ensure_space(&root.file, media.size)?;
    let mut stage = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(root.fd_path())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut offset = 0u64;
    loop {
        let n = source.read_at(&mut buf, offset)?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        hasher.update(chunk);
        stage.write_all(chunk)?;
        offset = offset.saturating_add(n as u64);
        if offset > media.size {
            return Err(Directory::DIFFERS.into());
        }
    }
    let hash = format!("{:x}", hasher.finalize());
    if offset != media.size || hash != media.sha256 {
        return Err(Directory::DIFFERS.into());
    }
    stage.set_permissions(fs::Permissions::from_mode(0o444))?;
    stage.sync_all()?;
    Ok(File::open(
        Path::new("/proc/self/fd").join(stage.as_raw_fd().to_string()),
    )?)
}

fn link_entry(root: &Directory<'_>, link: &Link, source: Option<&File>) -> Result<()> {
    let owned_backup;
    let file = match source {
        Some(file) => file,
        None => {
            let stored = verify_path(root, &backup_path(&link.media.sha256), &link.media)?
                .ok_or("The file's backup link is missing")?;
            if Inode::of(&stored)? != link.inode {
                return Err("The file's backup link changed before filing".into());
            }
            owned_backup = stored;
            &owned_backup
        }
    };
    let (folder, name) = parent(root, &link.path, true)?.ok_or("Missing Library directory")?;
    folder.link(file, name)?;
    Ok(())
}

fn filing<'a>(edition: &'a Edition, media: &Media) -> Option<&'a str> {
    edition
        .bibliography
        .get(filing_field_for(media.kind))?
        .get(&media.sha256)?
        .as_str()
}

fn set_filing(edition: &mut Edition, media: &Media, path: &str) {
    let field = filing_field_for(media.kind);
    let map = edition
        .bibliography
        .entry(field)
        .or_insert_with(|| json!({}));
    if !map.is_object() {
        *map = json!({});
    }
    map[&media.sha256] = json!(path);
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

fn existing_readable(root: &Directory<'_>, file: &File, kind: MediaKind) -> Result<Option<String>> {
    let top = folder_for(kind);
    let Some(container) = optional_dir(root, top)? else {
        return Ok(None);
    };
    let inode = Inode::of(file)?;
    let mut found = None;
    for entry in fs::read_dir(container.fd_path())? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(author) = name.to_str().filter(|name| valid_component(name)) else {
            continue;
        };
        let folder = container.child(&name, false)?;
        for entry in fs::read_dir(folder.fd_path())? {
            let entry = entry?;
            if !entry.file_type()?.is_file() || entry.ino() != inode.number {
                continue;
            }
            let name = entry.file_name();
            let Some(name_text) = name.to_str().filter(|name| valid_component(name)) else {
                continue;
            };
            let matches_kind = match kind {
                MediaKind::Pdf => is_pdf(Path::new(name_text)),
                MediaKind::Audio => is_audio(Path::new(name_text)),
                MediaKind::Epub => crate::library::epub::is_epub(Path::new(name_text)),
            };
            if !matches_kind {
                continue;
            }
            let candidate = folder.open_file(&name)?;
            if Inode::of(&candidate)? == inode {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(format!("{top}/{author}/{name_text}"));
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
        return Err("Invalid stored media path".into());
    };
    if !valid_component(name) {
        return Err("Invalid stored media name".into());
    }
    let parts: Vec<_> = folders.split('/').collect();
    if !matches!(parts.as_slice(), ["files"] | ["Books", _] | ["Audio", _])
        || !parts.iter().all(|part| valid_component(part))
    {
        return Err("Invalid stored media folder".into());
    }
    if parts[0] == "files"
        && (name.len() != 64 || !name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return Err("Invalid media fingerprint path".into());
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

fn is_legacy_filing_candidate(edition: &Edition, media: &Media) -> bool {
    media.kind != MediaKind::Epub
        && filing(edition, media).is_none()
        && media.size <= max_bytes_for(media.kind)
}

// A verified descriptor remains usable if the Library is read-only.
// Limit this exception to repairs on open, never explicit restore or import.
fn try_repair_link(root: &Directory<'_>, path: &str, verified: &File) -> Result<bool> {
    let repair = || -> Result<()> {
        let (folder, name) = parent(root, path, true)?.ok_or("Missing Library media folder")?;
        folder.link(verified, name)?;
        Ok(())
    };
    match repair() {
        Ok(()) => Ok(true),
        Err(e)
            if e.downcast_ref::<io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
                )
            }) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

fn open_existing(root: &Directory<'_>, path: &str) -> Result<Option<File>> {
    let Some((folder, name)) = parent(root, path, false)? else {
        return Ok(None);
    };
    match folder.open_file(OsStr::new(name)) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn verify_same_inode_or_path(
    root: &Directory<'_>,
    path: &str,
    media: &Media,
    verified: &File,
) -> Result<Option<File>> {
    let Some(file) = open_existing(root, path)? else {
        return Ok(None);
    };
    if Inode::of(&file)? == Inode::of(verified)? {
        return Ok(Some(file));
    }
    verify_path(root, path, media)
}

fn verify_path(root: &Directory<'_>, path: &str, media: &Media) -> Result<Option<File>> {
    verify_path_until(root, path, media, || false)
}

#[cfg(test)]
std::thread_local! {
    static VERIFY_HASH_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn record_verify_hash() {
    VERIFY_HASH_COUNT.with(|count| count.set(count.get() + 1));
}

#[cfg(test)]
fn reset_verify_hashes() {
    VERIFY_HASH_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
fn verify_hash_count() -> usize {
    VERIFY_HASH_COUNT.with(std::cell::Cell::get)
}

fn verify_path_until(
    root: &Directory<'_>,
    path: &str,
    media: &Media,
    cancelled: impl Fn() -> bool,
) -> Result<Option<File>> {
    let Some((folder, name)) = parent(root, path, false)? else {
        return Ok(None);
    };
    match folder.verify_with_limit_until(name, media, max_bytes_for(media.kind), cancelled) {
        Ok(file) => {
            #[cfg(test)]
            record_verify_hash();
            Ok(Some(file))
        }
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
    let Some(file) = verify_path(root, path, media)? else {
        return Ok(false);
    };
    if Inode::of(&file)? != *inode {
        return Err(OCCUPIED.into());
    }
    Ok(true)
}

fn rollback_link(root: &Directory<'_>, link: &Link, retain_public: bool) -> Result<()> {
    let Some((folder, name)) = parent(root, &link.path, false)? else {
        return Ok(());
    };
    let private = media_detach(name, &link.inode);
    let settle = || settle_media_detach(root, &folder, &private, name, &link.inode, &link.media);
    // Finish an interrupted detach even when the public name is gone.
    settle()?;
    if retain_public {
        return Ok(());
    }
    if let Some(_held) = held_file(root, &link.path, &link.media, &link.inode)? {
        #[cfg(test)]
        run_test_hook(&BEFORE_LINK_DETACH);
        match folder.rename_unsynced(name, &folder, &private) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            result => result?,
        }
        settle()?;
    }
    Ok(())
}

fn held_file(
    root: &Directory<'_>,
    path: &str,
    media: &Media,
    inode: &Inode,
) -> Result<Option<File>> {
    if name_holds(root, path, inode)? != Some(true) {
        return Ok(None);
    }
    match verify_path(root, path, media) {
        Ok(Some(file)) if Inode::of(&file)? == *inode => Ok(Some(file)),
        Ok(_) => Ok(None),
        Err(error) if is_unrelated(error.as_ref()) => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_unrelated(error: &(dyn std::error::Error + Send + Sync)) -> bool {
    let text = error.to_string();
    text == OCCUPIED || text == Directory::DIFFERS
}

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
            let (folder, name) =
                parent(root, &path, false)?.ok_or("Missing Library files folder")?;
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
    static AFTER_PRIVATE_RENAME: TestHook = const { std::cell::RefCell::new(None) };
    static BEFORE_FINAL_DETACH: TestHook = const { std::cell::RefCell::new(None) };
    static BEFORE_LINK_DETACH: TestHook = const { std::cell::RefCell::new(None) };
    static BEFORE_BACKUP_SWAP: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static FAIL_SYNC_AFTER_SWAP: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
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
        return Err("A published Library file went missing during recovery".into());
    }
    Ok(())
}

fn move_file(root: &Directory<'_>, step: &Move, forward: bool) -> Result<()> {
    let (from, to) = if forward {
        (&step.before, &step.after)
    } else {
        (&step.after, &step.before)
    };
    let source = held_file(root, from, &step.media, &step.inode)?;
    // With a verified descriptor in hand only the directory entries need
    // checking. Without it, replay must verify the contents at the target.
    let at_target = if source.is_some() {
        match name_holds(root, to, &step.inode)? {
            Some(false) if !forward => {
                let (folder, name) = parent(root, to, false)?.ok_or("Missing Library folder")?;
                keep_replacement(root, &folder, name, &step.media.sha256)?;
                false
            }
            Some(false) => return Err(OCCUPIED.into()),
            other => other.unwrap_or(false),
        }
    } else {
        matches_inode(root, to, &step.media, &step.inode)?
    };
    if !at_target {
        let file = source.as_ref().ok_or(OCCUPIED)?;
        let (destination, after) = parent(root, to, true)?.ok_or("Missing Library folder")?;
        destination.link(file, after)?;
        if name_holds(root, to, &step.inode)? != Some(true) {
            return Err(OCCUPIED.into());
        }
    }
    for path in [from, to] {
        if let Some((folder, name)) = parent(root, path, false)? {
            let private = media_detach(name, &step.inode);
            settle_media_detach(root, &folder, &private, name, &step.inode, &step.media)?;
            // If the target already existed we cannot prove the other
            // public name belongs to this move. Only clean private detaches.
            if !at_target && path == from && name_holds(root, from, &step.inode)? == Some(true) {
                folder.rename_unsynced(name, &folder, &private)?;
                settle_media_detach(root, &folder, &private, name, &step.inode, &step.media)?;
            }
        }
    }
    Ok(())
}

fn media_detach(name: &str, inode: &Inode) -> String {
    format!(
        ".wros-media-detach.{}.{}.{:x}",
        inode.device,
        inode.number,
        Sha256::digest(name.as_bytes())
    )
}

fn keep_replacement(
    root: &Directory<'_>,
    folder: &Directory<'_>,
    name: &str,
    hash: &str,
) -> Result<()> {
    let kept = root.child(OsStr::new(DAMAGED), true)?;
    for n in 0_u32.. {
        match folder.rename(name, &kept, &format!("{hash}.{n}")) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            result => return Ok(result?),
        }
    }
    unreachable!()
}

fn settle_media_detach(
    root: &Directory<'_>,
    folder: &Directory<'_>,
    private: &str,
    name: &str,
    inode: &Inode,
    media: &Media,
) -> Result<()> {
    clean_detach(
        folder,
        private,
        inode.device,
        inode.number,
        media,
        |entry, changed| {
            if !changed {
                match folder.rename_unsynced(entry, folder, name) {
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    result => return Ok(result?),
                }
            }
            keep_replacement(root, folder, entry, &media.sha256)
        },
    )?;
    Ok(())
}

// Each intent identifies one directory. Its single, fresh leaf is never
// used as a public or restore path. No recursive deletion or prefix scan.
fn finish_cleanup(folder: &Directory<'_>, stage: &Directory<'_>, slot: &str) -> io::Result<()> {
    stage.file.sync_all()?;
    folder.file.sync_all()?;
    let path = folder.fd_path().join(slot);
    let current = fs::symlink_metadata(&path)?;
    let owned = stage.file.metadata()?;
    if !current.is_dir() || current.dev() != owned.dev() || current.ino() != owned.ino() {
        return Err(io::Error::other("Library cleanup directory changed"));
    }
    fs::remove_dir(path)?;
    folder.file.sync_all()
}

fn recover_cleanup(
    folder: &Directory<'_>,
    private: &str,
    target: &str,
    preserve: &impl Fn(&str, bool) -> Result<()>,
) -> Result<()> {
    let slot = format!("{private}.cleanup");
    let stage = match folder.child(OsStr::new(&slot), false) {
        Ok(stage) => stage,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut entries = fs::read_dir(stage.fd_path())?;
    if let Some(entry) = entries.next().transpose()? {
        let leaf = entry.file_name().into_string().map_err(|_| OCCUPIED)?;
        if entries.next().is_some()
            || leaf.len() != 32
            || !leaf.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(OCCUPIED.into());
        }
        // Replay checks the contents again, never unlink a recovered name.
        match stage.rename_unsynced(&leaf, folder, target) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                preserve(target, true)?;
                stage.rename_unsynced(&leaf, folder, target)?;
            }
            result => result?,
        }
    }
    finish_cleanup(folder, &stage, &slot)?;
    Ok(())
}

pub(super) fn retire_detach(
    folder: &Directory<'_>,
    private: &str,
    device: u64,
    number: u64,
    require_other: bool,
) -> io::Result<bool> {
    let mut random = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let leaf = format!("{:032x}", u128::from_ne_bytes(random));
    let slot = format!("{private}.cleanup");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(folder.fd_path().join(&slot))?;
    let stage = folder.child(OsStr::new(&slot), false)?;
    folder.file.sync_all()?;
    let path = stage.fd_path().join(&leaf);
    folder.rename_unsynced(private, &stage, &leaf)?;
    #[cfg(test)]
    run_test_hook(&AFTER_PRIVATE_RENAME);
    // Linux lacks inode-conditional unlink. Only this fresh leaf in a
    // descriptor-pinned private directory is ever unlinked. A restore may
    // replace any predictable path without redirecting this operation.
    let moved = fs::symlink_metadata(&path)?;
    let ours = moved.is_file()
        && moved.dev() == device
        && moved.ino() == number
        && (!require_other || moved.nlink() > 1);
    if ours {
        fs::remove_file(path)?;
    } else {
        stage.rename_unsynced(&leaf, folder, private)?;
    }
    finish_cleanup(folder, &stage, &slot)?;
    Ok(ours)
}

// Old intents may already have an entry under the former .unlink name.
pub(super) fn clean_detach(
    folder: &Directory<'_>,
    private: &str,
    device: u64,
    number: u64,
    media: &Media,
    preserve: impl Fn(&str, bool) -> Result<()>,
) -> Result<()> {
    let final_name = format!("{private}.unlink");
    recover_cleanup(folder, private, &final_name, &preserve)?;
    match folder.rename_unsynced(&final_name, folder, private) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            preserve(&final_name, true)?;
            folder.file.sync_all()?;
        }
        Err(e) => return Err(e.into()),
    }
    let matches = |m: &fs::Metadata| m.is_file() && m.dev() == device && m.ino() == number;
    let meta = match fs::symlink_metadata(folder.fd_path().join(private)) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if !matches(&meta) {
        preserve(private, false)?;
    } else {
        let checked = if meta.nlink() == 1 {
            match folder
                .verify_with_limit_until(private, media, max_bytes_for(media.kind), || false)
            {
                Ok(file) => Some(file),
                Err(e) if is_unrelated(e.as_ref()) => None,
                Err(e) => return Err(e),
            }
        } else {
            Some(folder.open_file(OsStr::new(private))?)
        };
        #[cfg(test)]
        run_test_hook(&BEFORE_FINAL_DETACH);
        let verified = checked
            .as_ref()
            .map(File::metadata)
            .transpose()?
            .as_ref()
            .is_some_and(matches);
        if !verified || !retire_detach(folder, private, device, number, meta.nlink() > 1)? {
            preserve(private, true)?;
        }
    }
    folder.file.sync_all()?;
    Ok(())
}

fn fingerprint(edition: &Edition) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(edition)?)
    ))
}

fn write_intent(root: &Directory<'_>, intent: &Intent) -> Result<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(root.fd_path())?;
    let data = serde_json::to_vec(intent)?;
    if data.len() as u64 > MAX_INTENT {
        return Err("Too many Library paths changed in this edition".into());
    }
    temporary.write_all(&data)?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(root.fd_path().join(INTENT))?;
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
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::library::epub::{ensure_space_with_reserve, stage_local};
    use crate::library::filing::{stage_local_media, stage_local_media_with_space};
    use crate::library::import_media;

    use super::*;

    fn write_pdf(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("%PDF-1.7\n%{body}\n%%EOF\n")).unwrap();
        path
    }

    fn write_audio(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        path
    }

    fn write_epub(root: &Path, title: &str) -> PathBuf {
        let project = root.join(format!("draft-{title}"));
        let chapter = project.join("manuscript/01-Part/01-Chapter");
        fs::create_dir_all(&chapter).unwrap();
        fs::write(project.join("novel.toml"), format!("title = \"{title}\"")).unwrap();
        fs::write(chapter.join("01-Scene.md"), format!("Body of {title}.")).unwrap();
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

    fn edition_with_author(title: &str, family: &str, year: i64) -> Edition {
        Edition::new(
            json!({
                "id": "source",
                "type": "book",
                "title": title,
                "author": [{ "family": family, "given": "Mira" }],
                "issued": { "date-parts": [[year]] }
            })
            .as_object()
            .unwrap()
            .clone(),
            0,
        )
    }

    fn edition_unknown_author(title: &str) -> Edition {
        Edition::new(
            json!({
                "id": "source",
                "type": "book",
                "title": title,
            })
            .as_object()
            .unwrap()
            .clone(),
            0,
        )
    }

    fn stage(library: &Path, path: &Path) -> StagedMedia {
        stage_local_media(
            library,
            path.parent().unwrap(),
            path,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap()
    }

    fn saved(outcome: MediaImport) -> (EditionKey, Media, bool) {
        match outcome {
            MediaImport::Saved {
                key,
                media,
                already_attached,
            } => (key, media, already_attached),
            MediaImport::Duplicate { .. } => panic!("expected saved media"),
        }
    }

    #[test]
    fn interrupted_epub_filing_allows_independent_pdf_reads_and_link_repairs() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let mut brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "independent");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let marker = library.join(".wros-epub-publication-v1");
        fs::write(&marker, b"interrupted").unwrap();
        let hash = &media.sha256;
        assert_eq!(brain.ensure_media_available(key, hash).unwrap(), None);
        let backup = library.join(backup_path(hash));
        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        fs::remove_file(&readable).unwrap();
        assert!(brain.ensure_media_available(key, hash).unwrap().is_none());
        let file = brain.open_filed_media(key, hash, || false).unwrap();
        assert_eq!(
            file.metadata().unwrap().ino(),
            fs::metadata(&backup).unwrap().ino()
        );
        assert!(readable.exists());
        fs::remove_file(&backup).unwrap();
        brain.restore_media(key, hash, None).unwrap();
        assert!(backup.exists());
        fs::remove_file(&backup).unwrap();
        assert!(brain.prepare_media_read(key, hash).unwrap().0.is_none());
        assert!(backup.exists());
        fs::remove_file(&backup).unwrap();
        let files = library.join("files");
        fs::set_permissions(&files, fs::Permissions::from_mode(0o500)).unwrap();
        let (notice, source) = brain.prepare_media_read(key, hash).unwrap();
        fs::set_permissions(&files, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(notice.unwrap().contains("write access"));
        let mut source = source.unwrap();
        fs::remove_file(&readable).unwrap();
        fs::write(&readable, vec![b'x'; media.size as usize]).unwrap();
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, fs::read(pdf).unwrap());
        assert!(brain.prepare_media_read(key, hash).is_err());
        assert!(!backup.exists());
        assert_eq!(fs::read(marker).unwrap(), b"interrupted");
    }

    #[test]
    fn verified_pdf_opens_when_either_link_or_its_parent_cannot_be_created() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let mut brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "read only");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let backup = library.join(backup_path(&media.sha256));
        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        for (missing, good) in [(&readable, &backup), (&backup, &readable)] {
            fs::remove_file(missing).unwrap();
            for remove_folder in [false, true] {
                let folder = missing.parent().unwrap();
                let protected = if remove_folder {
                    fs::remove_dir(folder).unwrap();
                    folder.parent().unwrap()
                } else {
                    folder
                };
                let permissions = fs::metadata(protected).unwrap().permissions();
                fs::set_permissions(protected, fs::Permissions::from_mode(0o500)).unwrap();
                let (notice, source) = brain.prepare_media_read(key, &media.sha256).unwrap();
                let expected = fs::metadata(good).unwrap().ino();
                assert_eq!(source.unwrap().metadata().unwrap().ino(), expected);
                assert!(notice.unwrap().contains("write access"));
                if missing == &readable {
                    let file = brain
                        .open_filed_media(key, &media.sha256, || false)
                        .unwrap();
                    assert_eq!(file.metadata().unwrap().ino(), expected);
                }
                assert!(!missing.exists());
                fs::set_permissions(protected, permissions).unwrap();
            }
            assert!(
                brain
                    .ensure_media_available(key, &media.sha256)
                    .unwrap()
                    .is_none()
            );
            assert!(missing.exists());
        }
    }

    #[test]
    fn media_rollback_settles_private_slots_while_retaining_a_restored_public_link() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let mut brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "restore");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let root = Directory::open(&library).unwrap();
        let backup = library.join(backup_path(&media.sha256));
        let inode = Inode::of(&File::open(&backup).unwrap()).unwrap();
        let public = library.join("Books/Rao_Mira/Restored.pdf");
        fs::hard_link(&backup, &public).unwrap();
        let private = media_detach("Restored.pdf", &inode);
        let intent = Intent {
            key,
            before: Some(fingerprint(&brain.edition(key).unwrap().unwrap()).unwrap()),
            after: "not committed".into(),
            links: vec![Link {
                media,
                path: "Books/Rao_Mira/Restored.pdf".into(),
                inode,
            }],
            moves: Vec::new(),
        };
        let stage = public.with_file_name(format!("{private}.cleanup"));
        fs::create_dir(&stage).unwrap();
        fs::hard_link(&backup, stage.join("0123456789abcdef0123456789abcdef")).unwrap();
        write_intent(&root, &intent).unwrap();
        brain.reconcile_media(&root, &intent).unwrap();
        assert!(!stage.exists() && public.exists());
        assert_eq!(fs::metadata(&backup).unwrap().nlink(), 3);

        for slot in [private.clone(), format!("{private}.unlink")] {
            let path = public.with_file_name(slot);
            fs::hard_link(&backup, &path).unwrap();
            write_intent(&root, &intent).unwrap();
            brain.reconcile_media(&root, &intent).unwrap();
            assert!(!path.exists() && !library.join(INTENT).exists());
            assert_eq!(
                fs::metadata(&public).unwrap().ino(),
                fs::metadata(&backup).unwrap().ino()
            );
        }
    }

    #[test]
    fn media_move_replays_both_links_and_preserves_a_late_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let _brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "scan.pdf", "sample");
        let staged = stage(&library, &pdf);
        let root = Directory::open(&library).unwrap();
        let step = Move {
            before: "Books/Rao/Old.pdf".into(),
            after: "Books/Rao/New.pdf".into(),
            media: staged.media().clone(),
            inode: Inode::of(&staged.file).unwrap(),
        };
        let (folder, name) = parent(&root, &step.before, true).unwrap().unwrap();
        folder.link(&staged.file, name).unwrap();
        folder.link(&staged.file, "New.pdf").unwrap();
        move_file(&root, &step, false).unwrap();
        require_inode(&root, &step.after, &step.media, &step.inode).unwrap();
        require_inode(&root, &step.before, &step.media, &step.inode).unwrap();
        move_file(&root, &step, true).unwrap();
        require_inode(&root, &step.before, &step.media, &step.inode).unwrap();
        fs::remove_file(library.join(&step.after)).unwrap();
        move_file(&root, &step, true).unwrap();
        fs::write(library.join(&step.before), b"outside").unwrap();
        move_file(&root, &step, true).unwrap();
        assert_eq!(fs::read(library.join(&step.before)).unwrap(), b"outside");
        move_file(&root, &step, false).unwrap();
        require_inode(&root, &step.before, &step.media, &step.inode).unwrap();
        let kept = library.join(DAMAGED);
        move_file(&root, &step, true).unwrap();
        std::os::unix::fs::symlink("missing", library.join(&step.before)).unwrap();
        move_file(&root, &step, false).unwrap();
        require_inode(&root, &step.before, &step.media, &step.inode).unwrap();
        assert!(!library.join(&step.after).try_exists().unwrap());
        assert_eq!(
            fs::read_link(kept.join(format!("{}.1", step.media.sha256))).unwrap(),
            Path::new("missing")
        );
        let aside = kept.join(format!("{}.0", step.media.sha256));
        assert_eq!(fs::read(&aside).unwrap(), b"outside");
        let private = kept.join(format!(".{}.replace.pending", step.media.sha256));
        fs::hard_link(&aside, &private).unwrap();
        verify_backup(&root, &step.media.sha256, &step.media, None).unwrap();
        assert!(!private.exists());
        assert_eq!(fs::read(aside).unwrap(), b"outside");
    }

    #[test]
    fn files_pdf_and_audio_readably_with_compat_hard_links_and_renames_on_correction() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "scan0004.pdf", "estuary-pdf");
        let audio = write_audio(temp.path(), "recording-01.MP3", b"ID3\x03\x00estuary-audio");

        let staged_pdf = stage(&library, &pdf);
        let (key, pdf_media, already) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_unknown_author("scan0004")),
                    &staged_pdf,
                    false,
                )
                .unwrap(),
        );
        drop(staged_pdf);
        assert!(!already);
        assert_eq!(pdf_media.name, "scan0004.pdf");
        let initial_pdf = library.join("Books/Unknown_author/scan0004.pdf");
        let pdf_backup = library.join(backup_path(&pdf_media.sha256));
        assert_eq!(
            fs::metadata(&initial_pdf).unwrap().ino(),
            fs::metadata(&pdf_backup).unwrap().ino()
        );

        let staged_audio = stage(&library, &audio);
        let (_, audio_media, _) = saved(
            brain
                .import_media_staged(MediaDestination::Existing(key), &staged_audio, false)
                .unwrap(),
        );
        drop(staged_audio);
        assert_eq!(audio_media.name, "recording-01.MP3");
        let initial_audio = library.join("Audio/Unknown_author/scan0004.mp3");
        let audio_backup = library.join(backup_path(&audio_media.sha256));
        assert_eq!(
            fs::metadata(&initial_audio).unwrap().ino(),
            fs::metadata(&audio_backup).unwrap().ino()
        );

        let mut corrected = brain.edition(key).unwrap().unwrap();
        corrected
            .bibliography
            .insert("title".into(), json!("Along the Estuary"));
        corrected
            .bibliography
            .insert("author".into(), json!([{"family": "Rao", "given": "Mira"}]));
        let paths = brain.preview_edition_filing(key, &corrected).unwrap();
        assert_eq!(
            paths.proposed().collect::<Vec<_>>(),
            vec![
                "Books/Rao_Mira/Along_the_Estuary.pdf",
                "Audio/Rao_Mira/Along_the_Estuary.mp3",
            ]
        );
        brain.confirm_edition_filing(key, corrected, paths).unwrap();
        assert!(!initial_pdf.exists());
        assert!(!initial_audio.exists());
        let final_pdf = library.join("Books/Rao_Mira/Along_the_Estuary.pdf");
        let final_audio = library.join("Audio/Rao_Mira/Along_the_Estuary.mp3");
        assert_eq!(
            fs::metadata(&final_pdf).unwrap().ino(),
            fs::metadata(&pdf_backup).unwrap().ino()
        );
        assert_eq!(
            fs::metadata(&final_audio).unwrap().ino(),
            fs::metadata(&audio_backup).unwrap().ino()
        );

        let source_bib = brain.edition(key).unwrap().unwrap().source_bibliography();
        assert!(!source_bib.contains_key(EPUB_FILING_FIELD));
        assert!(!source_bib.contains_key(MEDIA_FILING_FIELD));
    }

    #[test]
    fn exact_duplicates_and_shared_ownership_follow_first_filing_edition() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "river.pdf", "shared-pdf-bytes");
        let staged = stage(&library, &pdf);
        let (first_key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("River", "Rao", 2020)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let (_, _, already) = saved(
            brain
                .import_media_staged(MediaDestination::Existing(first_key), &staged, false)
                .unwrap(),
        );
        assert!(already);

        let second_key = brain
            .create_work(
                Place::default(),
                edition_with_author("Companion", "Chen", 2021),
            )
            .unwrap();
        assert!(matches!(
            brain
                .import_media_staged(MediaDestination::Existing(second_key), &staged, false)
                .unwrap(),
            MediaImport::Duplicate { key, title } if key == first_key && title == "River"
        ));

        let (_, shared_media, already) = saved(
            brain
                .import_media_staged(MediaDestination::Existing(second_key), &staged, true)
                .unwrap(),
        );
        drop(staged);
        assert!(!already);
        assert_eq!(shared_media.sha256, media.sha256);

        let mut second_edit = brain.edition(second_key).unwrap().unwrap();
        second_edit
            .bibliography
            .insert("title".into(), json!("Second Renamed"));
        let second_paths = brain
            .preview_edition_filing(second_key, &second_edit)
            .unwrap();
        assert!(second_paths.is_empty());
        brain
            .confirm_edition_filing(second_key, second_edit, second_paths)
            .unwrap();
        assert!(library.join("Books/Rao_Mira/River.pdf").is_file());

        let mut first_edit = brain.edition(first_key).unwrap().unwrap();
        first_edit
            .bibliography
            .insert("title".into(), json!("Estuary"));
        let first_paths = brain
            .preview_edition_filing(first_key, &first_edit)
            .unwrap();
        assert_eq!(
            first_paths.proposed().collect::<Vec<_>>(),
            vec!["Books/Rao_Mira/Estuary.pdf"]
        );
        brain
            .confirm_edition_filing(first_key, first_edit, first_paths)
            .unwrap();
        assert!(!library.join("Books/Rao_Mira/River.pdf").exists());
        assert_eq!(
            brain.media_attachments(second_key).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Rao_Mira/Estuary.pdf")
        );
        let mut opened = brain
            .open_filed_media(second_key, &media.sha256, || false)
            .unwrap();
        let mut bytes = Vec::new();
        opened.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, fs::read(&pdf).unwrap());
    }

    #[test]
    fn unicode_and_case_collisions_preserve_existing_targets_and_ids() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let book_dir = library.join("Books/Rao_Mira");
        fs::create_dir_all(&book_dir).unwrap();
        fs::write(book_dir.join("CAFE\u{0301}.PDF"), b"unrelated-nfd").unwrap();
        fs::write(book_dir.join("STRASSE.pdf"), b"unrelated-strasse").unwrap();

        let audio_dir = library.join("Audio/Rao_Mira");
        fs::create_dir_all(&audio_dir).unwrap();
        fs::write(audio_dir.join("ALONG_THE_ESTUARY.FLAC"), b"unrelated-audio").unwrap();

        let pdf_cafe = write_pdf(temp.path(), "cafe.pdf", "cafe-content");
        let staged = stage(&library, &pdf_cafe);
        let (key_cafe, media_cafe, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Café", "Rao", 2019)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        assert_eq!(
            brain.media_attachments(key_cafe).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Rao_Mira/Café_2019.pdf")
        );
        assert_eq!(
            fs::read(book_dir.join("CAFE\u{0301}.PDF")).unwrap(),
            b"unrelated-nfd"
        );

        let pdf_strasse = write_pdf(temp.path(), "strasse.pdf", "strasse-content");
        let staged = stage(&library, &pdf_strasse);
        let (key_strasse, _, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Straße", "Rao", 2022)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        assert_eq!(
            brain.media_attachments(key_strasse).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Rao_Mira/Straße_2022.pdf")
        );
        assert_eq!(
            fs::read(book_dir.join("STRASSE.pdf")).unwrap(),
            b"unrelated-strasse"
        );

        let audio = write_audio(temp.path(), "estuary.flac", b"fLaC-real-audio");
        let staged = stage(&library, &audio);
        let (key_audio, _, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Along the Estuary", "Rao", 2023)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        assert_eq!(
            brain.media_attachments(key_audio).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Audio/Rao_Mira/Along_the_Estuary_2023.flac")
        );
        assert_eq!(
            fs::read(audio_dir.join("ALONG_THE_ESTUARY.FLAC")).unwrap(),
            b"unrelated-audio"
        );

        let mut rename = brain.edition(key_cafe).unwrap().unwrap();
        rename.bibliography.insert("title".into(), json!("Harbor"));
        let stale = brain.preview_edition_filing(key_cafe, &rename).unwrap();
        assert_eq!(
            stale.proposed().collect::<Vec<_>>(),
            vec!["Books/Rao_Mira/Harbor.pdf"]
        );
        fs::write(book_dir.join("Harbor.pdf"), b"new-occupant").unwrap();
        assert!(
            brain
                .confirm_edition_filing(key_cafe, rename, stale)
                .is_err()
        );
        assert_eq!(
            fs::read(book_dir.join("Harbor.pdf")).unwrap(),
            b"new-occupant"
        );
        assert_eq!(
            brain.media_attachments(key_cafe).unwrap()[0].media.sha256,
            media_cafe.sha256
        );
        assert!(library.join("Books/Rao_Mira/Café_2019.pdf").is_file());
    }

    #[test]
    fn legacy_attachments_open_by_hash_and_file_readably_on_correction_or_reimport() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "legacy.pdf", "legacy-pdf-bytes");
        let audio = write_audio(temp.path(), "legacy.ogg", b"OggS-legacy-audio");

        let key1 = brain
            .create_work(
                Place::default(),
                edition_with_author("Legacy Book", "Rao", 2018),
            )
            .unwrap();
        let legacy_pdf = import_media(&library, &pdf).unwrap();
        brain.record_media(key1, legacy_pdf.clone()).unwrap();

        assert_eq!(brain.media_attachments(key1).unwrap()[0].filed_path, None);
        let mut opened = brain
            .open_filed_media(key1, &legacy_pdf.sha256, || false)
            .unwrap();
        let mut buf = Vec::new();
        opened.read_to_end(&mut buf).unwrap();
        assert_eq!(buf, fs::read(&pdf).unwrap());

        let mut note_edit = brain.edition(key1).unwrap().unwrap();
        note_edit.label = "First printing".into();
        brain.save_edition(key1, note_edit).unwrap();
        assert_eq!(brain.media_attachments(key1).unwrap()[0].filed_path, None);

        let mut corrected = brain.edition(key1).unwrap().unwrap();
        corrected
            .bibliography
            .insert("title".into(), json!("Legacy Filed"));
        let preview = brain.preview_edition_filing(key1, &corrected).unwrap();
        assert_eq!(
            preview.proposed().collect::<Vec<_>>(),
            vec!["Books/Rao_Mira/Legacy_Filed.pdf"]
        );
        brain
            .confirm_edition_filing(key1, corrected, preview)
            .unwrap();
        let filed = library.join("Books/Rao_Mira/Legacy_Filed.pdf");
        let backup = library.join(backup_path(&legacy_pdf.sha256));
        assert_eq!(
            fs::metadata(&filed).unwrap().ino(),
            fs::metadata(&backup).unwrap().ino()
        );
        assert_eq!(
            brain.media_attachments(key1).unwrap()[0]
                .filed_path
                .as_deref(),
            Some("Books/Rao_Mira/Legacy_Filed.pdf")
        );

        let key2 = brain
            .create_work(
                Place::default(),
                edition_with_author("Legacy Talk", "Chen", 2019),
            )
            .unwrap();
        let legacy_audio = import_media(&library, &audio).unwrap();
        brain.record_media(key2, legacy_audio.clone()).unwrap();
        let staged_audio = stage(&library, &audio);
        let (re_key, re_media, already) = saved(
            brain
                .import_media_staged(MediaDestination::Existing(key2), &staged_audio, false)
                .unwrap(),
        );
        drop(staged_audio);
        assert_eq!(re_key, key2);
        assert_eq!(re_media.sha256, legacy_audio.sha256);
        assert!(already);
        assert_eq!(brain.edition(key2).unwrap().unwrap().files.len(), 1);
        assert_eq!(
            fs::metadata(library.join("Audio/Chen_Mira/Legacy_Talk.ogg"))
                .unwrap()
                .ino(),
            fs::metadata(library.join(backup_path(&legacy_audio.sha256)))
                .unwrap()
                .ino()
        );
    }

    #[test]
    fn cr262_arch_an_epub_edit_settles_a_pending_pdf_publication_first() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let epub = write_epub(temp.path(), "Pending");
        let pdf = write_pdf(temp.path(), "pending.pdf", "pending-pdf");
        let staged_epub = stage_local(
            &library,
            epub.parent().unwrap(),
            &epub,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let key = match brain
            .import_epub(
                EpubDestination::New(edition_with_author("Pending", "Rao", 2024)),
                &staged_epub,
                false,
            )
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            EpubImport::Duplicate { .. } => panic!("unexpected duplicate"),
        };
        drop(staged_epub);

        // The PDF attach commits, but its recovery record is left behind.
        let staged_pdf = stage(&library, &pdf);
        let media = staged_pdf.media().clone();
        assert!(
            brain
                .import_media_staged_inner(
                    MediaDestination::Existing(key),
                    &staged_pdf,
                    false,
                    Some(PublishCheckpoint::Journal),
                )
                .is_err()
        );
        drop(staged_pdf);
        assert!(library.join(INTENT).is_file());

        // An EPUB-only edit of the same edition settles that record first.
        let mut renamed = brain.edition(key).unwrap().unwrap();
        renamed
            .bibliography
            .insert("title".into(), json!("Settled"));
        let paths = brain.preview_epub_edition(key, &renamed).unwrap();
        brain.confirm_epub_edition(key, renamed, paths).unwrap();
        assert!(!library.join(INTENT).exists());
        drop(brain);

        let mut reopened = PagedBrain::open_library(&library, &cache).unwrap();
        assert_eq!(
            reopened
                .edition_with_media(&media.sha256, MediaKind::Pdf)
                .unwrap(),
            Some(key)
        );
        assert!(library.join("Books/Rao_Mira/Pending.pdf").is_file());
    }

    #[test]
    fn mixed_edition_renames_epub_pdf_and_audio_in_one_transaction() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let epub = write_epub(temp.path(), "Mixed");
        let pdf = write_pdf(temp.path(), "mixed.pdf", "mixed-pdf");
        let audio = write_audio(temp.path(), "mixed.m4b", b"ftypM4B-mixed-audio");

        let staged_epub = stage_local(
            &library,
            epub.parent().unwrap(),
            &epub,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let key = match brain
            .import_epub(
                EpubDestination::New(edition_with_author("Mixed", "Rao", 2024)),
                &staged_epub,
                false,
            )
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            EpubImport::Duplicate { .. } => panic!("unexpected duplicate"),
        };
        drop(staged_epub);

        let staged_pdf = stage(&library, &pdf);
        brain
            .import_media_staged(MediaDestination::Existing(key), &staged_pdf, false)
            .unwrap();
        drop(staged_pdf);

        let staged_audio = stage(&library, &audio);
        brain
            .import_media_staged(MediaDestination::Existing(key), &staged_audio, false)
            .unwrap();
        drop(staged_audio);

        let mut renamed = brain.edition(key).unwrap().unwrap();
        renamed
            .bibliography
            .insert("title".into(), json!("Combined"));
        let paths = brain.preview_edition_filing(key, &renamed).unwrap();
        assert_eq!(
            paths.proposed().collect::<Vec<_>>(),
            vec![
                "Books/Rao_Mira/Combined.epub",
                "Books/Rao_Mira/Combined.pdf",
                "Audio/Rao_Mira/Combined.m4b",
            ]
        );
        brain.confirm_edition_filing(key, renamed, paths).unwrap();
        assert!(library.join("Books/Rao_Mira/Combined.epub").is_file());
        assert!(library.join("Books/Rao_Mira/Combined.pdf").is_file());
        assert!(library.join("Audio/Rao_Mira/Combined.m4b").is_file());
        assert!(!library.join("Books/Rao_Mira/Mixed.epub").exists());
        assert!(!library.join("Books/Rao_Mira/Mixed.pdf").exists());
        assert!(!library.join("Audio/Rao_Mira/Mixed.m4b").exists());
    }

    #[test]
    fn injected_stops_at_every_import_and_rename_checkpoint_recover_on_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let pdf = write_pdf(temp.path(), "checkpoint.pdf", "checkpoint-pdf-bytes");

        for (idx, checkpoint) in [
            PublishCheckpoint::Intent,
            PublishCheckpoint::Link(0),
            PublishCheckpoint::Link(1),
            PublishCheckpoint::Journal,
        ]
        .into_iter()
        .enumerate()
        {
            let library = temp.path().join(format!("imp-lib-{idx}"));
            let cache = temp.path().join(format!("imp-cache-{idx}"));
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let staged = stage(&library, &pdf);
            let media = staged.media().clone();
            let result = brain.import_media_staged_inner(
                MediaDestination::New(edition_with_author("Checkpoint", "Rao", 2025)),
                &staged,
                false,
                Some(checkpoint),
            );
            assert!(result.is_err());
            assert!(library.join(INTENT).is_file());
            drop(staged);
            drop(brain);

            let mut reopened = PagedBrain::open_library(&library, &cache).unwrap();
            let committed = checkpoint == PublishCheckpoint::Journal;
            assert!(!library.join(INTENT).exists());
            assert_eq!(
                library.join("Books/Rao_Mira/Checkpoint.pdf").exists(),
                committed
            );
            assert_eq!(library.join(backup_path(&media.sha256)).exists(), committed);
            assert_eq!(
                reopened
                    .edition_with_media(&media.sha256, MediaKind::Pdf)
                    .unwrap()
                    .is_some(),
                committed
            );
        }

        for (idx, checkpoint) in [
            PublishCheckpoint::Intent,
            PublishCheckpoint::Move(0),
            PublishCheckpoint::Journal,
        ]
        .into_iter()
        .enumerate()
        {
            let library = temp.path().join(format!("ren-lib-{idx}"));
            let cache = temp.path().join(format!("ren-cache-{idx}"));
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let staged = stage(&library, &pdf);
            let (key, media, _) = saved(
                brain
                    .import_media_staged(
                        MediaDestination::New(edition_with_author("Before", "Rao", 2025)),
                        &staged,
                        false,
                    )
                    .unwrap(),
            );
            drop(staged);

            let current = brain.edition(key).unwrap().unwrap();
            let mut updated = current.clone();
            updated.bibliography.insert("title".into(), json!("After"));
            let paths = brain.preview_edition_filing(key, &updated).unwrap();
            set_filing(&mut updated, &media, &paths.moves[0].after);
            let intent = Intent {
                key,
                before: Some(fingerprint(&current).unwrap()),
                after: fingerprint(&updated).unwrap(),
                links: Vec::new(),
                moves: paths.moves,
            };
            let edit = brain
                .local_edit(Change::PutEdition {
                    key,
                    edition: updated.clone(),
                })
                .unwrap();
            let root = Directory::open(&library).unwrap();
            assert!(
                brain
                    .publish_media_stop_at(&root, intent, edit, None, checkpoint)
                    .is_err()
            );
            assert!(library.join(INTENT).is_file());
            drop(brain);

            let mut reopened = PagedBrain::open_library(&library, &cache).unwrap();
            let committed = checkpoint == PublishCheckpoint::Journal;
            assert!(!library.join(INTENT).exists());
            assert_eq!(
                library.join("Books/Rao_Mira/Before.pdf").exists(),
                !committed
            );
            assert_eq!(library.join("Books/Rao_Mira/After.pdf").exists(), committed);
            assert_eq!(
                reopened.edition(key).unwrap().unwrap().title(),
                if committed { "After" } else { "Before" }
            );
        }
    }

    /// The record as RC36 writes it, byte for byte, and what finishing it does. RC36 can leave
    /// one behind for a later version to finish.
    #[test]
    fn an_interrupted_rc36_move_is_finished_on_open() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let file = write_pdf(temp.path(), "source.pdf", "moved");
        let staged = stage(&library, &file);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Before", "Rao", 2025)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        let current = brain.edition(key).unwrap().unwrap();
        let mut updated = current.clone();
        updated.bibliography.insert("title".into(), json!("After"));
        let FilingPaths { moves, .. } = brain.preview_edition_filing(key, &updated).unwrap();
        set_filing(&mut updated, &media, &moves[0].after);
        let old = library.join("Books/Rao_Mira/Before.pdf");
        let new = library.join("Books/Rao_Mira/After.pdf");
        let bytes = fs::read(&old).unwrap();
        let entry = fs::metadata(&old).unwrap();
        let OpId { clock, device } = key.edition;
        let record = format!(
            concat!(
                r#"{{"key":{{"work":{{"Note":{{"clock":{clock},"device":{device}}}}},"#,
                r#""edition":{{"clock":{clock},"device":{device}}}}},"#,
                r#""before":"{before}","after":"{after}","links":[],"moves":[{{"#,
                r#""media":{{"sha256":"{hash}","size":{size},"name":"{name}","kind":"Pdf"}},"#,
                r#""before":"Books/Rao_Mira/Before.pdf","after":"Books/Rao_Mira/After.pdf","#,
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
        let marker = library.join(".wros-media-publication-v1");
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
    fn staging_enforces_low_disk_changed_inputs_cancel_type_and_lock() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let _brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "sample.pdf", "staging-checks");

        let low_disk = stage_local_media_with_space(
            &library,
            temp.path(),
            &pdf,
            &AtomicBool::new(false),
            |_, _| {},
            |file, additional| ensure_space_with_reserve(file, additional, u64::MAX / 2),
        );
        assert!(low_disk.unwrap_err().to_string().contains("512 MiB"));

        let cancel = AtomicBool::new(false);
        let cancelled = stage_local_media(&library, temp.path(), &pdf, &cancel, |_, _| {
            cancel.store(true, Ordering::Relaxed)
        });
        assert!(cancelled.unwrap_err().to_string().contains("cancelled"));

        let mut modified_once = false;
        let changed = stage_local_media(
            &library,
            temp.path(),
            &pdf,
            &AtomicBool::new(false),
            |_, _| {
                if !modified_once {
                    modified_once = true;
                    fs::write(&pdf, b"%PDF-1.7\n%mutated-during-copy\n%%EOF\n").unwrap();
                }
            },
        );
        assert!(changed.unwrap_err().to_string().contains("changed"));

        let txt = temp.path().join("notes.txt");
        fs::write(&txt, b"plain text").unwrap();
        assert!(
            stage_local_media(
                &library,
                temp.path(),
                &txt,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
        let fake_pdf = temp.path().join("fake.pdf");
        fs::write(&fake_pdf, b"not actually a pdf").unwrap();
        assert!(
            stage_local_media(
                &library,
                temp.path(),
                &fake_pdf,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .unwrap_err()
            .to_string()
            .contains("PDF")
        );
        let link = temp.path().join("sym.pdf");
        std::os::unix::fs::symlink(&pdf, &link).unwrap();
        assert!(
            stage_local_media(
                &library,
                temp.path(),
                &link,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );

        let held = stage(&library, &pdf);
        assert!(
            stage_local_media(
                &library,
                temp.path(),
                &pdf,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
        drop(held);
    }

    #[test]
    fn snapshot_restore_retains_compat_links_and_repairs_damaged_or_missing_copies() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "archive.pdf", "snapshot-pdf-bytes");
        let audio = write_audio(temp.path(), "archive.wav", b"RIFF-snapshot-audio");

        let staged_pdf = stage(&library, &pdf);
        let (key, pdf_media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged_pdf,
                    false,
                )
                .unwrap(),
        );
        drop(staged_pdf);

        let staged_audio = stage(&library, &audio);
        let (_, audio_media, _) = saved(
            brain
                .import_media_staged(MediaDestination::Existing(key), &staged_audio, false)
                .unwrap(),
        );
        drop(staged_audio);
        drop(brain);

        let restored = temp.path().join("Restored");
        let restored_cache = temp.path().join("restored-cache");
        copy_dir_recursive(&library.join("store"), &restored.join("store")).unwrap();
        copy_dir_recursive(&library.join("files"), &restored.join("files")).unwrap();

        let mut brain = PagedBrain::open_library(&restored, &restored_cache).unwrap();
        assert!(!restored.join("Books/Rao_Mira/Archive.pdf").exists());
        assert!(!restored.join("Audio/Rao_Mira/Archive.wav").exists());

        brain
            .ensure_media_available(key, &pdf_media.sha256)
            .unwrap();
        let restored_pdf = restored.join("Books/Rao_Mira/Archive.pdf");
        let restored_pdf_backup = restored.join(backup_path(&pdf_media.sha256));
        assert_eq!(
            fs::metadata(&restored_pdf).unwrap().ino(),
            fs::metadata(&restored_pdf_backup).unwrap().ino()
        );

        let _ = brain
            .open_filed_media(key, &audio_media.sha256, || false)
            .unwrap();
        let restored_audio = restored.join("Audio/Rao_Mira/Archive.wav");
        let restored_audio_backup = restored.join(backup_path(&audio_media.sha256));
        assert_eq!(
            fs::metadata(&restored_audio).unwrap().ino(),
            fs::metadata(&restored_audio_backup).unwrap().ino()
        );

        fs::remove_file(&restored_pdf).unwrap();
        fs::remove_file(&restored_pdf_backup).unwrap();
        fs::write(&restored_pdf_backup, b"corrupted").unwrap();
        assert!(brain.restore_media(key, &pdf_media.sha256, None).is_err());
        let replacement = stage(&restored, &pdf);
        brain
            .restore_media(key, &pdf_media.sha256, Some(&replacement))
            .unwrap();
        drop(replacement);
        assert_eq!(
            fs::read(restored.join(format!("{DAMAGED}/{}.0", pdf_media.sha256))).unwrap(),
            b"corrupted"
        );
        assert_eq!(
            fs::metadata(&restored_pdf).unwrap().ino(),
            fs::metadata(&restored_pdf_backup).unwrap().ino()
        );
    }

    fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let target = dst.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_dir_recursive(&entry.path(), &target)?;
            } else {
                fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }

    #[test]
    fn intact_filed_pdf_does_not_hash_on_desk_thread_and_hashes_same_inode_once() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "Large.pdf", "intact filed pdf payload");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);

        // Intact filed PDF: both links share one inode, so desk-thread check must not hash.
        reset_verify_hashes();
        brain.ensure_media_available(key, &media.sha256).unwrap();
        assert_eq!(
            verify_hash_count(),
            0,
            "ensure_media_available should not hash an intact filed PDF on the desk thread"
        );

        // Background/cancellable open path still verifies the opened descriptor.
        let opened = crate::library::open_hashed_media(
            &library,
            &media,
            crate::library::filing::MAX_PDF_BYTES,
            || false,
        )
        .unwrap();
        assert_eq!(opened.metadata().unwrap().len(), media.size);

        // Previewing a rename of two links on the same inode hashes the inode once.
        let mut renamed = brain.edition(key).unwrap().unwrap();
        renamed
            .bibliography
            .insert("title".into(), json!("Archive Revised"));
        reset_verify_hashes();
        let preview = brain.preview_edition_filing(key, &renamed).unwrap();
        assert!(!preview.is_empty());
        assert_eq!(
            verify_hash_count(),
            1,
            "two names on the same inode should be hashed once"
        );

        // Missing readable link is repaired after verifying the backup once.
        let filed_path = library.join("Books/Rao_Mira/Archive.pdf");
        fs::remove_file(&filed_path).unwrap();
        reset_verify_hashes();
        brain.ensure_media_available(key, &media.sha256).unwrap();
        assert_eq!(
            verify_hash_count(),
            1,
            "repairing a missing readable link should verify the backup once"
        );
        assert!(filed_path.is_file());

        // Corrupted backup must be rejected before publishing a repair link.
        fs::remove_file(&filed_path).unwrap();
        let backup = library.join(backup_path(&media.sha256));
        fs::remove_file(&backup).unwrap();
        fs::write(&backup, b"corrupted bytes").unwrap();
        assert!(brain.ensure_media_available(key, &media.sha256).is_err());
        assert!(!filed_path.exists());
    }

    #[test]
    fn legacy_audio_over_limit_allows_publisher_edit_and_keeps_attachment() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let over_limit = crate::library::filing::MAX_AUDIO_BYTES + 1;
        let fake_hash = "a".repeat(64);
        fs::create_dir_all(library.join("files")).unwrap();
        let sparse = File::create(library.join(backup_path(&fake_hash))).unwrap();
        sparse.set_len(over_limit).unwrap();
        drop(sparse);

        let legacy_audio = Media {
            sha256: fake_hash.clone(),
            size: over_limit,
            name: "long-interview.mp3".into(),
            kind: MediaKind::Audio,
        };
        let mut edition = edition_with_author("Oral History", "Rao", 2024);
        edition
            .bibliography
            .insert("publisher".into(), json!("Old Press"));
        edition.files.push(legacy_audio.clone());
        let key = brain.create_work(Place::default(), edition).unwrap();

        let mut corrected = brain.edition(key).unwrap().unwrap();
        corrected
            .bibliography
            .insert("publisher".into(), json!("Corrected Press"));

        let preview = brain.preview_edition_filing(key, &corrected).unwrap();
        assert!(preview.is_empty());
        brain.save_edition(key, corrected).unwrap();

        let saved_edition = brain.edition(key).unwrap().unwrap();
        assert_eq!(
            saved_edition
                .bibliography
                .get("publisher")
                .and_then(Value::as_str),
            Some("Corrected Press")
        );
        assert_eq!(saved_edition.files, vec![legacy_audio]);
        assert!(!saved_edition.bibliography.contains_key(MEDIA_FILING_FIELD));

        // Eligible legacy audio under the limit is still offered for readable filing.
        let small_audio = write_audio(temp.path(), "clip.wav", b"RIFF0000WAVEfmt ");
        let small_media = import_media(&library, &small_audio).unwrap();
        let mut edition2 = edition_with_author("Short Clip", "Rao", 2024);
        edition2.files.push(small_media);
        let key2 = brain.create_work(Place::default(), edition2).unwrap();
        let mut corrected2 = brain.edition(key2).unwrap().unwrap();
        corrected2
            .bibliography
            .insert("publisher".into(), json!("Small Press"));
        let preview2 = brain.preview_edition_filing(key2, &corrected2).unwrap();
        assert!(!preview2.is_empty());
    }

    #[test]
    fn media_repair_never_exposes_missing_backup() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        // (a) Filed PDF repair under competing shared publication lock.
        let pdf = write_pdf(temp.path(), "Archive.pdf", "original pdf bytes");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        let backed = library.join(backup_path(&media.sha256));
        fs::remove_file(&readable).unwrap();
        fs::remove_file(&backed).unwrap();
        fs::write(&backed, b"damaged pdf bytes").unwrap();

        let staged = stage(&library, &pdf);
        let publish_lock = File::open(library.join("store/publish.lock")).unwrap();
        publish_lock.lock_shared().unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let hash = media.sha256.clone();
        let handle = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let result = brain.restore_media(key, &hash, Some(&staged));
            (brain, result)
        });
        started_rx.recv().unwrap();

        let damaged = library.join(format!("{DAMAGED}/{}.0", media.sha256));
        let mut saw_missing = false;
        let mut saw_quarantined = false;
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
            "filed PDF backup vanished while backup held the shared publication lock"
        );
        assert!(
            !saw_quarantined,
            "filed PDF backup was quarantined before acquiring the publication lock"
        );
        assert_eq!(fs::read(&damaged).unwrap(), b"damaged pdf bytes");
        assert_eq!(fs::read(&backed).unwrap(), fs::read(&pdf).unwrap());
        assert_eq!(
            fs::metadata(&backed).unwrap().ino(),
            fs::metadata(&readable).unwrap().ino()
        );

        // (b) Legacy (unfiled) audio repair under competing shared publication lock.
        let audio = write_audio(temp.path(), "note.wav", b"RIFF0000WAVEfmt original audio");
        let legacy_media = import_media(&library, &audio).unwrap();
        let mut legacy_ed = edition_with_author("Field Note", "Rao", 2024);
        legacy_ed.files.push(legacy_media.clone());
        let legacy_key = brain.create_work(Place::default(), legacy_ed).unwrap();
        let legacy_backed = library.join(backup_path(&legacy_media.sha256));
        fs::remove_file(&legacy_backed).unwrap();
        fs::write(&legacy_backed, b"damaged audio bytes").unwrap();

        let staged_audio = stage(&library, &audio);
        let publish_lock = File::open(library.join("store/publish.lock")).unwrap();
        publish_lock.lock_shared().unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let audio_hash = legacy_media.sha256.clone();
        let handle = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let result = brain.restore_media(legacy_key, &audio_hash, Some(&staged_audio));
            (brain, result)
        });
        started_rx.recv().unwrap();

        let legacy_damaged = library.join(format!("{DAMAGED}/{}.0", legacy_media.sha256));
        let mut legacy_missing = false;
        let mut legacy_quarantined = false;
        for _ in 0..30 {
            if !legacy_backed.exists() {
                legacy_missing = true;
            }
            if legacy_damaged.exists() {
                legacy_quarantined = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(publish_lock);

        let (brain, result) = handle.join().unwrap();
        result.unwrap();
        assert!(
            !legacy_missing,
            "legacy audio backup vanished while backup held the shared publication lock"
        );
        assert!(
            !legacy_quarantined,
            "legacy audio backup was quarantined before acquiring the publication lock"
        );
        assert_eq!(fs::read(&legacy_damaged).unwrap(), b"damaged audio bytes");
        assert_eq!(fs::read(&legacy_backed).unwrap(), fs::read(&audio).unwrap());

        drop(brain);
        let mut reopened = PagedBrain::open_library(&library, &cache).unwrap();
        assert!(
            reopened
                .open_filed_media(key, &media.sha256, || false)
                .is_ok()
        );
        assert!(
            reopened
                .open_filed_media(legacy_key, &legacy_media.sha256, || false)
                .is_ok()
        );
    }

    #[test]
    fn empty_filing_preview_rejects_intervening_attachment() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let key = brain
            .create_work(
                Place::default(),
                edition_with_author("Archive", "Rao", 2024),
            )
            .unwrap();

        // Preview a metadata-only publisher edit before any PDF is attached.
        let mut stale_edit = brain.edition(key).unwrap().unwrap();
        stale_edit
            .bibliography
            .insert("publisher".into(), json!("North Press"));
        let stale_preview = brain.preview_edition_filing(key, &stale_edit).unwrap();
        assert!(stale_preview.is_empty());

        // Intervening import attaches a filed PDF to the same edition.
        let pdf = write_pdf(temp.path(), "Archive.pdf", "pdf payload");
        let staged = stage(&library, &pdf);
        let (_, media, _) = saved(
            brain
                .import_media_staged(MediaDestination::Existing(key), &staged, false)
                .unwrap(),
        );
        drop(staged);

        // Confirming the stale empty preview must fail without dropping the new attachment.
        assert!(
            brain
                .confirm_edition_filing(key, stale_edit, stale_preview)
                .is_err(),
            "stale empty filing preview must be rejected after an intervening PDF attachment"
        );

        // Reopen and verify the attachment is still intact and readable.
        drop(brain);
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let attachments = brain.media_attachments(key).unwrap();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].media.sha256, media.sha256);
        assert!(attachments[0].filed_path.is_some());
        assert!(brain.open_filed_media(key, &media.sha256, || false).is_ok());

        // A fresh preview on the current edition succeeds and keeps the attachment.
        let mut fresh_edit = brain.edition(key).unwrap().unwrap();
        fresh_edit
            .bibliography
            .insert("publisher".into(), json!("North Press"));
        let fresh_preview = brain.preview_edition_filing(key, &fresh_edit).unwrap();
        assert!(fresh_preview.is_empty());
        brain
            .confirm_edition_filing(key, fresh_edit, fresh_preview)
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
        assert_eq!(brain.media_attachments(key).unwrap().len(), 1);

        // Repeat for a metadata-only intervening change on the filed edition.
        let mut stale_meta = brain.edition(key).unwrap().unwrap();
        stale_meta
            .bibliography
            .insert("publisher".into(), json!("West Press"));
        let stale_meta_preview = brain.preview_edition_filing(key, &stale_meta).unwrap();
        assert!(stale_meta_preview.is_empty());

        let mut intervening = brain.edition(key).unwrap().unwrap();
        intervening
            .bibliography
            .insert("publisher".into(), json!("South Press"));
        let intervening_preview = brain.preview_edition_filing(key, &intervening).unwrap();
        brain
            .confirm_edition_filing(key, intervening, intervening_preview)
            .unwrap();

        assert!(
            brain
                .confirm_edition_filing(key, stale_meta, stale_meta_preview)
                .is_err(),
            "stale empty filing preview must be rejected after an intervening metadata edit"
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
        let final_preview = brain.preview_edition_filing(key, &final_edit).unwrap();
        brain
            .confirm_edition_filing(key, final_edit, final_preview)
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
        assert!(brain.open_filed_media(key, &media.sha256, || false).is_ok());
    }

    #[test]
    fn rc36_cr249_064() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        // (a) Filed PDF: replacing files/<sha256> with wrong bytes must fail.
        let pdf = write_pdf(temp.path(), "Archive.pdf", "verified pdf payload");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        brain.ensure_media_available(key, &media.sha256).unwrap();

        let backup = library.join(backup_path(&media.sha256));
        let wrong_same_size = vec![b'X'; media.size as usize];
        fs::remove_file(&backup).unwrap();
        fs::write(&backup, &wrong_same_size).unwrap();
        // The desk thread no longer hashes it; the reader's cancellable open
        // verifies files/<sha256> and refuses the wrong bytes.
        assert_eq!(
            brain.ensure_media_available(key, &media.sha256).unwrap(),
            None
        );
        assert!(
            crate::library::open_hashed_media(&library, &media, u64::MAX, || false).is_err(),
            "the reader must reject a regular file with wrong bytes at files/<sha256>"
        );

        // (b) Legacy unfiled PDF: replacing files/<sha256> with wrong bytes must fail.
        let pdf2 = write_pdf(temp.path(), "Legacy.pdf", "legacy pdf payload");
        let legacy_media = import_media(&library, &pdf2).unwrap();
        let mut legacy_ed = edition_with_author("Legacy", "Rao", 2024);
        legacy_ed.files.push(legacy_media.clone());
        let legacy_key = brain.create_work(Place::default(), legacy_ed).unwrap();
        brain
            .ensure_media_available(legacy_key, &legacy_media.sha256)
            .unwrap();

        let legacy_backup = library.join(backup_path(&legacy_media.sha256));
        let wrong_legacy = vec![b'Y'; legacy_media.size as usize];
        fs::remove_file(&legacy_backup).unwrap();
        fs::write(&legacy_backup, &wrong_legacy).unwrap();
        assert_eq!(
            brain
                .ensure_media_available(legacy_key, &legacy_media.sha256)
                .unwrap(),
            None
        );
        assert!(
            crate::library::open_hashed_media(&library, &legacy_media, u64::MAX, || false).is_err(),
            "the reader must reject a legacy backup with wrong bytes"
        );
    }

    #[test]
    fn rc36_cr249_065() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(temp.path(), "Archive.pdf", "original readable pdf");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);

        // Same inode: does not hash on the desk thread.
        reset_verify_hashes();
        brain.ensure_media_available(key, &media.sha256).unwrap();
        assert_eq!(verify_hash_count(), 0);

        // Replace Books/.../Archive.pdf with different bytes while leaving files/<sha256> intact.
        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        fs::remove_file(&readable).unwrap();
        fs::write(
            &readable,
            b"%PDF-1.7
%tampered readable copy
%%EOF
",
        )
        .unwrap();
        // The reader opens the verified backup and reports the readable copy.
        assert_eq!(
            brain.ensure_media_available(key, &media.sha256).unwrap(),
            Some(READABLE_COPY_DIFFERS)
        );

        // A distinct-inode copy with matching bytes verifies cleanly.
        fs::remove_file(&readable).unwrap();
        fs::copy(&pdf, &readable).unwrap();
        brain.ensure_media_available(key, &media.sha256).unwrap();
    }

    #[test]
    fn cr262_4968535275_intact_legacy_and_separate_copies_are_not_hashed_on_the_desk() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let legacy_pdf = write_pdf(temp.path(), "Legacy.pdf", "legacy pdf payload");
        let legacy_media = import_media(&library, &legacy_pdf).unwrap();
        let mut legacy = edition_with_author("Legacy", "Rao", 2024);
        legacy.files.push(legacy_media.clone());
        let legacy_key = brain.create_work(Place::default(), legacy).unwrap();
        reset_verify_hashes();
        assert_eq!(
            brain
                .ensure_media_available(legacy_key, &legacy_media.sha256)
                .unwrap(),
            None
        );
        assert_eq!(
            verify_hash_count(),
            0,
            "a legacy PDF is hashed only by the reader"
        );

        let pdf = write_pdf(temp.path(), "Archive.pdf", "filed pdf payload");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        // Two intact copies with separate inodes.
        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        fs::remove_file(&readable).unwrap();
        fs::copy(&pdf, &readable).unwrap();
        reset_verify_hashes();
        assert_eq!(
            brain.ensure_media_available(key, &media.sha256).unwrap(),
            None
        );
        assert_eq!(
            verify_hash_count(),
            0,
            "separate intact copies are not read on the desk"
        );
        assert!(crate::library::open_hashed_media(&library, &media, u64::MAX, || false).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cr262_4968535290_a_same_size_damaged_readable_copy_is_checked_in_background() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "original readable pdf");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        // One shared inode needs no background check.
        assert_eq!(
            brain.readable_copy_to_check(key, &media.sha256).unwrap(),
            None
        );

        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        // The separate file can shrink after preflight but before the lookup.
        fs::remove_file(&readable).unwrap();
        fs::write(&readable, b"x").unwrap();
        let path = brain
            .readable_copy_to_check(key, &media.sha256)
            .unwrap()
            .unwrap();
        assert!(!crate::library::readable_copy_matches(&library, &path, &media, || false).unwrap());
        // Same length, different bytes: the size check cannot see it.
        let mut damaged = fs::read(&pdf).unwrap();
        let last = damaged.len() - 2;
        damaged[last] ^= 0x20;
        fs::remove_file(&readable).unwrap();
        fs::write(&readable, &damaged).unwrap();
        reset_verify_hashes();
        assert_eq!(
            brain.ensure_media_available(key, &media.sha256).unwrap(),
            None
        );
        let path = brain
            .readable_copy_to_check(key, &media.sha256)
            .unwrap()
            .expect("a separate readable copy of the right size is checked in background");
        assert_eq!(verify_hash_count(), 0, "nothing is hashed on the desk");
        assert!(!crate::library::readable_copy_matches(&library, &path, &media, || false).unwrap());
        assert!(crate::library::open_hashed_media(&library, &media, u64::MAX, || false).is_ok());
        assert_eq!(
            fs::read(&readable).unwrap(),
            damaged,
            "the readable copy is left alone"
        );

        // An intact separate copy matches.
        fs::remove_file(&readable).unwrap();
        fs::copy(&pdf, &readable).unwrap();
        assert!(crate::library::readable_copy_matches(&library, &path, &media, || false).unwrap());
    }

    #[test]
    fn cr262_4968535290_a_damaged_readable_copy_still_opens_the_verified_backup() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "original readable pdf");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        let readable = library.join("Books/Rao_Mira/Archive.pdf");
        let damaged = b"%PDF-1.7\n%a different and longer readable copy\n%%EOF\n";
        fs::remove_file(&readable).unwrap();
        fs::write(&readable, damaged).unwrap();

        assert_eq!(
            brain.ensure_media_available(key, &media.sha256).unwrap(),
            Some(READABLE_COPY_DIFFERS),
            "the mismatch is reported without refusing to open"
        );
        assert!(crate::library::open_hashed_media(&library, &media, u64::MAX, || false).is_ok());
        assert_eq!(
            fs::read(&readable).unwrap(),
            damaged,
            "the readable copy is left alone"
        );
    }

    #[test]
    fn cr262_4968535303_a_failed_backup_recheck_leaves_no_staging_link() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "verified pdf payload");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        let backup = library.join(backup_path(&media.sha256));
        fs::remove_file(library.join("Books/Rao_Mira/Archive.pdf")).unwrap();
        fs::remove_file(&backup).unwrap();
        fs::write(&backup, b"corrupted").unwrap();

        // The damaged backup disappears after the replacement is staged.
        let gone = backup.clone();
        AFTER_REPLACEMENT_STAGED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || fs::remove_file(&gone).unwrap()));
        });
        let replacement = stage(&library, &pdf);
        assert!(
            brain
                .restore_media(key, &media.sha256, Some(&replacement))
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
    fn cr262_4968535315_a_file_written_during_the_backup_swap_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "verified pdf payload");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        let backup = library.join(backup_path(&media.sha256));
        fs::remove_file(library.join("Books/Rao_Mira/Archive.pdf")).unwrap();
        fs::remove_file(&backup).unwrap();
        fs::write(&backup, b"corrupted").unwrap();

        // Another process replaces files/<sha256> after the recheck.
        let late = backup.clone();
        BEFORE_BACKUP_SWAP.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::remove_file(&late).unwrap();
                fs::write(&late, b"written during the swap").unwrap();
            }));
        });
        let replacement = stage(&library, &pdf);
        brain
            .restore_media(key, &media.sha256, Some(&replacement))
            .unwrap();
        assert!(crate::library::open_hashed_media(&library, &media, u64::MAX, || false).is_ok());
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
    fn cr262_4981782584_a_failed_sync_after_the_backup_swap_keeps_the_displaced_file() {
        // Each of the two folder syncs after the swap fails once in turn.
        for which in [0_u8, 1] {
            let temp = tempfile::tempdir().unwrap();
            let library = temp.path().join("Commonplace");
            let cache = temp.path().join("cache");
            let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
            let pdf = write_pdf(temp.path(), "Archive.pdf", "verified pdf payload");
            let staged = stage(&library, &pdf);
            let (key, media, _) = saved(
                brain
                    .import_media_staged(
                        MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                        &staged,
                        false,
                    )
                    .unwrap(),
            );
            drop(staged);
            let backup = library.join(backup_path(&media.sha256));
            fs::remove_file(library.join("Books/Rao_Mira/Archive.pdf")).unwrap();
            fs::remove_file(&backup).unwrap();
            fs::write(&backup, b"corrupted").unwrap();
            // Another process replaces files/<sha256> after the recheck, and a
            // folder sync fails once the swap has happened.
            let late = backup.clone();
            BEFORE_BACKUP_SWAP.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    fs::remove_file(&late).unwrap();
                    fs::write(&late, b"written during the swap").unwrap();
                }));
            });
            FAIL_SYNC_AFTER_SWAP.with(|fail| fail.set(Some(which)));
            let replacement = stage(&library, &pdf);
            let result = brain.restore_media(key, &media.sha256, Some(&replacement));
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
    fn rc36_cr249_022() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        // (a) Filed PDF: removing both readable and backup links must return an error.
        let pdf = write_pdf(temp.path(), "Archive.pdf", "missing both copies");
        let staged = stage(&library, &pdf);
        let (key, media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .unwrap(),
        );
        drop(staged);
        fs::remove_file(library.join("Books/Rao_Mira/Archive.pdf")).unwrap();
        fs::remove_file(library.join(backup_path(&media.sha256))).unwrap();
        let err = brain
            .ensure_media_available(key, &media.sha256)
            .expect_err("ensure_media_available must fail when neither copy exists");
        assert!(
            err.to_string().to_lowercase().contains("missing"),
            "expected missing-attachment error, got: {err}"
        );

        // (b) Legacy unfiled PDF: removing the backup link must return an error.
        let pdf2 = write_pdf(temp.path(), "Legacy.pdf", "missing legacy copy");
        let legacy_media = import_media(&library, &pdf2).unwrap();
        let mut legacy_ed = edition_with_author("Legacy", "Rao", 2024);
        legacy_ed.files.push(legacy_media.clone());
        let legacy_key = brain.create_work(Place::default(), legacy_ed).unwrap();
        fs::remove_file(library.join(backup_path(&legacy_media.sha256))).unwrap();
        let err = brain
            .ensure_media_available(legacy_key, &legacy_media.sha256)
            .expect_err("ensure_media_available must fail when legacy backup is missing");
        assert!(
            err.to_string().to_lowercase().contains("missing"),
            "expected missing-attachment error, got: {err}"
        );
    }

    #[test]
    fn media_rollback_preserves_a_late_replacement_and_recovers_a_detach() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let _brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "rollback");
        let staged = stage(&library, &pdf);
        let root = Directory::open(&library).unwrap();
        let link = Link {
            path: backup_path(&staged.media().sha256),
            inode: Inode::of(&staged.file).unwrap(),
            media: staged.media().clone(),
        };
        link_entry(&root, &link, Some(&staged.file)).unwrap();
        let path = library.join(&link.path);
        let late = path.clone();
        BEFORE_LINK_DETACH.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::remove_file(&late).unwrap();
                fs::write(late, b"outside").unwrap();
            }));
        });
        rollback_link(&root, &link, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"outside");
        let private = path.with_file_name(media_detach(
            path.file_name().unwrap().to_str().unwrap(),
            &link.inode,
        ));
        fs::rename(&path, &private).unwrap();
        rollback_link(&root, &link, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"outside");
        assert!(!private.exists());
    }

    #[test]
    fn media_rollback_reclaims_interrupted_cleanup_and_keeps_a_swap_after_verification() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let _brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "rollback");
        let staged = stage(&library, &pdf);
        let root = Directory::open(&library).unwrap();
        let link = Link {
            path: backup_path(&staged.media().sha256),
            inode: Inode::of(&staged.file).unwrap(),
            media: staged.media().clone(),
        };
        link_entry(&root, &link, Some(&staged.file)).unwrap();
        let path = library.join(&link.path);
        let private = path.with_file_name(media_detach(
            path.file_name().unwrap().to_str().unwrap(),
            &link.inode,
        ));
        let final_name = private.with_file_name(format!(
            "{}.unlink",
            private.file_name().unwrap().to_str().unwrap()
        ));
        fs::rename(&path, &final_name).unwrap();
        let swap = private.clone();
        BEFORE_FINAL_DETACH.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::remove_file(&swap).unwrap();
                fs::write(swap, b"outside replacement").unwrap();
            }));
        });
        rollback_link(&root, &link, false).unwrap();
        assert!(!final_name.exists() && !private.exists());
        assert_eq!(
            fs::read(
                library
                    .join(DAMAGED)
                    .join(format!("{}.0", link.media.sha256))
            )
            .unwrap(),
            b"outside replacement"
        );
    }

    #[test]
    fn final_cleanup_never_unlinks_a_replacement_at_either_predictable_name() {
        let temp = tempfile::tempdir().unwrap();
        let folder = Directory::open(temp.path()).unwrap();
        let private = temp.path().join("detached");
        let old_slot = temp.path().join("detached.unlink");
        fs::write(&private, b"original").unwrap();
        let file = File::open(&private).unwrap();
        let inode = Inode::of(&file).unwrap();
        let (replacement, other) = (private.clone(), old_slot.clone());
        AFTER_PRIVATE_RENAME.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::write(replacement, b"outside").unwrap();
                fs::write(other, b"restored").unwrap();
            }));
        });
        assert!(retire_detach(&folder, "detached", inode.device, inode.number, false).unwrap());
        assert_eq!(file.metadata().unwrap().nlink(), 0);
        assert_eq!(fs::read(private).unwrap(), b"outside");
        assert_eq!(fs::read(old_slot).unwrap(), b"restored");
        assert!(!temp.path().join("detached.cleanup").exists());
    }

    #[test]
    fn media_rollback_preserves_an_in_place_edit_to_the_last_detached_link() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let _brain = PagedBrain::open_library(&library, &temp.path().join("cache")).unwrap();
        let pdf = write_pdf(temp.path(), "Archive.pdf", "rollback");
        let staged = stage(&library, &pdf);
        let root = Directory::open(&library).unwrap();
        let link = Link {
            path: backup_path(&staged.media().sha256),
            inode: Inode::of(&staged.file).unwrap(),
            media: staged.media().clone(),
        };
        link_entry(&root, &link, Some(&staged.file)).unwrap();
        let path = library.join(&link.path);
        let private = path.with_file_name(media_detach(
            path.file_name().unwrap().to_str().unwrap(),
            &link.inode,
        ));
        fs::rename(&path, &private).unwrap();
        let changed = vec![b'x'; link.media.size as usize];
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&private, &changed).unwrap();
        rollback_link(&root, &link, false).unwrap();
        assert_eq!(
            fs::read(
                library
                    .join(DAMAGED)
                    .join(format!("{}.0", link.media.sha256))
            )
            .unwrap(),
            changed
        );
    }

    #[test]
    fn rc36_cr249_024() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("Commonplace");
        let cache = temp.path().join("cache");
        let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf = write_pdf(
            temp.path(),
            "Archive.pdf",
            "staged payload for rollback retry",
        );
        let staged = stage(&library, &pdf);
        let media = staged.media().clone();

        // Simulate a file taking the planned readable path after planning:
        // the hash link succeeds, then the readable link fails with EEXIST,
        // and rollback removes the hash link (the O_TMPFILE's only link).
        let occupant = library.join("Books/Rao_Mira/Archive.pdf");
        fs::create_dir_all(occupant.parent().unwrap()).unwrap();
        fs::write(&occupant, b"appeared after planning").unwrap();

        let root = Directory::open(&library).unwrap();
        let saved_backup = backup_path(&media.sha256);
        let planned_filed = "Books/Rao_Mira/Archive.pdf";
        let mut ed = edition_with_author("Archive", "Rao", 2024);
        set_filing(&mut ed, &media, planned_filed);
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
        let links = [saved_backup.as_str(), planned_filed]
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
                .publish_media(&root, intent, edit, Some(&staged.file))
                .is_err()
        );
        assert!(!library.join(&saved_backup).exists());
        assert!(!library.join(INTENT).exists());
        assert_eq!(fs::read(&occupant).unwrap(), b"appeared after planning");

        // Pressing Save again with the same staged descriptor must succeed
        // using a free readable filename.
        let (retry_key, retry_media, _) = saved(
            brain
                .import_media_staged(
                    MediaDestination::New(edition_with_author("Archive", "Rao", 2024)),
                    &staged,
                    false,
                )
                .expect("retrying import with the same staged copy after rollback must succeed"),
        );
        drop(staged);

        assert_eq!(retry_media.sha256, media.sha256);
        let attachments = brain.media_attachments(retry_key).unwrap();
        let refiled = attachments[0].filed_path.as_deref().unwrap();
        assert_ne!(refiled, planned_filed);
        assert_eq!(fs::read(&occupant).unwrap(), b"appeared after planning");
        assert_eq!(
            fs::metadata(library.join(refiled)).unwrap().ino(),
            fs::metadata(library.join(&saved_backup)).unwrap().ino()
        );
        assert!(
            brain
                .open_filed_media(retry_key, &media.sha256, || false)
                .is_ok()
        );
    }
}
