//! Reference state for field definitions, type-to-field bindings, entries,
//! validation, and legacy lift import.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

#[cfg(test)]
std::thread_local! {
    static ENTRY_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn record_entry_visit() {
    ENTRY_VISITS.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn take_entry_visits() -> usize {
    ENTRY_VISITS.with(|c| c.replace(0))
}

use crate::graph::fields::commands::{FieldCommand, MultiValueRegister};
use crate::graph::fields::validate::{
    DetailedValidation, EffectiveField, FieldLabel, TaxonomyView, WriteRejection,
    disambiguate_fields, parse_stored_value, resolve_effective_field, validate_entries,
    validate_new_value,
};
use crate::graph::fields::{
    Diagnostic, EntryId, FieldBinding, FieldDefinition, FieldEntry, FieldValidation, StoredValue,
    Validation, Value,
};
use crate::graph::projection::{FactChange, FieldRead};
use crate::graph::publication::{Domain, GraphError, History, Subchange};
use crate::graph::query::{CancelHandle, SavedDefinition};
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::{Relation, RelationId, TaxonomyState, TypeId};
use crate::graph::{GraphOpId, Lifecycle, NotBuiltYet, OperationId, Version};
use crate::model::legacy::{LegacyLift, field_definition as legacy_field_definition};
use crate::model::{FieldId, NodeId};

#[derive(Clone, Debug, PartialEq, Eq)]
struct EntryRecord {
    id: EntryId,
    item: NodeId,
    field: FieldId,
    register: MultiValueRegister<Option<StoredValue>>,
}

impl EntryRecord {
    fn to_field_entry(&self) -> FieldEntry {
        FieldEntry {
            id: self.id,
            item: self.item,
            field: self.field,
            versions: self.register.to_versions(),
        }
    }
}

/// Outcome of saving an item's text body.
///
/// Missing essential fields or existing field diagnostics never block saving
/// text; the item simply remains discoverable in Incomplete items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSaveOutcome {
    pub item: NodeId,
    pub saved: bool,
    pub incomplete: bool,
    pub diagnostics: Vec<Diagnostic>,
}

/// Reference state for Session 5 field definitions, bindings, entries, local
/// visibility overrides, and saved queries (for schema preview dependency
/// reporting).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldStore {
    definitions: BTreeMap<FieldId, MultiValueRegister<FieldDefinition>>,
    bindings: BTreeMap<(TypeId, FieldId), MultiValueRegister<Option<FieldBinding>>>,
    entries: BTreeMap<EntryId, EntryRecord>,
    entries_by_item_field: BTreeMap<NodeId, BTreeMap<FieldId, BTreeSet<EntryId>>>,
    visibility_overrides: BTreeMap<(NodeId, FieldId), bool>,
    saved_queries: BTreeMap<NodeId, SavedDefinition>,
    item_texts: BTreeMap<NodeId, String>,
    /// Every definition each field has had, by origin. A schema edit copies
    /// the newest definition its writer observed, not whatever replay holds
    /// now, so a concurrent redefinition stays a separate alternative.
    /// Rebuilt by replay; never saved.
    definition_history: BTreeMap<FieldId, BTreeMap<OperationId, FieldDefinition>>,
}

impl FieldStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn index_entry(&mut self, item: NodeId, field: FieldId, id: EntryId) {
        self.entries_by_item_field
            .entry(item)
            .or_default()
            .entry(field)
            .or_default()
            .insert(id);
    }

    fn unindex_entry(&mut self, item: NodeId, field: FieldId, id: EntryId) {
        if let Some(by_field) = self.entries_by_item_field.get_mut(&item) {
            if let Some(ids) = by_field.get_mut(&field) {
                ids.remove(&id);
                if ids.is_empty() {
                    by_field.remove(&field);
                }
            }
            if by_field.is_empty() {
                self.entries_by_item_field.remove(&item);
            }
        }
    }

    /// Populate a `FieldStore` from Session 1's `LegacyLift` without altering
    /// any v1 field behavior, raw strings, or causal alternatives.
    pub fn from_legacy_lift(lift: &LegacyLift) -> Self {
        let mut stepper = FieldReplayStepper::from_legacy_lift();
        run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
            stepper.step(lift, None, None, b, c)
        })
        .map(|output| output.store)
        .unwrap_or_default()
    }

    /// The definition a schema edit starts from: the newest one its writer
    /// observed, or the current provisional one when the writer observed none
    /// that replay knows.
    fn edit_basis(
        &self,
        field: FieldId,
        observed: &BTreeSet<OperationId>,
    ) -> Option<FieldDefinition> {
        let seen = self.definition_history.get(&field).and_then(|history| {
            history
                .iter()
                .rev()
                .find(|(origin, _)| observed.contains(origin))
                .map(|(_, definition)| definition.clone())
        });
        seen.or_else(|| {
            self.definitions
                .get(&field)
                .and_then(|reg| reg.provisional().map(|(_, existing)| existing.clone()))
        })
    }

    fn apply_definition(
        &mut self,
        origin: OperationId,
        definition: FieldDefinition,
        observed: &BTreeSet<OperationId>,
    ) {
        self.definition_history
            .entry(definition.id)
            .or_default()
            .insert(origin, definition.clone());
        self.definitions
            .entry(definition.id)
            .or_default()
            .apply(origin, definition, observed);
    }

    /// Apply a versioned `FieldCommand` with its originating `OperationId`.
    pub fn apply_command(&mut self, origin: OperationId, command: &FieldCommand) {
        match command {
            FieldCommand::DefineField {
                definition,
                observed,
            } => {
                self.apply_definition(origin, definition.clone(), observed);
            }
            FieldCommand::RetireField { field, observed } => {
                if let Some(mut retired) = self.edit_basis(*field, observed) {
                    retired.lifecycle = Lifecycle::Removed;
                    self.apply_definition(origin, retired, observed);
                }
            }
            FieldCommand::AddChoice {
                field,
                choice,
                observed,
            } => {
                if let Some(mut updated) = self.edit_basis(*field, observed) {
                    if let Some(slot) = updated.choices.iter_mut().find(|c| c.id == choice.id) {
                        *slot = choice.clone();
                    } else {
                        updated.choices.push(choice.clone());
                    }
                    self.apply_definition(origin, updated, observed);
                }
            }
            FieldCommand::RetireChoice {
                field,
                choice,
                observed,
            } => {
                if let Some(mut updated) = self.edit_basis(*field, observed) {
                    if let Some(slot) = updated.choices.iter_mut().find(|c| c.id == *choice) {
                        slot.lifecycle = Lifecycle::Removed;
                    }
                    if let Some(permitted) = &mut updated.restrictions.permitted {
                        permitted.remove(&Value::Choice(choice.clone()));
                    }
                    self.apply_definition(origin, updated, observed);
                }
            }
            FieldCommand::BindField { binding, observed } => {
                self.bindings
                    .entry((binding.owner, binding.field))
                    .or_default()
                    .apply(origin, Some(binding.clone()), observed);
            }
            FieldCommand::UnbindField {
                owner,
                field,
                observed,
            } => {
                self.bindings
                    .entry((*owner, *field))
                    .or_default()
                    .apply(origin, None, observed);
            }
            FieldCommand::SetEntry {
                id,
                item,
                field,
                value,
                observed,
            } => {
                let is_new = !self.entries.contains_key(id);
                let record = self.entries.entry(*id).or_insert_with(|| EntryRecord {
                    id: *id,
                    item: *item,
                    field: *field,
                    register: MultiValueRegister::new(),
                });
                record.register.apply(origin, value.clone(), observed);
                if is_new {
                    self.index_entry(*item, *field, *id);
                }
            }
        }
    }

    /// Decode and apply a `Subchange` from `Domain::Fields`.
    pub fn apply_subchange(
        &mut self,
        origin: OperationId,
        subchange: &Subchange,
    ) -> Result<(), GraphError> {
        let command = FieldCommand::decode(subchange)?;
        self.apply_command(origin, &command);
        Ok(())
    }

    /// Apply a `FactChange` snapshot update (used for schema preview overlays
    /// and direct state construction).
    pub(crate) fn apply_fact_change(&mut self, origin: OperationId, change: &FactChange) {
        match change {
            FactChange::Field(field, Some(definition)) => {
                let mut reg = MultiValueRegister::new();
                reg.apply(origin, definition.clone(), &BTreeSet::new());
                self.definitions.insert(*field, reg);
            }
            FactChange::Field(field, None) => {
                if let Some(reg) = self.definitions.get_mut(field)
                    && let Some((_, existing)) = reg.provisional()
                {
                    let mut retired = existing.clone();
                    retired.lifecycle = Lifecycle::Removed;
                    let observed = reg.origins();
                    reg.apply(origin, retired, &observed);
                }
            }
            FactChange::Binding(owner, field, binding) => {
                let mut reg = MultiValueRegister::new();
                reg.apply(origin, binding.clone(), &BTreeSet::new());
                self.bindings.insert((*owner, *field), reg);
            }
            FactChange::Entry(id, Some(entry)) => {
                let mut reg = MultiValueRegister::new();
                reg.seed(entry.versions.clone());
                if let Some(prev) = self.entries.insert(
                    *id,
                    EntryRecord {
                        id: *id,
                        item: entry.item,
                        field: entry.field,
                        register: reg,
                    },
                ) {
                    self.unindex_entry(prev.item, prev.field, prev.id);
                }
                self.index_entry(entry.item, entry.field, *id);
            }
            FactChange::Entry(id, None) => {
                if let Some(prev) = self.entries.remove(id) {
                    self.unindex_entry(prev.item, prev.field, prev.id);
                }
            }
            FactChange::SavedQuery(node, Some(query)) => {
                self.saved_queries.insert(*node, query.clone());
            }
            FactChange::SavedQuery(node, None) => {
                self.saved_queries.remove(node);
            }
            _ => {}
        }
    }

    /// Register or remove a saved query so schema previews report dependent
    /// queries accurately.
    pub fn set_saved_query(&mut self, item: NodeId, query: Option<SavedDefinition>) {
        match query {
            Some(q) => {
                self.saved_queries.insert(item, q);
            }
            None => {
                self.saved_queries.remove(&item);
            }
        }
    }

    pub fn saved_queries(&self) -> &BTreeMap<NodeId, SavedDefinition> {
        &self.saved_queries
    }

    /// Set or clear a local writer visibility override for `(item, field)`.
    pub fn set_visibility_override(&mut self, item: NodeId, field: FieldId, shown: Option<bool>) {
        match shown {
            Some(v) => {
                self.visibility_overrides.insert((item, field), v);
            }
            None => {
                self.visibility_overrides.remove(&(item, field));
            }
        }
    }

    /// Save an item's text body. Missing essential fields or existing field
    /// diagnostics NEVER prevent text saves.
    pub fn save_item_text(
        &mut self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
        text: impl Into<String>,
    ) -> TextSaveOutcome {
        self.item_texts.insert(item, text.into());
        let validations = self.validate_item(taxonomy, item);
        let incomplete = validations.iter().any(|v| v.incomplete);
        let diagnostics = validations
            .into_iter()
            .flat_map(|v| v.validation.diagnostics)
            .collect();
        TextSaveOutcome {
            item,
            saved: true,
            incomplete,
            diagnostics,
        }
    }

    pub fn item_text(&self, item: NodeId) -> Option<&str> {
        self.item_texts.get(&item).map(String::as_str)
    }

    /// Return the current frontier versions of a field definition.
    pub fn definition_versions(&self, field: FieldId) -> Vec<Version<FieldDefinition>> {
        self.definitions
            .get(&field)
            .map(MultiValueRegister::to_versions)
            .unwrap_or_default()
    }

    /// Return the provisional (or sole) `FieldDefinition` for `field`.
    pub fn definition(&self, field: FieldId) -> Option<FieldDefinition> {
        self.definitions
            .get(&field)
            .and_then(|reg| reg.provisional().map(|(_, def)| def.clone()))
    }

    /// Return all stored `FieldEntry` records for `(item, field)` in stable
    /// `EntryId` order.
    pub fn entries_for(&self, item: NodeId, field: FieldId) -> Vec<FieldEntry> {
        let Some(ids) = self
            .entries_by_item_field
            .get(&item)
            .and_then(|by_field| by_field.get(&field))
        else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| {
                #[cfg(test)]
                record_entry_visit();
                self.entries.get(id).map(EntryRecord::to_field_entry)
            })
            .collect()
    }

    /// Return a single stored `FieldEntry` by `EntryId`.
    pub fn entry(&self, id: EntryId) -> Option<FieldEntry> {
        self.entries.get(&id).map(EntryRecord::to_field_entry)
    }

    /// Return all distinct `FieldId`s relevant to `item` (bound via effective
    /// types OR having existing stored entries on `item`).
    pub fn relevant_field_ids(
        &self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
    ) -> BTreeSet<FieldId> {
        let effective_types = taxonomy.effective_types(item);
        let mut fields = BTreeSet::new();
        for &(owner, field) in self.bindings.keys() {
            if effective_types.contains(&owner) && taxonomy.is_type_live(owner) {
                fields.insert(field);
            }
        }
        if let Some(by_field) = self.entries_by_item_field.get(&item) {
            fields.extend(by_field.keys().copied());
        }
        fields
    }

    /// Resolve effective bindings, restrictions, and schema conflicts for
    /// `(item, field)`.
    pub fn effective_field(
        &self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
        field: FieldId,
    ) -> EffectiveField {
        let effective_types = taxonomy.effective_types(item);
        let def_versions = self.definition_versions(field);
        let mut binding_versions = BTreeMap::new();
        for &owner in &effective_types {
            if let Some(reg) = self.bindings.get(&(owner, field)) {
                binding_versions.insert(owner, reg.to_versions());
            }
        }
        let local_override = self.visibility_overrides.get(&(item, field)).copied();
        resolve_effective_field(
            field,
            &def_versions,
            &binding_versions,
            &effective_types,
            taxonomy,
            local_override,
        )
    }

    /// Resolve all effective fields for `item` (in stable `FieldId` order).
    pub fn effective_fields(
        &self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
    ) -> Vec<EffectiveField> {
        self.relevant_field_ids(taxonomy, item)
            .into_iter()
            .map(|field| self.effective_field(taxonomy, item, field))
            .collect()
    }

    /// Produce disambiguated display labels for all effective fields on `item`.
    pub fn field_labels(&self, taxonomy: &dyn TaxonomyView, item: NodeId) -> Vec<FieldLabel> {
        let effective = self.effective_fields(taxonomy, item);
        let tuples: Vec<(FieldId, String, Vec<TypeId>)> = effective
            .into_iter()
            .filter_map(|ef| {
                let def = ef.definition?;
                Some((ef.field, def.name, ef.sources))
            })
            .collect();
        let refs: Vec<(FieldId, &str, &[TypeId])> = tuples
            .iter()
            .map(|(id, name, sources)| (*id, name.as_str(), sources.as_slice()))
            .collect();
        disambiguate_fields(&refs, taxonomy)
    }

    /// Validate `(item, field)` and return both the shared `Validation` and
    /// detailed effective binding/conflict info.
    pub fn validate_field_detailed(
        &self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
        field: FieldId,
    ) -> DetailedValidation {
        let effective = self.effective_field(taxonomy, item, field);
        let entries = self.entries_for(item, field);
        let entry_refs: Vec<&FieldEntry> = entries.iter().collect();
        validate_entries(item, effective, &entry_refs, taxonomy)
    }

    /// Validate every relevant field on `item`.
    pub fn validate_item(
        &self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
    ) -> Vec<DetailedValidation> {
        self.relevant_field_ids(taxonomy, item)
            .into_iter()
            .map(|field| self.validate_field_detailed(taxonomy, item, field))
            .collect()
    }

    /// Return `FieldRead` records for `item` matching `graph::projection::FieldRead`.
    pub fn field_reads(&self, taxonomy: &dyn TaxonomyView, item: NodeId) -> Vec<FieldRead> {
        self.relevant_field_ids(taxonomy, item)
            .into_iter()
            .filter_map(|field| {
                let effective = self.effective_field(taxonomy, item, field);
                let entries = self.entries_for(item, field);
                let entry_refs: Vec<&FieldEntry> = entries.iter().collect();
                let detailed = validate_entries(item, effective, &entry_refs, taxonomy);
                let definition = detailed.effective.definition?;
                Some(FieldRead {
                    definition,
                    bindings: detailed.effective.bindings,
                    entries,
                    validation: detailed.validation,
                })
            })
            .collect()
    }

    /// Return `FieldRead` records for `item` using pre-built read-only
    /// [`FieldFactIndexes`], avoiding O(A + B + F) full scans per item during
    /// fact emission while preserving exact `field_reads` semantics.
    // Wired into FactEmitter in step 4 of the round-124 plan.
    pub(crate) fn field_reads_indexed(
        &self,
        taxonomy_state: &TaxonomyState,
        taxonomy_view: &dyn TaxonomyView,
        indexes: &FieldFactIndexes,
        item: NodeId,
    ) -> Vec<FieldRead> {
        let indexed_view = IndexedTaxonomyView {
            taxonomy: taxonomy_state,
            indexes,
            base: taxonomy_view,
        };
        let effective_types = indexed_view.effective_types(item);
        let mut relevant_fields = BTreeSet::new();
        for &owner in &effective_types {
            if indexed_view.is_type_live(owner)
                && let Some(fields) = indexes.bindings_by_owner.get(&owner)
            {
                relevant_fields.extend(fields.iter().copied());
            }
        }
        if let Some(item_entries) = indexes.entries_by_item.get(&item) {
            relevant_fields.extend(item_entries.keys().copied());
        }

        relevant_fields
            .into_iter()
            .filter_map(|field| {
                let def_versions = self.definition_versions(field);
                let mut binding_versions = BTreeMap::new();
                for &owner in &effective_types {
                    if let Some(reg) = self.bindings.get(&(owner, field)) {
                        binding_versions.insert(owner, reg.to_versions());
                    }
                }
                let local_override = self.visibility_overrides.get(&(item, field)).copied();
                let effective = resolve_effective_field(
                    field,
                    &def_versions,
                    &binding_versions,
                    &effective_types,
                    &indexed_view,
                    local_override,
                );
                let entries: Vec<FieldEntry> = indexes
                    .entries_by_item
                    .get(&item)
                    .and_then(|by_field| by_field.get(&field))
                    .map(|ids| ids.iter().filter_map(|id| self.entry(*id)).collect())
                    .unwrap_or_default();
                let entry_refs: Vec<&FieldEntry> = entries.iter().collect();
                let detailed = validate_entries(item, effective, &entry_refs, &indexed_view);
                let definition = detailed.effective.definition?;
                Some(FieldRead {
                    definition,
                    bindings: detailed.effective.bindings,
                    entries,
                    validation: detailed.validation,
                })
            })
            .collect()
    }

    /// Return all live items from `items` that are currently incomplete
    /// (lacking an agreed, valid, nonblank value for any essential field).
    pub fn incomplete_items(&self, taxonomy: &dyn TaxonomyView, items: &[NodeId]) -> Vec<NodeId> {
        let mut result: Vec<NodeId> = items
            .iter()
            .copied()
            .filter(|&item| {
                taxonomy.is_item_live(item)
                    && self
                        .validate_item(taxonomy, item)
                        .iter()
                        .any(|detail| detail.incomplete)
            })
            .collect();
        result.sort();
        result.dedup();
        result
    }

    /// Check whether a new typed value can be written to `(item, field)` under
    /// all compatible effective restrictions.
    pub fn check_new_value(
        &self,
        taxonomy: &dyn TaxonomyView,
        item: NodeId,
        field: FieldId,
        value: &Value,
        target_entry: Option<EntryId>,
    ) -> Result<(), WriteRejection> {
        let effective = self.effective_field(taxonomy, item, field);
        let entries = self.entries_for(item, field);
        let entry_refs: Vec<&FieldEntry> = entries.iter().collect();
        validate_new_value(&effective, &entry_refs, taxonomy, value, target_entry)
    }

    /// Reject an entry ID that belongs to another `(item, field)`: a legacy ID
    /// names its pair, and a stored entry keeps the pair it was created for.
    fn check_entry_owner(
        &self,
        entry_id: EntryId,
        item: NodeId,
        field: FieldId,
    ) -> Result<(), WriteRejection> {
        if let EntryId::Legacy {
            item: owner,
            field: owner_field,
        } = entry_id
            && (owner, owner_field) != (item, field)
        {
            return Err(WriteRejection::EntryMismatch(entry_id));
        }
        if let Some(record) = self.entries.get(&entry_id)
            && (record.item, record.field) != (item, field)
        {
            return Err(WriteRejection::EntryMismatch(entry_id));
        }
        Ok(())
    }

    /// Validate and write a new typed value to `(item, field)`.
    ///
    /// Rejects invalid values, retired choices/fields, cardinality violations,
    /// or unresolved schema conflicts without modifying existing stored entries.
    #[allow(clippy::too_many_arguments)]
    pub fn set_checked_value(
        &mut self,
        taxonomy: &dyn TaxonomyView,
        origin: OperationId,
        entry_id: EntryId,
        item: NodeId,
        field: FieldId,
        value: Value,
        original: Option<String>,
        observed: BTreeSet<OperationId>,
    ) -> Result<(), WriteRejection> {
        self.check_entry_owner(entry_id, item, field)?;
        self.check_new_value(taxonomy, item, field, &value, Some(entry_id))?;
        self.apply_command(
            origin,
            &FieldCommand::SetEntry {
                id: entry_id,
                item,
                field,
                value: Some(StoredValue {
                    typed: Some(value),
                    original,
                }),
                observed,
            },
        );
        Ok(())
    }

    /// Parse a raw string, validate against effective restrictions, and write
    /// if valid. Never mutates stored data on rejection.
    #[allow(clippy::too_many_arguments)]
    pub fn set_checked_raw(
        &mut self,
        taxonomy: &dyn TaxonomyView,
        origin: OperationId,
        entry_id: EntryId,
        item: NodeId,
        field: FieldId,
        raw: &str,
        observed: BTreeSet<OperationId>,
    ) -> Result<(), WriteRejection> {
        let def = self
            .definition(field)
            .ok_or(WriteRejection::FieldNotFound(field))?;
        let stored = parse_stored_value(&def, raw);
        let Some(typed) = stored.typed else {
            return Err(WriteRejection::Unparseable(def.kind));
        };
        self.set_checked_value(
            taxonomy,
            origin,
            entry_id,
            item,
            field,
            typed,
            stored.original,
            observed,
        )
    }

    /// Borrow a `FieldValidation` adapter bound to a `TaxonomyView`.
    pub fn validator<'a, T: TaxonomyView>(&'a self, taxonomy: &'a T) -> FieldValidator<'a, T> {
        FieldValidator {
            store: self,
            taxonomy,
        }
    }
}

/// Adapter implementing the shared `FieldValidation` trait against a
/// `FieldStore` and `TaxonomyView`.
pub struct FieldValidator<'a, T: TaxonomyView> {
    store: &'a FieldStore,
    taxonomy: &'a T,
}

impl<T: TaxonomyView> FieldValidation for FieldValidator<'_, T> {
    fn validate_field(&self, item: NodeId, field: FieldId) -> Result<Validation, NotBuiltYet> {
        Ok(self
            .store
            .validate_field_detailed(self.taxonomy, item, field)
            .validation)
    }
}

/// Read-only indexes built at the end of field replay so fact emission computes
/// per-item field reads in O(direct types + relevant fields) instead of scanning
/// all taxonomy assignments, bindings, and entries per item.
// Wired into BoundedRebuilder / FactEmitter in step 4 of the round-124 plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FieldFactIndexes {
    pub(crate) direct_types_by_item: BTreeMap<NodeId, BTreeSet<TypeId>>,
    pub(crate) bindings_by_owner: BTreeMap<TypeId, BTreeSet<FieldId>>,
    pub(crate) entries_by_item: BTreeMap<NodeId, BTreeMap<FieldId, Vec<EntryId>>>,
}

impl FieldFactIndexes {
    pub(crate) fn effective_types(
        &self,
        taxonomy: &TaxonomyState,
        item: NodeId,
    ) -> BTreeSet<TypeId> {
        let mut effective = BTreeSet::new();
        if let Some(direct) = self.direct_types_by_item.get(&item) {
            for &ty in direct {
                effective.insert(ty);
                effective.extend(taxonomy.type_ancestors(ty));
            }
        }
        effective
    }
}

struct IndexedTaxonomyView<'a> {
    taxonomy: &'a TaxonomyState,
    indexes: &'a FieldFactIndexes,
    base: &'a dyn TaxonomyView,
}

impl TaxonomyView for IndexedTaxonomyView<'_> {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.indexes.effective_types(self.taxonomy, item)
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        self.base.is_type_live(ty)
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        self.base.is_item_live(item)
    }

    fn type_display_name(&self, ty: TypeId) -> Option<String> {
        self.base.type_display_name(ty)
    }
}

/// Complete output of [`FieldReplayStepper`].
// Wired into BoundedRebuilder in step 4 of the round-124 plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FieldReplayOutput {
    pub(crate) store: FieldStore,
    pub(crate) field_ids: BTreeSet<FieldId>,
    pub(crate) entry_ids: BTreeSet<EntryId>,
    pub(crate) indexes: FieldFactIndexes,
}

enum FieldReplayStage {
    SeedItems { cursor: Option<NodeId> },
    SeedFields { cursor: Option<(TypeId, FieldId)> },
    SeedEntries { cursor: Option<EntryId> },
    SeedQueries { cursor: Option<NodeId> },
    BackfillDefinitionHistory { cursor: Option<FieldId> },
    ApplyCommands { cursor: Option<GraphOpId> },
    IndexDirectTypes { cursor: Option<RelationId> },
    IndexBindings { cursor: Option<(TypeId, FieldId)> },
    IndexEntries { cursor: Option<EntryId> },
    Done,
}

/// Bounded, resumable stepper for field replay and read-only fact index building.
pub(crate) struct FieldReplayStepper {
    stage: FieldReplayStage,
    store: FieldStore,
    field_ids: BTreeSet<FieldId>,
    entry_ids: BTreeSet<EntryId>,
    indexes: FieldFactIndexes,
}

impl FieldReplayStepper {
    // Wired into BoundedRebuilder in step 4 of the round-124 plan.
    pub(crate) fn new() -> Self {
        Self {
            stage: FieldReplayStage::SeedItems { cursor: None },
            store: FieldStore::new(),
            field_ids: BTreeSet::new(),
            entry_ids: BTreeSet::new(),
            indexes: FieldFactIndexes::default(),
        }
    }

    pub(crate) fn from_legacy_lift() -> Self {
        Self {
            stage: FieldReplayStage::SeedItems { cursor: None },
            store: FieldStore::new(),
            field_ids: BTreeSet::new(),
            entry_ids: BTreeSet::new(),
            indexes: FieldFactIndexes::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn stage_name(&self) -> &'static str {
        match self.stage {
            FieldReplayStage::SeedItems { .. } => "SeedItems",
            FieldReplayStage::SeedFields { .. } => "SeedFields",
            FieldReplayStage::SeedEntries { .. } => "SeedEntries",
            FieldReplayStage::SeedQueries { .. } => "SeedQueries",
            FieldReplayStage::BackfillDefinitionHistory { .. } => "BackfillDefinitionHistory",
            FieldReplayStage::ApplyCommands { .. } => "ApplyCommands",
            FieldReplayStage::IndexDirectTypes { .. } => "IndexDirectTypes",
            FieldReplayStage::IndexBindings { .. } => "IndexBindings",
            FieldReplayStage::IndexEntries { .. } => "IndexEntries",
            FieldReplayStage::Done => "Done",
        }
    }

    fn take_output(&mut self) -> FieldReplayOutput {
        FieldReplayOutput {
            store: std::mem::take(&mut self.store),
            field_ids: std::mem::take(&mut self.field_ids),
            entry_ids: std::mem::take(&mut self.entry_ids),
            indexes: std::mem::take(&mut self.indexes),
        }
    }

    pub(crate) fn step(
        &mut self,
        lift: &LegacyLift,
        history: Option<&History>,
        taxonomy: Option<&TaxonomyState>,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<FieldReplayOutput>, GraphError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        if cancel.is_cancelled() {
            return Ok(StepStatus::More { units: 0 });
        }

        let mut units = 0;
        while units < budget {
            if cancel.is_cancelled() {
                return Ok(StepStatus::More { units });
            }

            match self.stage {
                FieldReplayStage::SeedItems { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, item)) = lift.items.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        self.store.item_texts.insert(id, item.body.clone());
                    } else {
                        self.stage = FieldReplayStage::SeedFields { cursor: None };
                    }
                }
                FieldReplayStage::SeedFields { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&(owner, field), legacy_field)) = lift.fields.range(bound).next() {
                        *cursor = Some((owner, field));
                        units += 1;
                        self.field_ids.insert(field);

                        let lifecycle = legacy_field.definition.lifecycle;
                        let history = self.store.definition_history.entry(field).or_default();
                        for version in &legacy_field.history {
                            history.insert(
                                version.origin,
                                legacy_field_definition(field, &version.value, lifecycle),
                            );
                        }
                        if legacy_field.versions.is_empty() {
                            let origin = OperationId::Legacy(crate::model::OpId {
                                clock: 0,
                                device: 0,
                            });
                            self.store
                                .definitions
                                .entry(field)
                                .or_default()
                                .seed([Version {
                                    origin,
                                    value: legacy_field.definition.clone(),
                                }]);
                            self.store
                                .bindings
                                .entry((owner, field))
                                .or_default()
                                .seed([Version {
                                    origin,
                                    value: Some(legacy_field.binding.clone()),
                                }]);
                            continue;
                        }
                        let lifted: Vec<(OperationId, FieldDefinition, FieldBinding)> =
                            legacy_field
                                .versions
                                .iter()
                                .map(|version| {
                                    let binding = FieldBinding {
                                        essential: version.value.required,
                                        ..legacy_field.binding.clone()
                                    };
                                    (
                                        version.origin,
                                        legacy_field_definition(field, &version.value, lifecycle),
                                        binding,
                                    )
                                })
                                .collect();
                        self.store
                            .definitions
                            .entry(field)
                            .or_default()
                            .seed(lifted.iter().map(|(origin, definition, _)| Version {
                                origin: *origin,
                                value: definition.clone(),
                            }));
                        self.store.bindings.entry((owner, field)).or_default().seed(
                            lifted.iter().map(|(origin, _, binding)| Version {
                                origin: *origin,
                                value: Some(binding.clone()),
                            }),
                        );
                    } else {
                        self.stage = FieldReplayStage::SeedEntries { cursor: None };
                    }
                }
                FieldReplayStage::SeedEntries { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&entry_id, entry)) = lift.entries.range(bound).next() {
                        *cursor = Some(entry_id);
                        units += 1;
                        self.entry_ids.insert(entry_id);
                        let mut register = MultiValueRegister::new();
                        register.seed(entry.versions.clone());
                        self.store.entries.insert(
                            entry_id,
                            EntryRecord {
                                id: entry_id,
                                item: entry.item,
                                field: entry.field,
                                register,
                            },
                        );
                        self.store.index_entry(entry.item, entry.field, entry_id);
                    } else {
                        self.stage = FieldReplayStage::SeedQueries { cursor: None };
                    }
                }
                FieldReplayStage::SeedQueries { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&node, versions)) = lift.queries.range(bound).next() {
                        *cursor = Some(node);
                        units += 1;
                        if let Some(Some(query)) =
                            versions.iter().max_by_key(|v| v.origin).map(|v| &v.value)
                        {
                            self.store.saved_queries.insert(node, query.clone());
                        }
                    } else {
                        self.stage = FieldReplayStage::BackfillDefinitionHistory { cursor: None };
                    }
                }
                FieldReplayStage::BackfillDefinitionHistory { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    let next = self
                        .store
                        .definitions
                        .range(bound)
                        .next()
                        .map(|(&field, register)| (field, register.to_versions()));
                    if let Some((field, versions)) = next {
                        *cursor = Some(field);
                        units += 1;
                        let history = self.store.definition_history.entry(field).or_default();
                        for version in versions {
                            history.insert(version.origin, version.value);
                        }
                    } else if history.is_some() {
                        self.stage = FieldReplayStage::ApplyCommands { cursor: None };
                    } else if taxonomy.is_some() {
                        self.stage = FieldReplayStage::IndexDirectTypes { cursor: None };
                    } else {
                        self.stage = FieldReplayStage::Done;
                        return Ok(StepStatus::Done {
                            value: self.take_output(),
                            units,
                        });
                    }
                }
                FieldReplayStage::ApplyCommands { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = FieldReplayStage::IndexDirectTypes { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&cmd_id, command)) = history.commands.range(bound).next() {
                        *cursor = Some(cmd_id);
                        units += 1;
                        if history.graph_pending.contains(&cmd_id) {
                            continue;
                        }
                        let origin = OperationId::Graph(cmd_id);
                        for subchange in &command.changes {
                            if subchange.domain != Domain::Fields {
                                continue;
                            }
                            let decoded = FieldCommand::decode(subchange)?;
                            match &decoded {
                                FieldCommand::DefineField { definition, .. } => {
                                    self.field_ids.insert(definition.id);
                                }
                                FieldCommand::RetireField { field, .. }
                                | FieldCommand::AddChoice { field, .. }
                                | FieldCommand::RetireChoice { field, .. } => {
                                    self.field_ids.insert(*field);
                                }
                                FieldCommand::BindField { binding, .. } => {
                                    self.field_ids.insert(binding.field);
                                }
                                FieldCommand::UnbindField { field, .. } => {
                                    self.field_ids.insert(*field);
                                }
                                FieldCommand::SetEntry { id, field, .. } => {
                                    self.field_ids.insert(*field);
                                    self.entry_ids.insert(*id);
                                }
                            }
                            self.store.apply_command(origin, &decoded);
                        }
                    } else if taxonomy.is_some() {
                        self.stage = FieldReplayStage::IndexDirectTypes { cursor: None };
                    } else {
                        self.stage = FieldReplayStage::Done;
                        return Ok(StepStatus::Done {
                            value: self.take_output(),
                            units,
                        });
                    }
                }
                FieldReplayStage::IndexDirectTypes { ref mut cursor } => {
                    let Some(taxonomy) = taxonomy else {
                        self.stage = FieldReplayStage::IndexBindings { cursor: None };
                        continue;
                    };
                    if let Some((id, relation, lifecycle)) = taxonomy.next_assignment_after(*cursor)
                    {
                        *cursor = Some(id);
                        units += 1;
                        if lifecycle == Lifecycle::Live
                            && let Relation::TypeMembership { item, member_of } = relation
                        {
                            self.indexes
                                .direct_types_by_item
                                .entry(item)
                                .or_default()
                                .insert(member_of);
                        }
                    } else {
                        self.stage = FieldReplayStage::IndexBindings { cursor: None };
                    }
                }
                FieldReplayStage::IndexBindings { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&(owner, field), _)) = self.store.bindings.range(bound).next() {
                        *cursor = Some((owner, field));
                        units += 1;
                        self.indexes
                            .bindings_by_owner
                            .entry(owner)
                            .or_default()
                            .insert(field);
                    } else {
                        self.stage = FieldReplayStage::IndexEntries { cursor: None };
                    }
                }
                FieldReplayStage::IndexEntries { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&entry_id, rec)) = self.store.entries.range(bound).next() {
                        *cursor = Some(entry_id);
                        units += 1;
                        self.indexes
                            .entries_by_item
                            .entry(rec.item)
                            .or_default()
                            .entry(rec.field)
                            .or_default()
                            .push(entry_id);
                    } else {
                        self.stage = FieldReplayStage::Done;
                        return Ok(StepStatus::Done {
                            value: self.take_output(),
                            units,
                        });
                    }
                }
                FieldReplayStage::Done => {
                    return Ok(StepStatus::Done {
                        value: self.take_output(),
                        units,
                    });
                }
            }
        }

        Ok(StepStatus::More { units })
    }
}

#[cfg(test)]
mod r124_tests;

#[cfg(test)]
mod rc36_tests {
    use super::*;
    use crate::graph::fields::preview::preview_schema;
    use crate::graph::fields::validate::StaticTaxonomy;
    use crate::graph::fields::{FieldDefinition, Restrictions, ValueKind};
    use crate::graph::projection::Revision;
    use crate::graph::query::Limits;
    use crate::graph::{Creation, LibraryId};
    use crate::model::OpId;

    #[test]
    fn rc36_cr250_019() {
        let mut store = FieldStore::new();
        let field = FieldId::Custom(OpId {
            clock: 1,
            device: 1,
        });
        let setup_op = OperationId::Graph(GraphOpId {
            clock: 1,
            device: 1,
        });
        let def = FieldDefinition {
            id: field,
            name: "Tag".into(),
            kind: ValueKind::Text,
            restrictions: Restrictions::default(),
            choices: Vec::new(),
            lifecycle: Lifecycle::Live,
        };
        store.apply_command(
            setup_op,
            &FieldCommand::DefineField {
                definition: def.clone(),
                observed: BTreeSet::new(),
            },
        );

        let n = 1_000usize;
        let mut items = Vec::with_capacity(n);
        for i in 0..n {
            let item = NodeId::Note(OpId {
                clock: (i + 10) as u64,
                device: 1,
            });
            let op = GraphOpId {
                clock: (i + 10) as u64,
                device: 1,
            };
            let entry_id = EntryId::Created(Creation {
                operation: op,
                slot: 0,
            });
            store.apply_command(
                OperationId::Graph(op),
                &FieldCommand::SetEntry {
                    id: entry_id,
                    item,
                    field,
                    value: Some(StoredValue {
                        typed: Some(Value::Text(format!("val-{i}"))),
                        original: Some(format!("val-{i}")),
                    }),
                    observed: BTreeSet::new(),
                },
            );
            items.push(item);
        }

        let taxonomy = StaticTaxonomy::default();

        // 1. Measure field_reads visits across 1,000 one-entry items.
        let _ = take_entry_visits();
        for (i, &item) in items.iter().enumerate() {
            let reads = store.field_reads(&taxonomy, item);
            assert_eq!(reads.len(), 1);
            assert_eq!(
                reads[0].validation.agreed,
                vec![Value::Text(format!("val-{i}"))]
            );
        }
        let read_visits = take_entry_visits();
        assert!(
            read_visits <= n * 4,
            "field_reads over {n} items must visit O(N) entries, got {read_visits}"
        );

        // 2. Measure preview_schema visits across 1,000 one-entry items.
        let revision = Revision {
            library: LibraryId(1),
            frontier: BTreeSet::new(),
            schema: 1,
        };
        let cancel = CancelHandle::default();
        let _ = take_entry_visits();
        let preview = preview_schema(
            &store,
            &taxonomy,
            &items,
            revision,
            &[FactChange::Field(field, Some(def))],
            Limits::default(),
            &cancel,
        )
        .expect("preview");
        let preview_visits = take_entry_visits();
        assert_eq!(preview.preview.affected, 0);
        assert!(
            preview_visits <= n * 6,
            "preview_schema over {n} items must visit O(N) entries, got {preview_visits}"
        );

        // 3. Verify replacement and removal maintain index accuracy and EntryId ordering.
        let target_item = items[0];
        let e_low = EntryId::Created(Creation {
            operation: GraphOpId {
                clock: 10,
                device: 1,
            },
            slot: 0,
        });
        let e_high = EntryId::Created(Creation {
            operation: GraphOpId {
                clock: 5000,
                device: 1,
            },
            slot: 0,
        });
        let replace_op = OperationId::Graph(GraphOpId {
            clock: 5000,
            device: 1,
        });
        store.apply_fact_change(
            replace_op,
            &FactChange::Entry(
                e_high,
                Some(FieldEntry {
                    id: e_high,
                    item: target_item,
                    field,
                    versions: vec![Version {
                        origin: replace_op,
                        value: Some(StoredValue {
                            typed: Some(Value::Text("second".into())),
                            original: Some("second".into()),
                        }),
                    }],
                }),
            ),
        );
        let ids: Vec<EntryId> = store
            .entries_for(target_item, field)
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, vec![e_low, e_high]);

        // Replace e_high to move it to items[1], and remove e_low.
        store.apply_fact_change(
            replace_op,
            &FactChange::Entry(
                e_high,
                Some(FieldEntry {
                    id: e_high,
                    item: items[1],
                    field,
                    versions: vec![Version {
                        origin: replace_op,
                        value: Some(StoredValue {
                            typed: Some(Value::Text("moved".into())),
                            original: Some("moved".into()),
                        }),
                    }],
                }),
            ),
        );
        store.apply_fact_change(replace_op, &FactChange::Entry(e_low, None));
        assert!(store.entries_for(target_item, field).is_empty());
        assert!(
            !store
                .relevant_field_ids(&taxonomy, target_item)
                .contains(&field)
        );
        assert_eq!(store.entries_for(items[1], field).len(), 2);
    }
}
