//! Types, fields, incomplete items and value conflicts for the terminal
//! Outline (Brain session 11).
//!
//! Every read replays the ready graph domains from the cached history, the
//! same way the projection rebuild does. Every write is one graph-only
//! command published through the session 10 publish path. Stored values are
//! never rewritten: tightening permitted values keeps old values and lists
//! them as exceptions.

use std::collections::BTreeSet;

use crate::graph::fields::{Cardinality, DiagnosticKind, EntryId};
use crate::graph::fields::{
    FieldBinding, FieldCommand, FieldDefinition, FieldEntry, FieldStore, PinnedSchemaPreview,
    Restrictions, StaticTaxonomy, StoredValue, Value, ValueKind, confirm_preview,
    parse_stored_value, preview_schema,
};
use crate::graph::items::ItemStatus;
use crate::graph::projection::{FactChange, Revision};
use crate::graph::publication::{Domain, History};
use crate::graph::query::{CancelHandle, Limits};
use crate::graph::taxonomy::{Relation, RelationId, TaxonomyCommand, TaxonomyState, TypeId};
use crate::graph::{Creation, GraphOpId, Lifecycle, OperationId};
use crate::model::{FieldId, NodeId, Place};
use crate::projection::Result;

use super::PagedBrain;
use super::connections::graph_command;
use super::placements::{GraphCache, library};

/// One field as `g` shows it for an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLine {
    pub field: FieldId,
    pub name: String,
    pub kind: ValueKind,
    /// The values as written, newest agreed first.
    pub values: Vec<String>,
    /// The types that give the item this field.
    pub from_types: Vec<String>,
    pub essential: bool,
    pub shown: bool,
    /// Essential and without an agreed, valid, nonblank value.
    pub incomplete: bool,
    /// Plain words for each value problem: outside the permitted values,
    /// unreadable, or two writers disagreeing.
    pub problems: Vec<String>,
}

/// Types and fields of one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemSchema {
    pub item: NodeId,
    pub types: Vec<String>,
    pub fields: Vec<FieldLine>,
}

/// One note that **Incomplete items** lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncompleteItem {
    pub item: NodeId,
    pub title: String,
    /// The essential fields it still needs.
    pub missing: Vec<String>,
}

/// One existing value a permitted-values change would affect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AffectedValue {
    pub item: NodeId,
    pub title: String,
    pub value: String,
    /// The value is kept as written and flagged, since it is not in the new set.
    pub exception: bool,
}

/// What tightening a field's permitted values would do, pinned to the
/// revision it was read at.
#[derive(Clone, Debug, PartialEq)]
pub struct PermittedValuesPreview {
    pub field: FieldId,
    pub field_name: String,
    pub permitted: Vec<String>,
    pub affected: Vec<AffectedValue>,
    pub truncated: bool,
    pinned: PinnedSchemaPreview,
    definition: FieldDefinition,
    observed: BTreeSet<OperationId>,
}

impl PermittedValuesPreview {
    /// How many kept values fall outside the new set.
    pub fn exceptions(&self) -> usize {
        self.affected.iter().filter(|value| value.exception).count()
    }
}

/// A field value that two writers set at the same time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueConflict {
    pub entry: EntryId,
    pub item: NodeId,
    pub title: String,
    pub field: FieldId,
    pub field_name: String,
    /// Each version as written, in a stable order.
    pub versions: Vec<String>,
    /// The operation that wrote each version, in the same order, so a
    /// version written after the writer looked is never marked as seen.
    origins: Vec<OperationId>,
}

/// The graph domains `g` reads, replayed from one history.
pub(super) struct Domains {
    pub(super) taxonomy: TaxonomyState,
    pub(super) fields: FieldStore,
    pub(super) view: StaticTaxonomy,
    pub(super) items: Vec<NodeId>,
}

impl PagedBrain {
    /// Types and fields of `item`, with values, essential marks and problems.
    pub fn item_schema(&mut self, item: NodeId) -> Result<ItemSchema> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let domains = domains(cache)?;
            let types = domains
                .taxonomy
                .effective_types(item)
                .into_iter()
                .map(|ty| brain.type_name(cache, ty))
                .collect::<Result<Vec<_>>>()?;
            let mut fields = Vec::new();
            for detail in domains.fields.validate_item(&domains.view, item) {
                let Some(definition) = detail.effective.definition.clone() else {
                    continue;
                };
                let entries = domains.fields.entries_for(item, definition.id);
                let mut problems = Vec::new();
                for diagnostic in &detail.validation.diagnostics {
                    let words = match diagnostic.kind {
                        DiagnosticKind::MissingEssential => continue,
                        DiagnosticKind::Unparseable => "can't be read as this kind of value",
                        DiagnosticKind::DisallowedValue => "isn't one of the permitted values",
                        DiagnosticKind::InvalidTarget => "links to a note of another type",
                        DiagnosticKind::ExcessValues => "has more values than it allows",
                        DiagnosticKind::ValueConflict => "has two versions. See Conflicts",
                        DiagnosticKind::SchemaConflict => "has disagreeing definitions",
                    };
                    if !problems.iter().any(|known| known == words) {
                        problems.push(words.to_owned());
                    }
                }
                fields.push(FieldLine {
                    field: definition.id,
                    name: definition.name.clone(),
                    kind: definition.kind,
                    values: entry_texts(&entries),
                    from_types: detail
                        .effective
                        .sources
                        .iter()
                        .map(|ty| brain.type_name(cache, *ty))
                        .collect::<Result<Vec<_>>>()?,
                    essential: detail.effective.essential,
                    shown: detail.effective.shown,
                    incomplete: detail.incomplete,
                    problems,
                });
            }
            fields.sort_by_key(|line| line.name.to_lowercase());
            Ok(ItemSchema {
                item,
                types,
                fields,
            })
        })
    }

    /// Give `item` a type by name. A name no type has yet makes a new type
    /// page with that title. An item can have several types.
    pub fn add_type(&mut self, item: NodeId, name: &str) -> Result<GraphOpId> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Name the type, such as Interview".into());
        }
        self.refresh_view()?;
        self.require_visible(item)?;
        let ty = match self.find_type(name)? {
            Some(ty) => ty,
            None => TypeId::Item(self.create_note_with_text(Place::default(), name)?),
        };
        self.with_graph_mut(|brain, cache| {
            let domains = domains(cache)?;
            if domains.taxonomy.direct_types(item).contains(&ty) {
                return Err("It already has that type".into());
            }
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let mut changes = Vec::new();
            let defined = domains
                .taxonomy
                .type_definition(ty)
                .is_some_and(|definition| definition.lifecycle == Lifecycle::Live);
            if !defined {
                let observed = domains
                    .taxonomy
                    .type_record(ty)
                    .map(|record| {
                        record
                            .lifecycle_versions()
                            .into_iter()
                            .map(|version| version.origin)
                            .collect()
                    })
                    .unwrap_or_default();
                changes.push(TaxonomyCommand::DefineType { id: ty, observed }.to_subchange()?);
            }
            changes.push(
                TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: id,
                        slot: 0,
                    }),
                    relation: Relation::TypeMembership {
                        item,
                        member_of: ty,
                    },
                    observed: BTreeSet::new(),
                }
                .to_subchange()?,
            );
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            brain.publish(cache, prepared)?;
            Ok(id)
        })
    }

    /// Add a field to a type by its name. Every item of that type, and of its
    /// subtypes, gets the field.
    pub fn add_field_to_type(
        &mut self,
        type_name: &str,
        field_name: &str,
        kind: ValueKind,
        essential: bool,
        shown: bool,
    ) -> Result<FieldId> {
        let field_name = field_name.trim();
        if field_name.is_empty() {
            return Err("Name the field, such as Date".into());
        }
        self.refresh_view()?;
        let ty = self
            .find_type(type_name.trim())?
            .ok_or("No type has that name. Add it to a note first")?;
        self.with_graph_mut(|brain, cache| {
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let field = FieldId::Graph(Creation {
                operation: id,
                slot: 0,
            });
            let changes = vec![
                FieldCommand::DefineField {
                    definition: FieldDefinition {
                        id: field,
                        name: field_name.to_owned(),
                        kind,
                        restrictions: Restrictions::default(),
                        choices: Vec::new(),
                        lifecycle: Lifecycle::Live,
                    },
                    observed: BTreeSet::new(),
                }
                .encode()?,
                FieldCommand::BindField {
                    binding: FieldBinding {
                        owner: ty,
                        field,
                        cardinality: Cardinality::One,
                        essential,
                        shown,
                        restrictions: Restrictions::default(),
                    },
                    observed: BTreeSet::new(),
                }
                .encode()?,
            ];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            brain.publish(cache, prepared)?;
            Ok(field)
        })
    }

    /// Set a field on `item` from what the writer typed. An empty value
    /// clears it. The text is kept as written even when it isn't a valid
    /// value; `g` then shows the problem.
    pub fn set_field_text(&mut self, item: NodeId, field: FieldId, text: &str) -> Result<()> {
        self.write_entry(item, field, text, true)
    }

    /// Set a field without seeing its current value, as a second device
    /// writing at the same time would. Tests only.
    #[doc(hidden)]
    pub fn set_field_text_concurrently(
        &mut self,
        item: NodeId,
        field: FieldId,
        text: &str,
    ) -> Result<()> {
        self.write_entry(item, field, text, false)
    }

    fn write_entry(
        &mut self,
        item: NodeId,
        field: FieldId,
        text: &str,
        observe: bool,
    ) -> Result<()> {
        self.refresh_view()?;
        self.require_visible(item)?;
        self.with_graph_mut(|brain, cache| {
            let domains = domains(cache)?;
            let definition = domains
                .fields
                .definition(field)
                .ok_or("That field doesn't exist any more")?;
            let existing = domains.fields.entries_for(item, field);
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let (entry, observed) = match existing.first() {
                Some(entry) if observe => (
                    entry.id,
                    entry
                        .versions
                        .iter()
                        .map(|version| version.origin)
                        .collect(),
                ),
                Some(entry) => (entry.id, BTreeSet::new()),
                None => (
                    EntryId::Created(Creation {
                        operation: id,
                        slot: 0,
                    }),
                    BTreeSet::new(),
                ),
            };
            let text = text.trim();
            let value = (!text.is_empty()).then(|| parse_stored_value(&definition, text));
            let changes = vec![
                FieldCommand::SetEntry {
                    id: entry,
                    item,
                    field,
                    value,
                    observed,
                }
                .encode()?,
            ];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            brain.publish(cache, prepared).map(|_| ())
        })
    }

    /// Notes missing a value for an essential field, by title.
    pub fn incomplete_items(&mut self) -> Result<Vec<IncompleteItem>> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let domains = domains(cache)?;
            let mut rows = Vec::new();
            for item in domains
                .fields
                .incomplete_items(&domains.view, &domains.items)
            {
                let missing = domains
                    .fields
                    .validate_item(&domains.view, item)
                    .into_iter()
                    .filter(|detail| detail.incomplete)
                    .filter_map(|detail| detail.effective.definition.map(|def| def.name))
                    .collect();
                rows.push(IncompleteItem {
                    item,
                    title: brain.title(cache, item)?,
                    missing,
                });
            }
            rows.sort_by(|a, b| {
                (a.title.to_lowercase(), a.item).cmp(&(b.title.to_lowercase(), b.item))
            });
            Ok(rows)
        })
    }

    /// Preview limiting `field` to `permitted` values. Nothing is saved; the
    /// preview lists every existing value it would keep as an exception.
    pub fn preview_permitted_values(
        &mut self,
        field: FieldId,
        permitted: &[&str],
    ) -> Result<PermittedValuesPreview> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let domains = domains(cache)?;
            let current = domains
                .fields
                .definition(field)
                .ok_or("That field doesn't exist any more")?;
            let mut definition = current.clone();
            let mut set = BTreeSet::new();
            let mut shown = Vec::new();
            for raw in permitted
                .iter()
                .map(|raw| raw.trim())
                .filter(|raw| !raw.is_empty())
            {
                let value = parse_stored_value(&current, raw).typed.ok_or_else(|| {
                    format!("{raw} isn't a {:?} value", current.kind).to_lowercase()
                })?;
                set.insert(value);
                shown.push(raw.to_owned());
            }
            definition.restrictions.permitted = (!set.is_empty()).then_some(set.clone());
            let pinned = preview_schema(
                &domains.fields,
                &domains.view,
                &domains.items,
                revision(&cache.history),
                &[FactChange::Field(field, Some(definition.clone()))],
                Limits::default(),
                &CancelHandle::default(),
            )?;
            let mut affected = Vec::new();
            for item in &domains.items {
                for entry in domains.fields.entries_for(*item, field) {
                    for version in &entry.versions {
                        let Some(stored) = &version.value else {
                            continue;
                        };
                        let exception = !set.is_empty()
                            && !stored
                                .typed
                                .as_ref()
                                .is_some_and(|value| set.contains(value));
                        affected.push(AffectedValue {
                            item: *item,
                            title: brain.title(cache, *item)?,
                            value: stored_text(stored),
                            exception,
                        });
                    }
                }
            }
            affected.sort_by(|a, b| (!a.exception, &a.title).cmp(&(!b.exception, &b.title)));
            let observed = domains
                .fields
                .definition_versions(field)
                .into_iter()
                .map(|version| version.origin)
                .collect();
            Ok(PermittedValuesPreview {
                field,
                field_name: current.name.clone(),
                permitted: shown,
                affected,
                truncated: pinned.summary.truncated,
                pinned,
                definition,
                observed,
            })
        })
    }

    /// Save a permitted-values change the writer reviewed. If the notes
    /// changed since the preview, nothing is saved and the preview must be
    /// made again.
    pub fn apply_permitted_values(&mut self, preview: &PermittedValuesPreview) -> Result<()> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            confirm_preview(&preview.pinned, &revision(&cache.history))
                .map_err(|_| "The notes changed since this preview. Look again before saving")?;
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let changes = vec![
                FieldCommand::DefineField {
                    definition: preview.definition.clone(),
                    observed: preview.observed.clone(),
                }
                .encode()?,
            ];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            brain.publish(cache, prepared).map(|_| ())
        })
    }

    /// Field values with versions from writers who didn't see each other.
    pub fn value_conflicts(&mut self) -> Result<Vec<ValueConflict>> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let domains = domains(cache)?;
            let mut rows = Vec::new();
            for item in &domains.items {
                for read in domains.fields.field_reads(&domains.view, *item) {
                    for entry in read.entries.iter().filter(|entry| entry.versions.len() > 1) {
                        rows.push(ValueConflict {
                            entry: entry.id,
                            item: *item,
                            title: brain.title(cache, *item)?,
                            field: read.definition.id,
                            field_name: read.definition.name.clone(),
                            versions: entry
                                .versions
                                .iter()
                                .map(|version| {
                                    version
                                        .value
                                        .as_ref()
                                        .map(stored_text)
                                        .unwrap_or_else(|| "(cleared)".to_owned())
                                })
                                .collect(),
                            origins: entry
                                .versions
                                .iter()
                                .map(|version| version.origin)
                                .collect(),
                        });
                    }
                }
            }
            Ok(rows)
        })
    }

    /// Keep version `keep` (as listed in [`ValueConflict::versions`]) of a
    /// conflicting value. Every version shown is marked as seen; one written
    /// since stays in conflict.
    pub fn resolve_value_conflict(&mut self, conflict: &ValueConflict, keep: usize) -> Result<()> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let domains = domains(cache)?;
            let entry = domains
                .fields
                .entry(conflict.entry)
                .ok_or("That value is gone")?;
            let origin = *conflict
                .origins
                .get(keep)
                .ok_or("Pick one of the versions shown")?;
            let chosen = entry
                .versions
                .iter()
                .find(|version| version.origin == origin)
                .ok_or("That version changed since you looked. Open Conflicts again.")?
                .value
                .clone();
            let observed = conflict.origins.iter().copied().collect();
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let changes = vec![
                FieldCommand::SetEntry {
                    id: entry.id,
                    item: entry.item,
                    field: entry.field,
                    value: chosen,
                    observed,
                }
                .encode()?,
            ];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            brain.publish(cache, prepared).map(|_| ())
        })
    }

    /// Field names of `item`'s types, for the `f` and Edit query… pickers.
    pub fn field_named(&mut self, item: NodeId, name: &str) -> Result<Option<FieldId>> {
        let mut matching = self
            .item_schema(item)?
            .fields
            .into_iter()
            .filter(|line| line.name.eq_ignore_ascii_case(name.trim()));
        let first = matching.next().map(|line| line.field);
        if matching.next().is_some() {
            return Err("More than one field has that name".into());
        }
        Ok(first)
    }

    fn find_type(&mut self, name: &str) -> Result<Option<TypeId>> {
        self.with_graph(|brain, cache| {
            let domains = domains(cache)?;
            for (ty, definition) in domains.taxonomy.type_definitions() {
                if definition.lifecycle == Lifecycle::Live
                    && brain.type_name(cache, ty)?.eq_ignore_ascii_case(name)
                {
                    return Ok(Some(ty));
                }
            }
            Ok(None)
        })
    }

    pub(super) fn type_name(&self, cache: &GraphCache, ty: TypeId) -> Result<String> {
        match ty {
            TypeId::Item(node) | TypeId::LegacyCompanion(node) => self.title(cache, node),
        }
    }
}

pub(super) fn domains(cache: &GraphCache) -> Result<Domains> {
    let history = &cache.history;
    let snapshot = history
        .v1_snapshot()
        .map_err(|error| format!("The Brain could not read its fields: {error:?}"))?;
    let lift = snapshot.lift_legacy();
    let mut taxonomy = TaxonomyState::from_legacy_lift(&lift);
    taxonomy.apply_history_commands(history)?;
    let mut fields = FieldStore::from_legacy_lift(&lift);
    for (&command_id, command) in &history.commands {
        if history.graph_pending.contains(&command_id) {
            continue;
        }
        let origin = OperationId::Graph(command_id);
        for subchange in command
            .changes
            .iter()
            .filter(|change| change.domain == Domain::Fields)
        {
            fields.apply_subchange(origin, subchange)?;
        }
    }
    let mut view = StaticTaxonomy::default();
    let mut items = Vec::new();
    for &item in cache.items.items().keys() {
        match cache.items.status(item) {
            ItemStatus::Live | ItemStatus::Unfiled => items.push(item),
            _ => view.mark_item_not_live(item),
        }
        view.set_effective_types(item, taxonomy.effective_types(item));
    }
    for (ty, definition) in taxonomy.type_definitions() {
        if definition.lifecycle != Lifecycle::Live {
            view.retire_type(ty);
        }
    }
    Ok(Domains {
        taxonomy,
        fields,
        view,
        items,
    })
}

pub(super) fn revision(history: &History) -> Revision {
    Revision {
        library: library(history),
        frontier: history.tips().clone(),
        schema: 1,
    }
}

fn entry_texts(entries: &[FieldEntry]) -> Vec<String> {
    let mut texts = Vec::new();
    for entry in entries {
        for version in &entry.versions {
            if let Some(stored) = &version.value {
                texts.push(stored_text(stored));
            }
        }
    }
    texts
}

fn stored_text(stored: &StoredValue) -> String {
    if let Some(original) = &stored.original {
        return original.clone();
    }
    match &stored.typed {
        Some(Value::Text(text) | Value::Url(text)) => text.clone(),
        Some(Value::Number(number)) => String::from(*number),
        Some(Value::Date(date)) => date.format("%Y-%m-%d").to_string(),
        Some(Value::Link(node)) => node.external_id(),
        Some(other) => format!("{other:?}"),
        None => String::new(),
    }
}
