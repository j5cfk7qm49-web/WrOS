//! The selected Loro journal and its disposable SQLite read model.

use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, NaiveDate};
use rusqlite::{Connection, TransactionBehavior};

use crate::epub_reference::{self, EpubSourceReference, IndexedEpubReference};
use crate::library::{Edition, EditionKey, Filter, Media, Work, import_media};
use crate::library_projection;
use crate::loro_store::PagedLoroStore;
use crate::model::{Change, Edit, FieldId, NodeId, OpId, Place, Snapshot};
use crate::pdf_reference::{self, IndexedPdfReference, PdfSourceReference};
use crate::projection::{
    Result, TextTarget, apply_paged_edit, create_view, edit_target, flush_wal, has_stamp,
    open_database, read_children, read_frontier, read_note, replace_view, stamp_view,
};
use crate::readable::{self, ReadableWorker};
use crate::review::{CardKey, cards_for_text, looks_like_card};
use crate::review_projection;
use crate::schema::{FieldSpec, SavedQuery};
use crate::search;
use crate::storage::{Journal, StorageError, checkpoint_time, saves, sync_directory};

pub mod bundle;
mod connections;
#[cfg(target_os = "linux")]
mod epub;
#[cfg(target_os = "linux")]
mod filing;
mod markdown;
mod placements;
mod queries;
mod schema;
mod study;

#[cfg(target_os = "linux")]
pub use epub::{EpubAttachment, EpubDestination, EpubImport, EpubPaths};
#[cfg(target_os = "linux")]
pub use filing::{
    FiledAttachment, FilingPaths, MISSING_ATTACHMENT, MediaDestination, MediaImport,
    READABLE_COPY_DIFFERS,
};

pub use crate::epub_reference::IndexedEpubReference as EpubReferenceRow;
pub use crate::pdf_reference::IndexedPdfReference as PdfReferenceRow;
pub use crate::projection::OutlineRow;
pub use crate::review_projection::{DueCard, DueCards};
pub use crate::search::NoteDetails;
pub use connections::{
    ConnectionChange, Direction, EndpointLine, OutlineConnection, RelationshipDetails, edge_id_text,
};
pub use markdown::{
    PreparedMarkdownExport, resolve_export_destination, validate_export_destination,
};
pub use placements::{
    DeletePreview, ItemLocation, OutlineEntry, PlacementChange, RemovalPreview, RouteCheck,
    RouteStep,
};
pub use queries::{QueryRow, QueryRun, QueryState};
pub use schema::{
    AffectedValue, FieldLine, IncompleteItem, ItemSchema, PermittedValuesPreview, ValueConflict,
};

#[cfg(feature = "qualification")]
pub use crate::sqlite_ledger::SqliteLedger;

const LIVE_DB: &str = "live.sqlite";
const DEVICE_FILE: &str = "device-id";
const LIVE_VIEW: &[u8] = b"paged-outline-v9\0";
const PRE_REVIEW_VIEW: &[u8] = b"paged-outline-v4\0";

/// Edits kept as separate files before an idle checkpoint gathers them up. Two checkpoints'
/// worth stay on disk, so this is far below the 100,000 records a backup accepts.
pub const IDLE_CHECKPOINT_EDITS: usize = 5_000;

pub struct PagedBrain {
    journal: Journal<PagedLoroStore>,
    // The edits still uncovered after the last idle checkpoint, which updates waiting for a
    // missing dependency can hold back. Wait for as many again before the next try.
    checkpoint_held: usize,
    // When a note was last saved before this library was opened.
    saved_before: Option<std::time::SystemTime>,
    store_root: PathBuf,
    library_root: Option<PathBuf>,
    view: Connection,
    device: u64,
    readable: Option<ReadableWorker>,
    readable_started: bool,
    graph: Option<placements::GraphCache>,
    study_cache: Option<(
        crate::graph::projection::Revision,
        crate::graph::study::StudyState,
    )>,
    #[cfg(target_os = "linux")]
    epub_history: Option<(String, std::collections::HashSet<String>)>,
    #[cfg(feature = "qualification")]
    view_file: PathBuf,
}

#[cfg(target_os = "linux")]
fn remove_repair_link(
    kept: &crate::library::epub::Directory<'_>,
    name: &str,
) -> std::io::Result<()> {
    match std::fs::remove_file(kept.fd_path().join(name)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

// After an interrupted exchange the staging name may hold the only copy
// of an outside replacement. Preserve it before retrying cleanup.
#[cfg(target_os = "linux")]
fn retry_repair_link(
    root: &crate::library::epub::Directory<'_>,
    kept: &crate::library::epub::Directory<'_>,
    hash: &str,
) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let name = format!(".{hash}.replace.pending");
    let pending = match std::fs::symlink_metadata(kept.fd_path().join(&name)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    // Even if the replacement now verifies, the exchange may not have
    // reached disk. Keep the staging name until both sides are durable.
    match root.child(std::ffi::OsStr::new("files"), false) {
        Ok(files) => files.file.sync_all()?,
        // A restore can omit the whole directory. Preserve the displaced
        // entry and let normal backup verification report the missing copy.
        Err(e) if e.kind() == ErrorKind::NotFound => root.file.sync_all()?,
        Err(e) => return Err(e),
    }
    kept.file.sync_all()?;
    for entry in std::fs::read_dir(kept.fd_path())? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(&format!("{hash}."))
        {
            let saved = std::fs::symlink_metadata(entry.path())?;
            if saved.dev() == pending.dev() && saved.ino() == pending.ino() {
                remove_repair_link(kept, &name)?;
                return kept.file.sync_all();
            }
        }
    }
    for n in 0_u32.. {
        match kept.rename(&name, kept, &format!("{hash}.{n}")) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            result => return result,
        }
    }
    unreachable!()
}

impl PagedBrain {
    pub fn open(root: &Path, device: u64) -> Result<Self> {
        Self::open_at(root, &root.join(LIVE_DB), device)
    }

    /// The operation journal lives under the library, and the rebuildable
    /// projection lives in the machine's cache. Backups take the store and
    /// media, so the device identity is chosen afresh on an isolated restore.
    pub fn open_library(library: &Path, cache: &Path) -> Result<Self> {
        fs::create_dir_all(library)?;
        fs::create_dir_all(cache)?;
        let device = library_device(library)?;
        let db = cache.join(LIVE_DB);
        let mut brain = Self::open_at(&library.join("store"), &db, device)?;
        brain.library_root = Some(library.to_owned());
        #[cfg(target_os = "linux")]
        brain.recover_epub_publication()?;
        #[cfg(target_os = "linux")]
        brain.recover_media_publication()?;
        // Repair markers protect individual attachments, not journal
        // consistency. Leave failed markers for the next repair attempt.
        #[cfg(target_os = "linux")]
        brain.recover_repair_links(library);
        brain.readable = Some(ReadableWorker::start(db, library.join("readable"))?);
        Ok(brain)
    }

    #[cfg(target_os = "linux")]
    fn recover_repair_links(&self, library: &Path) {
        use crate::library::epub::Directory;
        let Ok(location) = std::path::absolute(library) else {
            return;
        };
        let Ok(root) = Directory::open(&location) else {
            return;
        };
        for folder in [epub::DAMAGED, filing::DAMAGED] {
            // Directory::child refuses symlinks. An unavailable damaged-copy
            // folder must not withhold unrelated books or notes.
            let Ok(kept) = root.child(std::ffi::OsStr::new(folder), false) else {
                continue;
            };
            let Ok(entries) = fs::read_dir(kept.fd_path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if let Some(hash) = name
                    .to_str()
                    .and_then(|n| n.strip_prefix('.'))
                    .and_then(|n| n.strip_suffix(".replace.pending"))
                    && hash.len() == 64
                    && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    && let Ok(_guard) = self.journal.lock_library_publication()
                {
                    let _ = retry_repair_link(&root, &kept, hash);
                }
            }
        }
    }

    fn open_at(root: &Path, view_file: &Path, device: u64) -> Result<Self> {
        // Looked at first, as opening can save. A damaged save that opening sets aside isn't one.
        let saves: Vec<_> = saves(root).collect();
        let checkpoint = checkpoint_time(root);
        let journal = Journal::open(root, device)?;
        let saved_before = saves
            .into_iter()
            .filter(|(path, _)| path.exists())
            .map(|(_, time)| time)
            .max()
            .or(checkpoint);
        let view = open_database(view_file)?;
        // The checked Loro journal already makes the edit durable. A power
        // loss can lose recent view transactions, which the version check
        // detects and rebuilds from the journal.
        view.pragma_update(None, "synchronous", "NORMAL")?;
        create_view(&view)?;
        Ok(Self {
            journal,
            checkpoint_held: 0,
            saved_before,
            store_root: root.to_owned(),
            library_root: None,
            view,
            device,
            readable: None,
            readable_started: false,
            graph: None,
            study_cache: None,
            #[cfg(target_os = "linux")]
            epub_history: None,
            #[cfg(feature = "qualification")]
            view_file: view_file.to_owned(),
        })
    }

    /// When a note was last saved before this library was first opened. Opening it again in the
    /// same session has to keep the first answer: the session's own saves have the date in question.
    pub fn saved_before(&self) -> Option<std::time::SystemTime> {
        self.saved_before
    }

    pub fn keep_saved_before(&mut self, first: Option<std::time::SystemTime>) {
        self.saved_before = first;
    }

    pub fn project(&self) -> Result<Snapshot> {
        Ok(self.journal.project()?)
    }

    pub(crate) fn prime_view(&mut self, snapshot: &Snapshot) -> Result<()> {
        let stamp = self.projection_stamp();
        replace_view(&mut self.view, &stamp, snapshot)?;
        if self.readable.is_some() {
            self.wake_readable();
            Ok(())
        } else {
            flush_wal(&self.view)
        }
    }

    pub fn note(&mut self, node: NodeId) -> Result<Option<String>> {
        self.refresh_view()?;
        read_note(&self.view, node)
    }

    pub fn children(
        &mut self,
        parent: Option<NodeId>,
        offset: u32,
        count: u16,
    ) -> Result<Vec<OutlineRow>> {
        self.refresh_view()?;
        read_children(&self.view, parent, offset, count, false)
    }

    pub fn named_pages(&mut self, offset: u32, count: u16) -> Result<Vec<OutlineRow>> {
        self.refresh_view()?;
        read_children(&self.view, None, offset, count, true)
    }

    pub fn search(
        &mut self,
        query: &SavedQuery,
        offset: u32,
        count: u16,
    ) -> Result<Vec<OutlineRow>> {
        self.refresh_view()?;
        search::search(&self.view, query, offset, count)
    }

    pub fn backlink_count(&mut self, target: NodeId) -> Result<u64> {
        self.refresh_view()?;
        search::backlink_count(&self.view, target)
    }

    pub fn due_cards(&mut self, now: i64, filter: Option<&SavedQuery>) -> Result<DueCards> {
        let session = self.study_session_for_saved_query(now, filter)?;
        Ok(DueCards {
            count: session.due_count() as u64,
            next: session.next_due().map(|card| DueCard {
                key: card.key,
                prompt: card.prompt.clone(),
                answer: card.answer.clone(),
            }),
        })
    }

    pub fn library_works(&mut self, filter: &Filter, offset: u32, count: u16) -> Result<Vec<Work>> {
        self.library_works_with_count(filter, offset, count)
            .map(|(works, _)| works)
    }

    /// A page of matching works and the number of matches before pagination.
    /// An empty page has no row from which to read the count.
    pub fn library_works_with_count(
        &mut self,
        filter: &Filter,
        offset: u32,
        count: u16,
    ) -> Result<(Vec<Work>, u64)> {
        self.refresh_view()?;
        library_projection::works(&self.view, filter, offset, count)
    }

    pub fn edition(&mut self, key: EditionKey) -> Result<Option<Edition>> {
        self.refresh_view()?;
        library_projection::edition(&self.view, key)
    }

    pub fn work_editions(&mut self, work: NodeId) -> Result<Vec<(EditionKey, Edition)>> {
        self.refresh_view()?;
        library_projection::for_work(&self.view, work)
    }

    pub fn find_editions(&mut self, text: &str, count: u16) -> Result<Vec<(EditionKey, Edition)>> {
        self.refresh_view()?;
        library_projection::find_editions(&self.view, text, count)
    }

    pub fn create_work(&mut self, place: Place, edition: Edition) -> Result<EditionKey> {
        self.refresh_view()?;
        self.validate_place(place)?;
        let edit = self.local_edit(Change::CreateWork { place, edition })?;
        let key = EditionKey {
            work: NodeId::Note(edit.id),
            edition: edit.id,
        };
        self.append(edit)?;
        Ok(key)
    }

    pub fn add_edition(&mut self, work: NodeId, edition: Edition) -> Result<EditionKey> {
        self.refresh_view()?;
        if !library_projection::is_work(&self.view, work)? {
            return Err("Choose a tagged work first".into());
        }
        let (id, dependencies) = self.next_local_id()?;
        let key = EditionKey { work, edition: id };
        self.append(Edit {
            id,
            dependencies,
            change: Change::PutEdition { key, edition },
        })?;
        Ok(key)
    }

    pub fn save_edition(&mut self, key: EditionKey, edition: Edition) -> Result<()> {
        self.refresh_view()?;
        let current = library_projection::edition(&self.view, key)?
            .ok_or("This Library edition is no longer available")?;
        #[cfg(target_os = "linux")]
        if current
            .bibliography
            .contains_key(crate::library::MEDIA_FILING_FIELD)
        {
            return self.save_edition_filing(key, current, edition, None);
        }
        #[cfg(target_os = "linux")]
        if current
            .bibliography
            .contains_key(crate::library::EPUB_FILING_FIELD)
        {
            return self.save_epub_edition(key, current, edition, None);
        }
        if current != edition {
            let edit = self.local_edit(Change::PutEdition { key, edition })?;
            self.append(edit)?;
        }
        Ok(())
    }

    pub fn attach_media(&mut self, key: EditionKey, source: &Path) -> Result<Media> {
        self.edition(key)?.ok_or("Choose a Library edition first")?;
        #[cfg(target_os = "linux")]
        if crate::library::epub::is_epub(source) || crate::library::epub::is_download_ticket(source)
        {
            let staged = crate::library::epub::stage_local(
                self.library_root()?,
                source.parent().ok_or("Choose an EPUB file")?,
                source,
                &std::sync::atomic::AtomicBool::new(false),
                |_, _| {},
            )?;
            return match self.import_epub(EpubDestination::Existing(key), &staged, false)? {
                EpubImport::Saved { media, .. } => Ok(media),
                EpubImport::Duplicate { .. } => {
                    Err("This EPUB is attached to another edition".into())
                }
            };
        }
        let media = import_media(self.library_root()?, source)?;
        self.record_media(key, media.clone())?;
        Ok(media)
    }

    pub fn library_root(&self) -> Result<&Path> {
        self.library_root
            .as_deref()
            .ok_or("Open the Brain library to attach files".into())
    }

    pub fn record_media(&mut self, key: EditionKey, media: Media) -> Result<()> {
        let mut edition = self.edition(key)?.ok_or("Choose a Library edition first")?;
        if !media.is_valid() {
            return Err("Invalid media fingerprint".into());
        }
        let file = self.library_root()?.join("files").join(&media.sha256);
        let metadata = file.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() != media.size {
            return Err("The stored media is missing or changed".into());
        }
        if !edition.files.iter().any(|file| file.sha256 == media.sha256) {
            edition.files.push(media);
            self.save_edition(key, edition)?;
        }
        Ok(())
    }

    pub fn grade_card(
        &mut self,
        card: CardKey,
        grade: u8,
        now: DateTime<FixedOffset>,
    ) -> Result<()> {
        self.study_grade_card(card, grade, now)
    }

    pub fn details(&mut self, node: NodeId) -> Result<NoteDetails> {
        self.refresh_view()?;
        self.require_visible(node)?;
        search::details(&self.view, node)
    }

    pub fn fields_for_tag(
        &mut self,
        tag: NodeId,
    ) -> Result<std::collections::BTreeMap<FieldId, FieldSpec>> {
        self.refresh_view()?;
        search::fields_for_tag(&self.view, tag)
    }

    pub fn define_field(
        &mut self,
        tag: NodeId,
        field: Option<FieldId>,
        spec: FieldSpec,
    ) -> Result<FieldId> {
        if spec.name.trim().is_empty() || spec.name.len() > 240 {
            return Err("Enter a field name between 1 and 240 bytes".into());
        }
        let (id, dependencies) = self.next_local_id()?;
        if !matches!(tag, NodeId::Builtin(_)) {
            self.require_visible(tag)?;
        }
        if let Some(field) = field
            && !search::fields_for_tag(&self.view, tag)?.contains_key(&field)
        {
            return Err("This field does not belong to the tag".into());
        }
        let field = field.unwrap_or(FieldId::Custom(id));
        self.append(Edit {
            id,
            dependencies,
            change: Change::DefineField { tag, field, spec },
        })?;
        Ok(field)
    }

    pub fn set_tag(&mut self, node: NodeId, tag: NodeId, present: bool) -> Result<()> {
        self.refresh_view()?;
        if present && !matches!(tag, NodeId::Builtin(_)) {
            self.require_visible(tag)?;
        }
        self.update_note(node, Change::SetTag { node, tag, present })
    }

    pub fn set_link(&mut self, node: NodeId, target: NodeId, present: bool) -> Result<()> {
        self.refresh_view()?;
        if present {
            self.require_visible(target)?;
        }
        self.update_note(
            node,
            Change::SetLink {
                node,
                target,
                present,
            },
        )
    }

    pub fn set_search(&mut self, node: NodeId, query: Option<SavedQuery>) -> Result<()> {
        if matches!(&query, Some(SavedQuery::Text(text)) if text.trim().is_empty() || text.len() > 1024)
        {
            return Err("Enter a search phrase between 1 and 1024 bytes".into());
        }
        self.update_note(node, Change::SetSearch { node, query })
    }

    pub fn set_field(&mut self, node: NodeId, field: FieldId, value: Option<String>) -> Result<()> {
        if let Some(value) = &value {
            let details = self.details(node)?;
            let mut spec = None;
            for tag in details.tags {
                if let Some(found) = search::fields_for_tag(&self.view, tag)?.remove(&field) {
                    spec = Some(found);
                    break;
                }
            }
            let spec = spec.ok_or("Add the field's tag to this note first")?;
            if !spec.kind.accepts(value) {
                return Err("This value does not match the field type".into());
            }
        }
        self.update_note(node, Change::SetField { node, field, value })
    }

    fn update_note(&mut self, node: NodeId, change: Change) -> Result<()> {
        let edit = self.local_edit(change)?;
        self.require_visible(node)?;
        self.append(edit)?;
        Ok(())
    }

    fn missing_links(&self, node: NodeId, mut links: BTreeSet<NodeId>) -> Result<BTreeSet<NodeId>> {
        if !links.is_empty() {
            for present in search::details(&self.view, node)?.links {
                links.remove(&present);
            }
        }
        Ok(links)
    }

    fn require_visible(&self, node: NodeId) -> Result<()> {
        if read_note(&self.view, node)?.is_none() {
            return Err("This Brain note is hidden or missing".into());
        }
        Ok(())
    }

    pub fn move_note(&mut self, node: NodeId, place: Place) -> Result<()> {
        if self.graph_active() {
            // After the first graph command, a v1 move could not observe
            // graph moves of the same placement.
            // v1's `after: None` appends; the graph's means first.
            let after = match place.after {
                Some(anchor) => Some(crate::graph::items::PlacementId::Legacy(anchor)),
                None => self.last_child_placement(
                    place.parent,
                    crate::graph::items::PlacementId::Legacy(node),
                )?,
            };
            self.move_placement(
                crate::graph::items::PlacementId::Legacy(node),
                place.parent,
                after,
            )?;
            return Ok(());
        }
        self.move_legacy_note(node, place)
    }

    fn move_legacy_note(&mut self, node: NodeId, place: Place) -> Result<()> {
        self.refresh_view()?;
        if !matches!(node, NodeId::Note(_))
            || !crate::projection::move_allowed(&self.view, node, place)?
        {
            return Err("Choose a destination outside this note and its children".into());
        }
        self.update_note(node, Change::Move { node, place })
    }

    pub fn ensure_today(&mut self, date: NaiveDate) -> Result<NodeId> {
        let node = NodeId::Today(date);
        if self.note(node)?.is_none() {
            let edit = self.local_edit(Change::Create {
                node,
                place: Place::default(),
            })?;
            self.append(edit)?;
            if self.note(node)?.is_none() {
                return Err("Today is hidden. Restore it to resume editing".into());
            }
        }
        Ok(node)
    }

    pub fn create_note(&mut self, place: Place) -> Result<NodeId> {
        let (id, dependencies) = self.next_local_id()?;
        self.validate_place(place)?;
        let node = NodeId::Note(id);
        self.append(Edit {
            id,
            dependencies,
            change: Change::Create { node, place },
        })?;
        Ok(node)
    }

    pub fn create_note_with_text(&mut self, place: Place, text: &str) -> Result<NodeId> {
        self.create_tagged_note(place, text, None)
    }

    pub fn create_tagged_note(
        &mut self,
        place: Place,
        text: &str,
        tag: Option<NodeId>,
    ) -> Result<NodeId> {
        self.create_tagged_note_with_links(place, text, tag, BTreeSet::new())
    }

    pub fn create_tagged_note_with_links(
        &mut self,
        place: Place,
        text: &str,
        tag: Option<NodeId>,
        added_links: BTreeSet<NodeId>,
    ) -> Result<NodeId> {
        self.create_linked_note(place, text, tag, added_links, true)
    }

    /// The linked-note write. A source capture passes `derive_cards: false`
    /// and keeps the envelope with an empty card list, so quoted text never
    /// becomes cards here or when a later rebuild reads the note.
    fn create_linked_note(
        &mut self,
        place: Place,
        text: &str,
        tag: Option<NodeId>,
        added_links: BTreeSet<NodeId>,
        derive_cards: bool,
    ) -> Result<NodeId> {
        let mut edit = self.local_edit(Change::CreateWithText {
            place,
            text: text.to_owned(),
            tag,
        })?;
        self.validate_place(place)?;
        for target in &added_links {
            self.require_visible(*target)?;
        }
        let node = NodeId::Note(edit.id);
        let cards = if derive_cards {
            cards_for_text(text, &[], edit.id)
        } else {
            Vec::new()
        };
        if !cards.is_empty() || !added_links.is_empty() || !derive_cards {
            edit.change = Change::NoteCards {
                node,
                content: Box::new(edit.change),
                cards,
                added_links,
            };
        }
        self.append(edit)?;
        Ok(node)
    }

    /// Save ordinary line edits from the version displayed by the local store.
    /// The token-level interface preserves multi-token and conflicting notes.
    pub fn save_pdf_capture(
        &mut self,
        place: Place,
        user_note: &str,
        reference: &PdfSourceReference,
    ) -> Result<NodeId> {
        let body = pdf_reference::compose_note_body(user_note, reference)?;
        let links = BTreeSet::from([reference.target.edition.work]);
        // Quoted source text never becomes cards, as for EPUB.
        self.create_linked_note(place, &body, None, links, false)
    }

    pub fn update_pdf_capture(
        &mut self,
        node: NodeId,
        user_note: &str,
        reference: &PdfSourceReference,
    ) -> Result<bool> {
        let body = pdf_reference::compose_note_body(user_note, reference)?;
        let links = BTreeSet::from([reference.target.edition.work]);
        self.set_linked_note(node, &body, links, false)
    }

    /// Save one EPUB highlight or note in one durable edit: the body, its
    /// source record and the plain link to the Library work.
    pub fn save_epub_capture(
        &mut self,
        place: Place,
        user_note: &str,
        reference: &EpubSourceReference,
    ) -> Result<NodeId> {
        let body = epub_reference::compose_note_body(user_note, reference)?;
        if !reference.capture.is_empty() {
            self.refresh_view()?;
            // A retry after an error the writer saw reuses the first write.
            let earlier = epub_reference::projection::for_capture(&self.view, &reference.capture)?;
            if let Some(row) = earlier
                .into_iter()
                .find(|row| row.reference.target == reference.target)
            {
                self.update_epub_capture(row.node, user_note, reference)?;
                return Ok(row.node);
            }
        }
        let links = BTreeSet::from([reference.target.edition.work]);
        self.create_linked_note(place, &body, None, links, false)
    }

    pub fn update_epub_capture(
        &mut self,
        node: NodeId,
        user_note: &str,
        reference: &EpubSourceReference,
    ) -> Result<bool> {
        let body = epub_reference::compose_note_body(user_note, reference)?;
        let links = BTreeSet::from([reference.target.edition.work]);
        self.set_linked_note(node, &body, links, false)
    }

    pub fn epub_references_for_media(
        &mut self,
        media_sha256: &str,
    ) -> Result<Vec<IndexedEpubReference>> {
        self.refresh_view()?;
        epub_reference::projection::for_media(&self.view, media_sha256)
    }

    pub fn pdf_references_for_page(
        &mut self,
        media_sha256: &str,
        page_index: u32,
    ) -> Result<Vec<IndexedPdfReference>> {
        self.refresh_view()?;
        pdf_reference::projection::for_page(&self.view, media_sha256, page_index)
    }

    pub fn pdf_references_for_media(
        &mut self,
        media_sha256: &str,
    ) -> Result<Vec<IndexedPdfReference>> {
        self.refresh_view()?;
        pdf_reference::projection::for_media(&self.view, media_sha256)
    }

    pub fn delete_note(&mut self, node: NodeId) -> Result<OpId> {
        self.refresh_view()?;
        self.require_visible(node)?;
        let change = self
            .project()?
            .delete_subtree(node)
            .ok_or("This Brain note is hidden or missing")?;
        let edit = self.local_edit(change)?;
        let deletion = edit.id;
        self.append(edit)?;
        Ok(deletion)
    }

    pub fn restore_deletion(&mut self, deletion: OpId) -> Result<()> {
        let edit = self.local_edit(Change::Restore { deletion })?;
        self.append(edit)?;
        Ok(())
    }

    pub fn set_note(&mut self, node: NodeId, text: &str) -> Result<bool> {
        self.set_note_with_links(node, text, BTreeSet::new())
    }

    pub fn set_note_with_links(
        &mut self,
        node: NodeId,
        text: &str,
        added_links: BTreeSet<NodeId>,
    ) -> Result<bool> {
        self.set_linked_note(
            node,
            text,
            added_links,
            !matches!(
                epub_reference::parse_note_body(text),
                epub_reference::ParsedEpubNote::Valid { .. }
            ) && !matches!(
                pdf_reference::parse_note_body(text),
                pdf_reference::ParsedNote::Valid { .. }
            ),
        )
    }

    /// A capture stores an explicit empty set, even when older versions made cards.
    fn set_linked_note(
        &mut self,
        node: NodeId,
        text: &str,
        added_links: BTreeSet<NodeId>,
        derive_cards: bool,
    ) -> Result<bool> {
        self.refresh_view()?;
        let (old, target) =
            edit_target(&self.view, node)?.ok_or("This Brain note is hidden or missing")?;
        let added_links = self.missing_links(node, added_links)?;
        if old == text
            && (derive_cards
                // Text in conflict can't be saved from here, so its old cards wait too.
                || matches!(target, TextTarget::Multiple)
                || review_projection::note_cards(&self.view, node)?.is_empty())
        {
            if added_links.is_empty() {
                return Ok(false);
            }
            // Links need no change to the text, so they go in one by one while that is in conflict.
            if added_links.len() == 1 || matches!(target, TextTarget::Multiple) {
                for link in &added_links {
                    self.require_visible(*link)?;
                }
                for link in added_links {
                    self.set_link(node, link, true)?;
                }
                return Ok(true);
            }
        }
        for target in &added_links {
            self.require_visible(*target)?;
        }
        let next_text = text;
        let text = text.to_owned();
        let (change, extra) = match target {
            TextTarget::Empty => (
                Change::InsertText {
                    node,
                    after: None,
                    text,
                },
                None,
            ),
            TextTarget::Single { token, tip } => (Change::EditText { token, text }, Some(tip)),
            TextTarget::Multiple => return Err("This note needs token-level editing".into()),
        };
        let mut edit = self.local_edit(change)?;
        edit.dependencies.extend(extra);
        if !derive_cards
            || looks_like_card(&old)
            || looks_like_card(next_text)
            || !added_links.is_empty()
        {
            let previous = review_projection::note_cards(&self.view, node)?;
            let cards = if derive_cards {
                cards_for_text(next_text, &previous, edit.id)
            } else {
                Vec::new()
            };
            if !previous.is_empty() || !cards.is_empty() || !added_links.is_empty() || !derive_cards
            {
                edit.change = Change::NoteCards {
                    node,
                    content: Box::new(edit.change),
                    cards,
                    added_links,
                };
            }
        }
        self.append(edit)?;
        Ok(true)
    }

    fn next_local_id(&mut self) -> Result<(OpId, std::collections::BTreeSet<OpId>)> {
        self.refresh_view()?;
        let state = read_frontier(&self.view)?;
        let clock = state
            .clock
            .max(self.graph_clock_floor()?)
            .checked_add(1)
            .ok_or("Brain operation clock exhausted")?;
        Ok((
            OpId {
                clock,
                device: self.device,
            },
            state.heads,
        ))
    }

    fn local_edit(&mut self, change: Change) -> Result<Edit> {
        let (id, dependencies) = self.next_local_id()?;
        Ok(Edit {
            id,
            dependencies,
            change,
        })
    }

    fn validate_place(&self, place: Place) -> Result<()> {
        if let Some(parent) = place.parent
            && read_note(&self.view, parent)?.is_none()
        {
            return Err("The Brain parent is hidden or missing".into());
        }
        Ok(())
    }

    fn refresh_view(&mut self) -> Result<()> {
        self.journal.require_healthy()?;
        let stamp = self.projection_stamp();
        if !has_stamp(&self.view, &stamp)? {
            let previous = self.stamp_with_prefix(PRE_REVIEW_VIEW);
            if has_stamp(&self.view, &previous)? {
                review_projection::upgrade_rc25(&mut self.view, &stamp)?;
                self.wake_readable();
            } else {
                self.prime_view(&self.project()?)?;
            }
        }
        if let Some(worker) = &self.readable
            && !self.readable_started
        {
            worker.notify();
            self.readable_started = true;
        }
        Ok(())
    }

    fn projection_stamp(&self) -> Vec<u8> {
        self.stamp_with_prefix(LIVE_VIEW)
    }

    fn stamp_with_prefix(&self, prefix: &[u8]) -> Vec<u8> {
        let mut stamp = prefix.to_vec();
        stamp.extend(self.journal.replica().projection_stamp());
        stamp
    }

    pub fn append(&mut self, edit: Edit) -> Result<Vec<u8>> {
        let before = self.projection_stamp();
        let graph_before = self.journal.replica().projection_stamp();
        let update = self.journal.append(edit.clone())?;
        if !update.is_empty() {
            // The edit is already durable. If this derived transaction fails,
            // the old stamp makes the next reader rebuild it from the journal.
            let _ = self.advance_projection(&before, &edit);
            // Typing keeps the cached placement graph current. An edit it
            // cannot apply exactly leaves it for the next read to replay.
            let after = self.journal.replica().projection_stamp();
            if let Some(cache) = &mut self.graph {
                cache.advance_edit(&graph_before, &edit, after);
            }
        }
        Ok(update)
    }

    fn advance_projection(&mut self, before: &[u8], edit: &Edit) -> Result<()> {
        let after = self.projection_stamp();
        let transaction = self
            .view
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if has_stamp(&transaction, before)? {
            let old = if matches!(edit.change, Change::Move { .. }) {
                readable::affected_root(&transaction, &edit.change)?
            } else {
                None
            };
            if apply_paged_edit(&transaction, edit)? {
                readable::mark_edit(
                    &transaction,
                    edit.content(),
                    NodeId::Note(edit.id),
                    old,
                    &after,
                )?;
                stamp_view(&transaction, &after)?;
                transaction.commit()?;
                self.wake_readable();
            }
        }
        Ok(())
    }

    fn wake_readable(&self) {
        if let Some(worker) = &self.readable {
            worker.notify();
        }
    }

    pub fn readable_error(&self) -> Option<String> {
        self.readable.as_ref().and_then(ReadableWorker::error)
    }

    pub fn version_id(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        self.journal.require_healthy().ok()?;
        Some(format!(
            "{:x}",
            Sha256::digest(self.journal.replica().projection_stamp())
        ))
    }

    pub fn import(&mut self, update: &[u8]) -> Result<()> {
        // Commands still waiting for others can change what Study shows without a new revision.
        self.study_cache = None;
        self.journal.import(update)?;
        Ok(())
    }

    /// Whether `edits` have gathered since the last checkpoint and nothing is in its way.
    pub fn checkpoint_due(&self, edits: usize) -> bool {
        !self.needs_reopen()
            && !self.journal.pinned()
            && (self.journal.unpruned()
                || self.journal.edits_to_replay() >= self.checkpoint_held.saturating_add(edits))
    }

    /// The checkpoint WrOS takes by itself while nobody is writing notes. False if something else
    /// is using the library's files, so that it has to wait for another time.
    pub fn idle_checkpoint(&mut self) -> Result<bool> {
        self.checkpoint_with(Journal::checkpoint_if_free)
    }

    pub fn checkpoint(&mut self) -> Result<()> {
        self.checkpoint_with(|journal| journal.checkpoint().map(|()| true))
            .map(drop)
    }

    fn checkpoint_with(
        &mut self,
        take: impl FnOnce(&mut Journal<PagedLoroStore>) -> std::result::Result<bool, StorageError>,
    ) -> Result<bool> {
        // In a library that had no saves before, the first one is what a jump of the clock shows
        // by. This can clear it away.
        if self.saved_before.is_none() {
            self.saved_before = first_saved(&self.store_root);
        }
        if !take(&mut self.journal)? {
            return Ok(false);
        }
        // What it had to leave, whichever checkpoint this was.
        self.checkpoint_held = self.journal.edits_to_replay();
        if self.readable.is_some() {
            self.wake_readable();
        } else {
            flush_wal(&self.view)?;
        }
        Ok(true)
    }

    #[cfg(feature = "qualification")]
    pub(crate) fn wal_path(&self) -> PathBuf {
        self.view_file.with_file_name("live.sqlite-wal")
    }
}

/// When the first of the saves that are still separate was made.
fn first_saved(root: &Path) -> Option<std::time::SystemTime> {
    let times = saves(root).map(|(_, time)| time);
    times.min().or_else(|| checkpoint_time(root))
}

fn library_device(library: &Path) -> Result<u64> {
    let path = library.join(DEVICE_FILE);
    let read = || fs::read_to_string(&path);
    match read() {
        Ok(saved) => return Ok(saved.trim().parse()?),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let device = loro::LoroDoc::new().peer_id();
    let mut temporary = tempfile::NamedTempFile::new_in(library)?;
    writeln!(temporary, "{device}")?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            return Ok(fs::read_to_string(library.join(DEVICE_FILE))?
                .trim()
                .parse()?);
        }
        Err(error) => return Err(error.into()),
    }
    sync_directory(library)?;
    Ok(device)
}

#[cfg(test)]
mod rc36_capture {
    use crate::bounded_store::PagedBrain;
    use crate::epub_reference::{
        EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget, EpubSpan,
        LOCATOR_VERSION, RECORD_VERSION,
    };
    use crate::library::{Edition, EditionKey, bibliography_for_work};
    use crate::model::{Builtin, NodeId, Place};
    use chrono::NaiveDate;

    fn setup() -> (tempfile::TempDir, PagedBrain, EditionKey, NodeId) {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("temporary directory: {e}"));
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap_or_else(|e| panic!("test Library: {e}"));
        let edition = brain
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                    1_700_000_000,
                ),
            )
            .unwrap_or_else(|e| panic!("create work: {e}"));
        let date = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap_or_else(|| panic!("test date"));
        let today = brain
            .ensure_today(date)
            .unwrap_or_else(|e| panic!("today note: {e}"));
        (dir, brain, edition, today)
    }

    fn place(grapheme: u64, excerpt: &str) -> EpubPlace {
        EpubPlace {
            href: "OEBPS/ch1.xhtml".into(),
            version: 1,
            block: 0,
            grapheme,
            element: vec![1, 2, 1],
            cfi: None,
            before: String::new(),
            excerpt: excerpt.into(),
            after: String::new(),
        }
    }

    fn highlight(
        edition: EditionKey,
        hash: &str,
        quote: &str,
        capture: &str,
    ) -> EpubSourceReference {
        EpubSourceReference {
            version: RECORD_VERSION,
            target: EpubSourceTarget {
                edition,
                media_sha256: hash.into(),
            },
            display: EpubSourceDisplay {
                title: "Along the Estuary".into(),
                credits: "Mira Rao".into(),
                section: Some("Section 1".into()),
                quote: Some(quote.into()),
            },
            locator: EpubLocator {
                locator_version: LOCATOR_VERSION,
                start: place(0, quote),
                span: Some(EpubSpan {
                    end: place(quote.chars().count() as u64 - 1, "."),
                    exact_quote: quote.into(),
                    prefix: String::new(),
                    suffix: String::new(),
                }),
            },
            capture: capture.into(),
        }
    }

    fn saved() -> (tempfile::TempDir, PagedBrain, EpubSourceReference, NodeId) {
        let (dir, mut brain, edition, _) = setup();
        let reference = highlight(
            edition,
            &"a".repeat(64),
            "Tide :: Water movement.",
            "00000000000000a1",
        );
        let node = brain
            .save_epub_capture(Place::default(), "Prose", &reference)
            .unwrap();
        (dir, brain, reference, node)
    }

    #[test]
    fn rc36_risk_b_001_idle_checkpoints_bound_the_journal() {
        let (dir, mut brain, _, node) = saved();
        let root = dir.path().join("Commonplace/store/journal");
        let files = || std::fs::read_dir(&root).unwrap().count();
        const EVERY: usize = 6;
        let mut most = 0;
        for edit in 0..60 {
            brain.set_note(node, &format!("Edit {edit}")).unwrap();
            most = most.max(files());
            if brain.checkpoint_due(EVERY) {
                brain.idle_checkpoint().unwrap();
                assert!(
                    !brain.checkpoint_due(EVERY),
                    "covered edits are not counted again"
                );
            }
        }
        // One edit can save more than one record, so allow a cycle's overshoot.
        assert!(most <= 4 * EVERY, "{most} journal files");
        assert!(files() < 60);
        brain.checkpoint().unwrap();
        drop(brain);
        // The last save is known from the checkpoint alone too.
        let store = dir.path().join("Commonplace/store");
        let aside = store.join("journal-aside");
        std::fs::rename(&root, &aside).unwrap();
        let last = super::first_saved(&store);
        assert!(last.is_some());
        // And not from what a save that was cut off left.
        std::fs::create_dir(&root).unwrap();
        let torn = std::fs::File::create(root.join("00000000000000099999.new")).unwrap();
        torn.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(9999))
            .unwrap();
        assert_eq!(super::first_saved(&store), last);
        let hour = std::time::Duration::from_secs(3600);
        let now = std::time::SystemTime::now();
        for (name, ago) in [("1.update", 9), ("2.update", 5), ("3.update", 2)] {
            let save = std::fs::File::create(root.join(name)).unwrap();
            save.set_modified(now - hour * ago).unwrap();
        }
        assert_eq!(super::first_saved(&store), Some(now - hour * 9));
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::rename(&aside, &root).unwrap();
        // Nor from a damaged save, which opening the library sets aside.
        let damaged = root.join("00000000000000099999.update");
        std::fs::write(&damaged, "not a save").unwrap();
        let file = std::fs::File::options().write(true).open(&damaged).unwrap();
        file.set_modified(now + hour * 9999).unwrap();
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        assert!(!damaged.exists());
        assert!(brain.saved_before().unwrap() < now + hour);
        assert_eq!(brain.note(node).unwrap().unwrap(), "Edit 59");
    }

    #[cfg(unix)]
    #[test]
    fn a_checkpoint_that_could_not_clear_up_is_due_again() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, mut brain, _, node) = saved();
        let journal = dir.path().join("Commonplace/store/journal");
        const EVERY: usize = 6;
        let write = |brain: &mut PagedBrain| {
            for edit in 0..EVERY {
                brain.set_note(node, &format!("Edit {edit}")).unwrap();
            }
        };
        write(&mut brain);
        brain.idle_checkpoint().unwrap();
        write(&mut brain);
        let lock = |mode| {
            std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        lock(0o555);
        let failed = brain.idle_checkpoint();
        lock(0o755);
        assert!(failed.is_err());
        assert!(brain.checkpoint_due(EVERY));
        assert!(brain.saved_before().is_some());
        // The library itself is fine meanwhile.
        drop(brain.journal.pin_graph_history().unwrap());
        // It is still due after the library was closed.
        drop(brain);
        let library = dir.path().join("Commonplace");
        let mut brain = PagedBrain::open_library(&library, &dir.path().join("cache")).unwrap();
        assert!(brain.checkpoint_due(EVERY));
        // Not while another process is reading the files, a backup say.
        let other = std::fs::File::open(library.join("store/publish.lock")).unwrap();
        other.lock_shared().unwrap();
        assert!(!brain.idle_checkpoint().unwrap());
        assert!(brain.checkpoint_due(EVERY));
        other.unlock().unwrap();
        assert!(brain.idle_checkpoint().unwrap());
        assert!(!brain.checkpoint_due(EVERY));
        // An export puts the clean-up off, and then it is due as well.
        write(&mut brain);
        let pin = brain.journal.pin_graph_history().unwrap();
        brain.checkpoint().unwrap();
        assert!(!brain.checkpoint_due(EVERY));
        drop(pin);
        assert!(brain.checkpoint_due(EVERY));
        brain.idle_checkpoint().unwrap();
        assert!(!brain.checkpoint_due(EVERY));
        // The last kind of file it clears up is enough.
        drop(brain);
        let left = library.join("store/checkpoint-00000000000000000000.pending");
        std::fs::write(&left, "old").unwrap();
        let mut brain = PagedBrain::open_library(&library, &dir.path().join("cache")).unwrap();
        assert!(brain.checkpoint_due(EVERY));
        assert!(brain.idle_checkpoint().unwrap());
        assert!(!left.exists() && !brain.checkpoint_due(EVERY));
        // Tidying doesn't pass for a note being saved, even once no separate save is left.
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(90 * 86_400);
        write(&mut brain);
        for (path, _) in super::saves(&library.join("store")) {
            let save = std::fs::File::options().write(true).open(path).unwrap();
            save.set_modified(long_ago).unwrap();
        }
        for _ in 0..3 {
            brain.checkpoint().unwrap();
        }
        assert_eq!(super::saves(&library.join("store")).count(), 0);
        drop(brain);
        let brain = PagedBrain::open_library(&library, &dir.path().join("cache")).unwrap();
        let off = brain.saved_before().unwrap().duration_since(long_ago);
        assert!(off.is_ok_and(|off| off.as_secs() < 5));
    }

    #[test]
    fn rc36_cr251_001_restore_missing_link_once() {
        let (_dir, mut brain, reference, node) = saved();
        let work = reference.target.edition.work;
        brain.set_link(node, work, false).unwrap();
        assert_eq!(brain.backlink_count(work).unwrap(), 0);
        assert_eq!(
            brain
                .save_epub_capture(Place::default(), "Prose", &reference)
                .unwrap(),
            node
        );
        assert_eq!(brain.backlink_count(work).unwrap(), 1);
        assert!(
            !brain
                .update_epub_capture(node, "Prose", &reference)
                .unwrap()
        );
    }

    #[test]
    fn rc36_cr251_002_edit_preserves_capture_suppression() {
        let (dir, mut brain, _, node) = saved();
        let body = brain
            .note(node)
            .unwrap()
            .unwrap()
            .replace("Prose", "My note");
        assert!(brain.set_note(node, &body).unwrap());
        let other = brain
            .create_note_with_text(Place::default(), "Term :: Answer")
            .unwrap();
        drop(brain);
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        let due = brain.due_cards(4102444800, None).unwrap();
        assert_eq!(due.count, 1);
        assert_eq!(due.next.unwrap().key.node, other);
    }

    #[test]
    fn rc36_cr251_006_v8_rebuilds_missing_marks() {
        let (dir, mut brain, reference, _) = saved();
        let hash = &reference.target.media_sha256;
        assert_eq!(brain.epub_references_for_media(hash).unwrap().len(), 1);
        brain
            .view
            .execute("DELETE FROM epub_references", [])
            .unwrap();
        crate::projection::stamp_view(&brain.view, &brain.stamp_with_prefix(b"paged-outline-v8\0"))
            .unwrap();
        drop(brain);
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        assert_eq!(brain.epub_references_for_media(hash).unwrap().len(), 1);
    }
    use crate::pdf_reference::{
        ANCHOR_VERSION, CharSpan, PdfHighlightAnchor, PdfRect, PdfSourceDisplay,
        PdfSourceReference, PdfSourceTarget, RECORD_VERSION as PDF_VERSION, TEXT_LAYER_VERSION,
    };
    fn sample_reference(edition: crate::library::EditionKey, quote: &str) -> PdfSourceReference {
        let crop = PdfRect {
            left: 36.0,
            bottom: 36.0,
            right: 576.0,
            top: 756.0,
        };
        PdfSourceReference {
            version: PDF_VERSION,
            target: PdfSourceTarget {
                edition,
                media_sha256: "a".repeat(64),
                page_index: 0,
            },
            display: PdfSourceDisplay {
                title: "Along the Estuary".into(),
                credits: "Mira Rao".into(),
                page_label: Some("12".into()),
                page_count: Some(96),
                quote: Some(quote.to_owned()),
            },
            anchor: Some(PdfHighlightAnchor {
                anchor_version: ANCHOR_VERSION,
                text_layer_version: TEXT_LAYER_VERSION,
                crop,
                rotation: 0,
                rects: vec![PdfRect {
                    left: 10.0,
                    bottom: 200.0,
                    right: 140.0,
                    top: 212.0,
                }],
                char_span: Some(CharSpan {
                    start: 0,
                    end: quote.len() as u32,
                }),
                char_spans: Vec::new(),
                exact_quote: quote.to_owned(),
                prefix: String::new(),
                suffix: String::new(),
            }),
        }
    }

    #[test]
    fn rc36_cr251_003_pdf_edit_clears_old_cards() {
        let (_dir, mut brain, edition, _) = setup();
        let node = brain
            .create_note_with_text(Place::default(), "Term :: Answer")
            .unwrap();
        assert_eq!(brain.due_cards(4102444800, None).unwrap().count, 1);
        let reference = sample_reference(edition, "Quote");
        assert!(
            brain
                .update_pdf_capture(node, "Corrected", &reference)
                .unwrap()
        );
        assert_eq!(brain.due_cards(4102444800, None).unwrap().count, 0);
    }
}
