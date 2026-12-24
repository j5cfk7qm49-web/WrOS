//! Session 15 adapter: pin a [`PagedBrain`] revision, populate
//! [`ExportSupplement`], and run [`crate::graph::markdown`] export.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(target_os = "linux")]
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::graph::edges::EdgeState;
use crate::graph::fields::{EntryId, FieldCommand, FieldStore, TaxonomyView};
use crate::graph::items::{ItemGraph, ItemStatus};
use crate::graph::markdown::{
    ExpectedFolder, ExportConsent, ExportError, ExportOptions, ExportReport, ExportSupplement,
    FolderIdentity, SourceCitation, export_markdown_with_options_tracking_commit,
};
use crate::graph::projection::{
    Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead, Projection, ProjectionError,
    ReferenceProjection, Revision,
};
use crate::graph::publication::{Domain, History};
use crate::graph::query::CancelHandle;
use crate::graph::taxonomy::{Relation, TagId, TaxonomyState, TypeId};
use crate::graph::{LibraryId, Lifecycle, OperationId};
use crate::library::{Edition, EditionKey};
use crate::model::{NodeId, OpId};
use crate::pdf_reference::{ParsedNote, PdfSourceReference, parse_note_body};
use crate::review::{CardKey, cards_for_text};
use crate::storage::GraphHistoryPin;

use super::PagedBrain;

/// A pinned Brain revision ready to render and publish to Markdown, including
/// on a background thread without holding `&mut PagedBrain` or mutating Loro.
pub struct PreparedMarkdownExport {
    /// The revision pinned when the export was prepared, read only when the
    /// export runs, so preparing never waits on the whole history.
    history: GraphHistoryPin,
    #[cfg(not(target_os = "linux"))]
    output_dir: PathBuf,
    options: ExportOptions,
    #[cfg(target_os = "linux")]
    anchor: BoundFolder,
}

impl PreparedMarkdownExport {
    /// Render the pinned revision and publish it atomically to `output_dir`.
    ///
    /// On Linux the files are written through the folder that was checked
    /// when the export was prepared, so moving or relinking a parent folder
    /// in between cannot send them anywhere else.
    pub fn run(self, cancel: &CancelHandle) -> Result<ExportReport, ExportError> {
        self.run_tracking_commit(cancel, None)
    }

    /// Like [`Self::run`], setting `committing` to `true` immediately before
    /// the atomic `LATEST.txt` rename (the commit point).
    pub fn run_tracking_commit(
        self,
        cancel: &CancelHandle,
        committing: Option<&AtomicBool>,
    ) -> Result<ExportReport, ExportError> {
        check_cancel(cancel)?;
        let history = self
            .history
            .read(&|| cancel.is_cancelled())
            .map_err(|err| ExportError::Projection(ProjectionError::Index(err.to_string())))?
            .ok_or(ExportError::Cancelled)?;
        check_cancel(cancel)?;
        let (projection, supplement) = build_projection_and_supplement(&history, cancel)?;
        check_cancel(cancel)?;
        let read = projection.open_read().map_err(ExportError::Projection)?;
        #[cfg(target_os = "linux")]
        {
            let (bound, resolved_consent) = self
                .anchor
                .descend_with_consent(self.options.consent.as_ref())?;
            let mut options = self.options;
            options.consent = resolved_consent;
            let mut report = export_markdown_with_options_tracking_commit(
                &read,
                &bound.destination(),
                &options,
                &supplement,
                cancel,
                committing,
            )
            .map_err(|err| bound.describe_error(err))?;
            report.published_dir = bound.real_path(&report.published_dir);
            Ok(report)
        }
        #[cfg(not(target_os = "linux"))]
        export_markdown_with_options_tracking_commit(
            &read,
            &self.output_dir,
            &self.options,
            &supplement,
            cancel,
            committing,
        )
    }
}

/// The deepest existing folder above an export destination, held open with
/// every path component opened without following links, plus the rest of
/// the destination below it.
#[cfg(target_os = "linux")]
struct BoundFolder {
    folder: fs::File,
    /// The checked path of `folder`, shown in place of its descriptor path.
    folder_path: PathBuf,
    /// The destination's remaining components below `folder`, never empty.
    /// After [`BoundFolder::descend`] `folder` is the destination itself and
    /// this is `.`.
    rest: PathBuf,
    forbidden: Vec<PathBuf>,
}

#[cfg(target_os = "linux")]
impl BoundFolder {
    /// Open the deepest existing folder above `normalized` (an absolute path
    /// with links in its existing part already resolved), refusing any link
    /// on the way, and check that what was opened is still allowed.
    fn open(normalized: &Path, forbidden_roots: &[&Path]) -> Result<Self, ExportError> {
        let invalid = |reason: &str| {
            ExportError::InvalidDestination(format!(
                "Export destination '{}' {reason}",
                normalized.display()
            ))
        };
        let parent = normalized
            .parent()
            .ok_or_else(|| invalid("needs a parent folder"))?;
        let leaf = normalized
            .file_name()
            .ok_or_else(|| invalid("needs a valid folder name"))?;
        let mut folder = open_dir_no_follow(Path::new("/"))?;
        let mut folder_path = PathBuf::from("/");
        let mut rest = PathBuf::new();
        for component in parent.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) if rest.as_os_str().is_empty() => {
                    let next = fd_path(&folder).join(name);
                    match open_ancestor(&next) {
                        Ok(opened) => {
                            folder = opened;
                            folder_path.push(name);
                        }
                        Err(err) if err.kind() == io::ErrorKind::NotFound => rest.push(name),
                        Err(err) if is_link_or_file(&err) => {
                            return Err(invalid("has a link or a file where a folder should be"));
                        }
                        Err(err) => return Err(ExportError::Io(err)),
                    }
                }
                Component::Normal(name) => rest.push(name),
                _ => return Err(invalid("is not a plain folder path")),
            }
        }
        rest.push(leaf);

        // Check the folder actually held open, as the kernel names it now.
        let held = fs::read_link(fd_path(&folder))?;
        validate_export_destination(&held.join(&rest), forbidden_roots)?;
        if held != folder_path {
            return Err(invalid("changed while it was being checked"));
        }
        Ok(Self {
            folder,
            folder_path,
            rest,
            forbidden: forbidden_roots
                .iter()
                .map(|path| path.to_path_buf())
                .collect(),
        })
    }

    /// Create and open each missing folder below the held one, again
    /// without following links, and hold the destination folder itself, so
    /// replacing any folder on the path afterwards cannot redirect the export.
    ///
    /// When `consent` is present, verifies the destination folder matches the
    /// exact folder identity (or absence) recorded when the writer chose it.
    fn descend_with_consent(
        &self,
        consent: Option<&ExportConsent>,
    ) -> Result<(Self, Option<ExportConsent>), ExportError> {
        let forbidden: Vec<_> = self.forbidden.iter().map(PathBuf::as_path).collect();
        let held = fs::read_link(fd_path(&self.folder))?;
        validate_export_destination(&held.join(&self.rest), &forbidden)?;
        let mut folder = self.folder.try_clone()?;
        let mut folder_path = self.folder_path.clone();
        let mut components: Vec<_> = self.rest.components().collect();
        let leaf = components.pop();
        for component in components {
            let Component::Normal(name) = component else {
                return Err(self.invalid("is not a plain folder path"));
            };
            let next = fd_path(&folder).join(name);
            match fs::create_dir(&next) {
                Ok(()) => open_dir_no_follow(&fd_path(&folder).join("."))?.sync_all()?,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(ExportError::Io(err)),
            }
            folder = match open_dir_no_follow(&next) {
                Ok(opened) => opened,
                Err(err) if is_link_or_file(&err) => {
                    return Err(self.invalid("has a link or a file where a folder should be"));
                }
                Err(err) => return Err(ExportError::Io(err)),
            };
            folder_path.push(name);
        }
        let Some(Component::Normal(leaf)) = leaf else {
            return Err(self.invalid("needs a valid folder name"));
        };
        let parent = fd_path(&folder);
        validate_export_destination(&fs::read_link(&parent)?.join(leaf), &forbidden)?;
        let next = parent.join(leaf);
        let name = leaf
            .to_str()
            .ok_or_else(|| self.invalid("needs a valid folder name"))?;
        let display_dest = self.real_path(&self.destination());

        let (destination, resolved_consent) = match consent {
            Some(c) if c.folder == ExpectedFolder::Missing => {
                if next.symlink_metadata().is_ok()
                    || crate::graph::markdown::has_marked_backup(&parent, name)?
                {
                    return Err(crate::graph::markdown::replaced_after_choice_error(
                        &display_dest,
                    ));
                }
                match fs::create_dir(&next) {
                    Ok(()) => open_dir_no_follow(&fd_path(&folder).join("."))?.sync_all()?,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(crate::graph::markdown::replaced_after_choice_error(
                            &display_dest,
                        ));
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                }
                let opened = match open_dir_no_follow(&next) {
                    Ok(opened) => opened,
                    Err(err) if is_link_or_file(&err) => {
                        return Err(self.invalid("is a link or a file, not a folder"));
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                };
                let new_id = FolderIdentity::from_metadata(&opened.metadata()?);
                (
                    opened,
                    Some(ExportConsent {
                        folder: ExpectedFolder::Identity(new_id),
                        latest: c.latest.clone(),
                    }),
                )
            }
            Some(c) => {
                let ExpectedFolder::Identity(expected_id) = c.folder else {
                    unreachable!("Missing handled above");
                };
                crate::graph::markdown::recover_interrupted_swap_matching(
                    &parent,
                    name,
                    &next,
                    Some(expected_id),
                )?;
                let opened = match open_dir_no_follow(&next) {
                    Ok(opened) => opened,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        return Err(crate::graph::markdown::replaced_after_choice_error(
                            &display_dest,
                        ));
                    }
                    Err(err) if is_link_or_file(&err) => {
                        return Err(self.invalid("is a link or a file, not a folder"));
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                };
                if FolderIdentity::from_metadata(&opened.metadata()?) != expected_id {
                    return Err(crate::graph::markdown::replaced_after_choice_error(
                        &display_dest,
                    ));
                }
                (opened, Some(c.clone()))
            }
            None => {
                // An export interrupted in the older layout may have moved the
                // destination aside; put it back before creating an empty one.
                crate::graph::markdown::recover_interrupted_swap(&parent, name, &next)?;
                match fs::create_dir(&next) {
                    Ok(()) => open_dir_no_follow(&fd_path(&folder).join("."))?.sync_all()?,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(err) => return Err(ExportError::Io(err)),
                }
                let opened = match open_dir_no_follow(&next) {
                    Ok(opened) => opened,
                    Err(err) if is_link_or_file(&err) => {
                        return Err(self.invalid("is a link or a file, not a folder"));
                    }
                    Err(err) => return Err(ExportError::Io(err)),
                };
                (opened, None)
            }
        };
        validate_export_destination(&fs::read_link(fd_path(&destination))?, &forbidden)?;
        folder_path.push(leaf);
        Ok((
            Self {
                folder: destination,
                folder_path,
                rest: PathBuf::from("."),
                forbidden: self.forbidden.clone(),
            },
            resolved_consent,
        ))
    }

    fn invalid(&self, reason: &str) -> ExportError {
        ExportError::InvalidDestination(format!(
            "Export destination '{}' {reason}",
            self.real_path(&self.destination()).display()
        ))
    }

    /// The destination as a path through the held folder.
    fn destination(&self) -> PathBuf {
        fd_path(&self.folder).join(&self.rest)
    }

    /// Turn a path through the held folder back into a real path, naming
    /// where the held folder is now: if it was moved, that is its new name,
    /// not the one it had when it was checked.
    fn real_path(&self, path: &Path) -> PathBuf {
        let folder = self.current_folder_path();
        match path.strip_prefix(fd_path(&self.folder)) {
            Ok(below) if below.as_os_str().is_empty() => folder,
            Ok(below) => folder.join(below),
            Err(_) => path.to_path_buf(),
        }
    }

    /// The held folder's current path as the kernel reports it, or the
    /// checked path when it can no longer be named (for example after the
    /// folder was deleted).
    fn current_folder_path(&self) -> PathBuf {
        match fs::read_link(fd_path(&self.folder)) {
            Ok(current)
                if current.is_absolute()
                    && !current
                        .as_os_str()
                        .as_encoded_bytes()
                        .ends_with(b" (deleted)") =>
            {
                current
            }
            _ => self.folder_path.clone(),
        }
    }

    fn describe_error(&self, err: ExportError) -> ExportError {
        match err {
            ExportError::InvalidDestination(message) => {
                let through = fd_path(&self.folder);
                let real = self.folder_path.display().to_string();
                let message = message
                    .replace(&through.join(".").display().to_string(), &real)
                    .replace(&through.display().to_string(), &real);
                ExportError::InvalidDestination(message)
            }
            other => other,
        }
    }
}

#[cfg(target_os = "linux")]
fn open_ancestor(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

#[cfg(target_os = "linux")]
fn open_dir_no_follow(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

/// Opening a link or a file with `O_DIRECTORY | O_NOFOLLOW` fails with one of
/// these, depending on what is there.
#[cfg(target_os = "linux")]
fn is_link_or_file(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
}

#[cfg(target_os = "linux")]
fn fd_path(folder: &fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    Path::new("/proc/self/fd").join(folder.as_raw_fd().to_string())
}

impl PagedBrain {
    /// Pin the current committed revision and validate `output_dir` so the
    /// export can run synchronously or on a background thread. The history is
    /// read when the export runs, not here. `also_forbidden` names folders the
    /// caller protects too, such as an open project, which the export refuses
    /// to write in, above, or into, as it does the library itself.
    pub fn prepare_markdown_export(
        &mut self,
        output_dir: &Path,
        options: &ExportOptions,
        also_forbidden: &[&Path],
    ) -> Result<PreparedMarkdownExport, ExportError> {
        let mut forbidden: Vec<PathBuf> = vec![self.store_root.clone()];
        if let Some(root) = &self.library_root {
            forbidden.push(root.clone());
            forbidden.push(root.join("store"));
            forbidden.push(root.join("files"));
        }
        forbidden.extend(also_forbidden.iter().map(|root| root.to_path_buf()));
        let forbidden_refs: Vec<&Path> = forbidden.iter().map(PathBuf::as_path).collect();
        validate_export_destination(output_dir, &forbidden_refs)?;
        #[cfg(target_os = "linux")]
        let anchor = BoundFolder::open(&normalize_path(output_dir)?, &forbidden_refs)?;

        let history = self
            .journal
            .pin_graph_history()
            .map_err(|err| ExportError::Projection(ProjectionError::Index(err.to_string())))?;

        Ok(PreparedMarkdownExport {
            history,
            #[cfg(not(target_os = "linux"))]
            output_dir: output_dir.to_path_buf(),
            options: options.clone(),
            #[cfg(target_os = "linux")]
            anchor,
        })
    }

    /// Export a pinned revision of this Brain library to `output_dir` as
    /// readable Markdown with stable anchors and supplemental metadata.
    pub fn export_markdown(
        &mut self,
        output_dir: &Path,
        options: &ExportOptions,
        cancel: &CancelHandle,
    ) -> Result<ExportReport, ExportError> {
        check_cancel(cancel)?;
        let prepared = self.prepare_markdown_export(output_dir, options, &[])?;
        prepared.run(cancel)
    }
}

/// Refuse any destination that is empty, is an existing non-directory file, or
/// is equal to, inside, or above any protected directory in `forbidden_roots`.
pub fn validate_export_destination(
    destination: &Path,
    forbidden_roots: &[&Path],
) -> Result<(), ExportError> {
    if destination.as_os_str().is_empty() {
        return Err(ExportError::InvalidDestination(
            "Export destination path is empty".into(),
        ));
    }
    if destination.exists() && !destination.is_dir() {
        return Err(ExportError::InvalidDestination(format!(
            "Export destination '{}' exists and is not a directory",
            destination.display()
        )));
    }
    let normalized_dest = normalize_path(destination)?;
    for forbidden in forbidden_roots {
        if forbidden.as_os_str().is_empty() {
            continue;
        }
        let normalized_forbidden = normalize_path(forbidden)?;
        if normalized_dest.starts_with(&normalized_forbidden)
            || normalized_forbidden.starts_with(&normalized_dest)
        {
            return Err(ExportError::InvalidDestination(format!(
                "Export destination '{}' overlaps protected folder '{}'",
                destination.display(),
                forbidden.display()
            )));
        }
    }
    Ok(())
}

/// The folder an export to `destination` would write to, resolved the way
/// [`PagedBrain::prepare_markdown_export`] resolves it, so a check made on it
/// (such as whether it holds an earlier export) is a check on that folder.
pub fn resolve_export_destination(destination: &Path) -> Result<PathBuf, ExportError> {
    normalize_path(destination)
}

/// Normalize a path by resolving the deepest existing ancestor through
/// `fs::canonicalize` and lexically folding any remaining components.
fn normalize_path(path: &Path) -> Result<PathBuf, ExportError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                match resolved.symlink_metadata() {
                    Ok(info) if info.is_symlink() => resolved = resolved.canonicalize()?,
                    Ok(_) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err.into()),
                }
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    Ok(resolved)
}

struct ExportTaxonomyView<'a> {
    taxonomy: &'a TaxonomyState,
    items: &'a ItemGraph,
}

impl TaxonomyView for ExportTaxonomyView<'_> {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.taxonomy.effective_types(item).into_iter().collect()
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        self.taxonomy
            .type_definition(ty)
            .is_some_and(|def| def.lifecycle == Lifecycle::Live)
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        matches!(
            self.items.status(item),
            ItemStatus::Live | ItemStatus::Unfiled
        )
    }
}

fn check_cancel(cancel: &CancelHandle) -> Result<(), ExportError> {
    if cancel.is_cancelled() {
        Err(ExportError::Cancelled)
    } else {
        Ok(())
    }
}

fn build_projection_and_supplement(
    history: &History,
    cancel: &CancelHandle,
) -> Result<(ReferenceProjection, ExportSupplement), ExportError> {
    check_cancel(cancel)?;
    let snapshot = history.v1_snapshot().map_err(|err| {
        ExportError::Projection(ProjectionError::Index(format!(
            "v1 snapshot failed: {err:?}"
        )))
    })?;
    let lift = snapshot.lift_legacy();

    check_cancel(cancel)?;
    let items = ItemGraph::replay(history).map_err(|err| {
        ExportError::Projection(ProjectionError::Index(format!("item replay failed: {err}")))
    })?;
    check_cancel(cancel)?;
    let edges = EdgeState::replay_history(history).map_err(|err| {
        ExportError::Projection(ProjectionError::Index(format!("edge replay failed: {err}")))
    })?;

    check_cancel(cancel)?;
    let mut taxonomy = TaxonomyState::from_legacy_lift(&lift);
    taxonomy.apply_history_commands(history).map_err(|err| {
        ExportError::Projection(ProjectionError::Index(format!(
            "taxonomy replay failed: {err}"
        )))
    })?;

    check_cancel(cancel)?;
    let mut fields = FieldStore::from_legacy_lift(&lift);
    let mut field_ids = BTreeSet::new();
    let mut entry_ids: BTreeSet<EntryId> = BTreeSet::new();

    for &(_owner, field) in lift.fields.keys() {
        field_ids.insert(field);
    }
    for &entry_id in lift.entries.keys() {
        entry_ids.insert(entry_id);
    }

    for (&cmd_id, command) in &history.commands {
        if history.graph_pending.contains(&cmd_id) {
            continue;
        }
        let origin = OperationId::Graph(cmd_id);
        for subchange in &command.changes {
            if subchange.domain != Domain::Fields {
                continue;
            }
            let decoded = FieldCommand::decode(subchange).map_err(|err| {
                ExportError::Projection(ProjectionError::Index(format!(
                    "field decode failed: {err}"
                )))
            })?;
            match &decoded {
                FieldCommand::DefineField { definition, .. } => {
                    field_ids.insert(definition.id);
                }
                FieldCommand::RetireField { field, .. }
                | FieldCommand::AddChoice { field, .. }
                | FieldCommand::RetireChoice { field, .. }
                | FieldCommand::UnbindField { field, .. } => {
                    field_ids.insert(*field);
                }
                FieldCommand::BindField { binding, .. } => {
                    field_ids.insert(binding.field);
                }
                FieldCommand::SetEntry { id, field, .. } => {
                    field_ids.insert(*field);
                    entry_ids.insert(*id);
                }
            }
            fields.apply_command(origin, &decoded);
        }
    }

    check_cancel(cancel)?;
    let library = history.library_or_derived().unwrap_or(LibraryId(0));
    let revision = Revision {
        library,
        frontier: history.tips().clone(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };

    let mut facts = Vec::new();
    for (&id, item) in items.items() {
        let status = items.status(id);
        if status == ItemStatus::Missing {
            continue;
        }
        let mut rendered = item.clone();
        rendered.body = visible_body(&item.body);
        facts.push(FactChange::Item(
            id,
            Some(ItemRead {
                status,
                item: Some(rendered),
            }),
        ));
    }
    for (&id, placement) in items.placements() {
        facts.push(FactChange::Placement(id, Some(placement.clone())));
    }
    for (&id, record) in edges.edges() {
        facts.push(FactChange::Edge(id, Some(record.clone())));
    }
    for (id, def) in taxonomy.type_definitions() {
        facts.push(FactChange::Type(id, Some(def)));
    }
    for (id, def) in taxonomy.tag_definitions() {
        facts.push(FactChange::Tag(id, Some(def)));
    }
    for (id, assignment) in taxonomy.assignments() {
        facts.push(FactChange::Assignment(id, Some(assignment)));
    }
    for &field_id in &field_ids {
        if let Some(def) = fields.definition(field_id) {
            facts.push(FactChange::Field(field_id, Some(def)));
        }
    }

    let taxonomy_view = ExportTaxonomyView {
        taxonomy: &taxonomy,
        items: &items,
    };
    let mut emitted_bindings = BTreeSet::new();
    for &item_id in items.items().keys() {
        for read in fields.field_reads(&taxonomy_view, item_id) {
            for binding in read.bindings {
                if emitted_bindings.insert((binding.owner, binding.field)) {
                    facts.push(FactChange::Binding(
                        binding.owner,
                        binding.field,
                        Some(binding),
                    ));
                }
            }
            if !read.validation.agreed.is_empty() || !read.validation.diagnostics.is_empty() {
                facts.push(FactChange::FieldValidation(
                    item_id,
                    read.definition.id,
                    Some(read.validation),
                ));
            }
        }
    }
    for &entry_id in &entry_ids {
        if let Some(entry) = fields.entry(entry_id) {
            facts.push(FactChange::Entry(entry_id, Some(entry)));
        }
    }
    let editions: BTreeMap<EditionKey, Edition> = snapshot
        .library_editions()
        .map(|(k, e)| (k, e.clone()))
        .collect();
    for (&key, edition) in &editions {
        facts.push(FactChange::Edition(key, Some(edition.clone())));
    }
    for (&node, item) in items.items() {
        let fallback;
        let cards = match snapshot.saved_cards(node) {
            Some(saved) => saved,
            None => {
                fallback = cards_for_text(&item.body, &[], initial_card_identity(node));
                &fallback
            }
        };
        for card in cards {
            let key = CardKey { node, id: card.id };
            facts.push(FactChange::Card(key, Some(card.clone())));
        }
    }
    for (op_id, review) in snapshot.review_events() {
        if review.is_valid() {
            facts.push(FactChange::Review(op_id, Box::new(*review)));
        }
    }
    for (&node, def) in fields.saved_queries() {
        facts.push(FactChange::SavedQuery(node, Some(def.clone())));
    }

    check_cancel(cancel)?;
    let mut projection = ReferenceProjection::new(revision.clone());
    projection
        .apply_delta(&Delta {
            from: revision.clone(),
            to: revision,
            changes: facts,
        })
        .map_err(ExportError::Projection)?;

    check_cancel(cancel)?;
    let supplement = build_supplement(&items, &edges, &taxonomy, &fields, &editions);
    Ok((projection, supplement))
}

fn visible_body(body: &str) -> String {
    use crate::epub_reference::{self, ParsedEpubNote};
    match parse_note_body(body) {
        ParsedNote::Valid { visible_text, .. } | ParsedNote::Invalid { visible_text, .. } => {
            visible_text
        }
        ParsedNote::Plain(text) => match epub_reference::parse_note_body(&text) {
            ParsedEpubNote::Valid { visible_text, .. }
            | ParsedEpubNote::Invalid { visible_text, .. } => visible_text,
            ParsedEpubNote::Plain(text) => text,
        },
    }
}

fn build_supplement(
    items: &ItemGraph,
    edges: &EdgeState,
    taxonomy: &TaxonomyState,
    fields: &FieldStore,
    editions: &BTreeMap<EditionKey, Edition>,
) -> ExportSupplement {
    let mut supplement = ExportSupplement {
        unfiled_roots: items.unfiled_roots().to_vec(),
        ..Default::default()
    };

    for (creation, named) in edges.named_kinds() {
        if let Some(label) = named.label()
            && !label.trim().is_empty()
        {
            supplement.named_kinds.insert(creation, label.to_owned());
        }
    }

    let mut tag_sets: BTreeMap<NodeId, BTreeSet<TagId>> = BTreeMap::new();
    for assignment in taxonomy.assignments().into_values() {
        if assignment.lifecycle != Lifecycle::Live {
            continue;
        }
        if let Relation::TagMembership { item, tag } = assignment.relation {
            tag_sets.entry(item).or_default().insert(tag);
        }
    }
    for (item, tags) in tag_sets {
        supplement.tags.insert(item, tags.into_iter().collect());
    }

    let mut editions_by_work: BTreeMap<NodeId, &Edition> = BTreeMap::new();
    for (key, edition) in editions {
        editions_by_work.entry(key.work).or_insert(edition);
    }

    for (&node, item) in items.items() {
        if items.status(node) != ItemStatus::Live
            && let Some(title) = first_non_empty_line(&visible_body(&item.body))
        {
            supplement.last_known_titles.insert(node, title);
        }

        match parse_note_body(&item.body) {
            ParsedNote::Valid { reference, .. } => {
                let citation = pdf_source_citation(&reference, editions);
                supplement.sources.insert(node, citation);
            }
            ParsedNote::Invalid { reason, .. } => {
                supplement.sources.insert(
                    node,
                    SourceCitation {
                        unavailable_reason: Some(reason),
                        ..Default::default()
                    },
                );
            }
            ParsedNote::Plain(_) => {
                use crate::epub_reference::{self, ParsedEpubNote};
                match epub_reference::parse_note_body(&item.body) {
                    ParsedEpubNote::Valid { reference, .. } => {
                        let mut source = editions
                            .get(&reference.target.edition)
                            .map(SourceCitation::from_edition)
                            .unwrap_or_default();
                        if source.title.is_none() && !reference.display.title.trim().is_empty() {
                            source.title = Some(reference.display.title);
                        }
                        if source.author.is_none() && !reference.display.credits.trim().is_empty() {
                            source.author = Some(reference.display.credits);
                        }
                        source.locator = reference
                            .display
                            .section
                            .or(Some(reference.locator.start.href));
                        supplement.sources.insert(node, source);
                        continue;
                    }
                    ParsedEpubNote::Invalid { reason, .. } => {
                        supplement.sources.insert(
                            node,
                            SourceCitation {
                                unavailable_reason: Some(reason),
                                ..Default::default()
                            },
                        );
                        continue;
                    }
                    ParsedEpubNote::Plain(_) => {}
                }
                if let Some(edition) = editions_by_work.get(&node) {
                    supplement
                        .sources
                        .insert(node, SourceCitation::from_edition(edition));
                }
            }
        }
    }

    for (&node, def) in fields.saved_queries() {
        supplement.saved_queries.insert(node, def.clone());
    }

    supplement
}

fn pdf_source_citation(
    reference: &PdfSourceReference,
    editions: &BTreeMap<EditionKey, Edition>,
) -> SourceCitation {
    let mut citation = editions
        .get(&reference.target.edition)
        .map(SourceCitation::from_edition)
        .unwrap_or_default();

    if citation.title.is_none() {
        let title = reference.display.title.trim();
        if !title.is_empty() {
            citation.title = Some(title.to_owned());
        }
    }
    if citation.author.is_none() {
        let credits = reference.display.credits.trim();
        if !credits.is_empty() {
            citation.author = Some(credits.to_owned());
        }
    }

    let page_num = reference.target.page_index.saturating_add(1);
    let file_page = match reference.display.page_count {
        Some(count) => format!("File page {page_num} of {count}"),
        None => format!("File page {page_num}"),
    };
    let locator = match reference
        .display
        .page_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(label) => format!("PDF page label {label} ({file_page})"),
        None => file_page,
    };
    citation.locator = Some(locator);

    // The visible note body already contains the quoted lines.
    citation
}

fn first_non_empty_line(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn initial_card_identity(node: NodeId) -> OpId {
    match node {
        NodeId::Note(id) => id,
        _ => OpId {
            clock: 0,
            device: 0,
        },
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::graph::markdown::{LATEST_FILENAME, latest_markdown_export, publish_test_hooks};
    use crate::model::Place;

    /// Every file below `dir` with its contents, so a test can show nothing
    /// in it changed.
    fn snapshot(dir: &Path) -> io::Result<BTreeMap<PathBuf, Vec<u8>>> {
        let mut files = BTreeMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in fs::read_dir(&current)? {
                let path = entry?.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let below = path.strip_prefix(dir).map_err(io::Error::other)?;
                    files.insert(below.to_path_buf(), fs::read(&path)?);
                }
            }
        }
        Ok(files)
    }

    #[test]
    fn rc36_cr253_011_search_only_ancestor() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ancestor = dir.path().join("search");
        let dest = ancestor.join("out");
        fs::create_dir_all(&dest).unwrap();
        let mut brain = PagedBrain::open(&dir.path().join("store"), 1).unwrap();
        brain
            .create_note_with_text(Place::default(), "Example")
            .unwrap();
        fs::set_permissions(&ancestor, fs::Permissions::from_mode(0o111)).unwrap();
        let result =
            brain.export_markdown(&dest, &ExportOptions::default(), &CancelHandle::default());
        fs::set_permissions(&ancestor, fs::Permissions::from_mode(0o700)).unwrap();
        result.unwrap();
    }

    #[test]
    fn rc36_cr253_012_follow_link_before_parent() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("Archive");
        fs::create_dir_all(archive.join("sub")).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(archive.join("sub"), &link).unwrap();
        assert_eq!(
            resolve_export_destination(&link.join("../out")).unwrap(),
            archive.join("out")
        );
    }

    #[test]
    fn rc36_cr253_026_derived_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut brain = PagedBrain::open(&dir.path().join("store"), 1).unwrap();
        brain
            .create_note_with_text(Place::default(), "Example")
            .unwrap();
        let expected = brain
            .journal
            .graph_history()
            .unwrap()
            .library_or_derived()
            .unwrap();
        let report = brain
            .export_markdown(
                &dir.path().join("out"),
                &ExportOptions::default(),
                &CancelHandle::default(),
            )
            .unwrap();
        assert_eq!(report.revision.library, expected);
    }

    #[test]
    fn rc36_cr253_031_parent_moves_after_preparation() {
        for protected in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut brain = PagedBrain::open(&dir.path().join("store"), 1).unwrap();
            brain
                .create_note_with_text(Place::default(), "Example")
                .unwrap();
            let project = dir.path().join("project");
            let parent = dir.path().join("parent");
            fs::create_dir(&project).unwrap();
            fs::create_dir(&parent).unwrap();
            let prepared = brain
                .prepare_markdown_export(
                    &parent.join("sub/out"),
                    &ExportOptions::default(),
                    &[&project],
                )
                .unwrap();
            let moved = if protected {
                project.join("moved")
            } else {
                dir.path().join("moved")
            };
            fs::rename(parent, &moved).unwrap();
            let result = prepared.run(&CancelHandle::default());
            assert_eq!(result.is_err(), protected);
            assert_eq!(moved.join("sub").exists(), !protected);
        }
    }

    #[test]
    fn rc36_cr253_002_readable_sources() {
        use crate::epub_reference::{
            EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget,
            EpubSpan, LOCATOR_VERSION, RECORD_VERSION,
        };
        use crate::library::bibliography_for_work;
        use crate::model::Builtin;
        use crate::pdf_reference::{PdfSourceDisplay, PdfSourceTarget};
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

        let dir = tempfile::tempdir().unwrap();
        let mut brain = PagedBrain::open(&dir.path().join("store"), 1).unwrap();
        let edition_key = brain
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Tides", &[]),
                    1700000000,
                ),
            )
            .unwrap();
        let pdf_ref = PdfSourceReference {
            version: crate::pdf_reference::RECORD_VERSION,
            target: PdfSourceTarget {
                edition: edition_key,
                media_sha256: "a".repeat(64),
                page_index: 41,
            },
            display: PdfSourceDisplay {
                title: "Field Notes on Tidal Marshes".to_owned(),
                credits: "R. Mercer".to_owned(),
                page_label: Some("42".to_owned()),
                page_count: Some(210),
                quote: Some("Spartina roots hold the upper bank together.".to_owned()),
            },
            anchor: None,
        };

        brain
            .save_pdf_capture(Place::default(), "PDF prose", &pdf_ref)
            .unwrap();
        let epub = highlight(
            edition_key,
            &"b".repeat(64),
            "Sea grass.",
            "00000000000000a1",
        );
        brain
            .save_epub_capture(Place::default(), "EPUB prose", &epub)
            .unwrap();
        let report = brain
            .export_markdown(
                &dir.path().join("out"),
                &ExportOptions::default(),
                &CancelHandle::default(),
            )
            .unwrap();
        let text = snapshot(&report.published_dir)
            .unwrap()
            .into_iter()
            .filter(|(path, _)| path.extension().is_some_and(|e| e == "md"))
            .map(|(_, bytes)| String::from_utf8(bytes).unwrap())
            .collect::<String>();
        assert!(!text.contains("[wros-pdf-source") && !text.contains("[wros-epub-source"));
        assert_eq!(text.matches("Spartina roots").count(), 1);
        assert_eq!(text.matches("Sea grass.").count(), 1);
        assert!(text.contains("Section 1"));
    }

    #[test]
    fn a_destination_swapped_for_a_link_during_publication_is_not_followed() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        brain
            .create_note_with_text(Place::default(), "Stay where I was sent")
            .unwrap();
        let cancel = CancelHandle::default();
        let options = ExportOptions::default();

        // Two earlier exports: the chosen folder, and another folder whose
        // files must stay as they are.
        let dest = dir.path().join("out");
        let elsewhere = dir.path().join("elsewhere");
        brain.export_markdown(&dest, &options, &cancel).unwrap();
        brain
            .export_markdown(&elsewhere, &options, &cancel)
            .unwrap();
        let before = snapshot(&elsewhere).unwrap();

        // While the next export publishes, another process moves the chosen
        // folder away and puts a link to the other export in its place.
        let moved = dir.path().join("out-moved");
        let (from, to, link_to) = (dest.clone(), moved.clone(), elsewhere.clone());
        publish_test_hooks::set_before_commit(move |_| {
            fs::rename(&from, &to).unwrap();
            std::os::unix::fs::symlink(&link_to, &from).unwrap();
        });
        let report = brain.export_markdown(&dest, &options, &cancel).unwrap();

        assert_eq!(
            snapshot(&elsewhere).unwrap(),
            before,
            "the export must not write into or clean up the linked folder"
        );
        let latest = latest_markdown_export(&moved).unwrap().unwrap();
        assert_eq!(report.published_dir, fs::canonicalize(&latest).unwrap());
        assert!(moved.join(LATEST_FILENAME).is_file());
    }

    #[test]
    fn r129_f4_prepared_export_refuses_swapped_destination_folder_same_latest() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        brain
            .create_note_with_text(Place::default(), "Note A")
            .unwrap();
        let cancel = CancelHandle::default();
        let dest = dir.path().join("out");
        let other = dir.path().join("other");

        // Publish export-0001 into both `dest` and `other`.
        brain
            .export_markdown(&dest, &ExportOptions::default(), &cancel)
            .unwrap();
        brain
            .export_markdown(&other, &ExportOptions::default(), &cancel)
            .unwrap();
        let other_before = snapshot(&other).unwrap();

        // Inspect `dest` once and record consent.
        let crate::graph::markdown::DestinationCheck::NeedsConfirm(consent) =
            crate::graph::markdown::inspect_export_destination(&dest).unwrap()
        else {
            panic!("expected NeedsConfirm");
        };
        let options = ExportOptions {
            consent: Some(consent),
            ..ExportOptions::default()
        };
        let prepared = brain.prepare_markdown_export(&dest, &options, &[]).unwrap();

        // Between prepare and run, swap `other` into `dest`'s path.
        // Both folders have `LATEST.txt = export-0001\n`, but `other` has a
        // different (dev, ino) than the folder the writer consented to.
        let aside = dir.path().join("dest-aside");
        fs::rename(&dest, &aside).unwrap();
        fs::rename(&other, &dest).unwrap();

        let err = prepared
            .run(&cancel)
            .expect_err("swapped folder with same LATEST.txt must be refused");
        assert!(err.is_replaced_after_choice(), "got {err}");
        assert_eq!(
            snapshot(&dest).unwrap(),
            other_before,
            "the swapped-in folder must remain completely untouched"
        );
    }
}
