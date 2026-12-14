//! Reference state for field definitions, type-to-field bindings, entries,
//! validation, and legacy lift import.

use std::collections::{BTreeMap, BTreeSet};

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
use crate::graph::publication::{GraphError, Subchange};
use crate::graph::query::SavedDefinition;
use crate::graph::taxonomy::TypeId;
use crate::graph::{Lifecycle, NotBuiltYet, OperationId, Version};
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

    /// Populate a `FieldStore` from Session 1's `LegacyLift` without altering
    /// any v1 field behavior, raw strings, or causal alternatives.
    pub fn from_legacy_lift(lift: &LegacyLift) -> Self {
        let mut store = Self::new();
        for (&id, item) in &lift.items {
            store.item_texts.insert(id, item.body.clone());
        }
        for (&(owner, field), legacy_field) in &lift.fields {
            if legacy_field.versions.is_empty() {
                // Built-in fields carry no recorded versions: keep the
                // provisional definition and binding at the legacy origin.
                let origin = OperationId::Legacy(crate::model::OpId {
                    clock: 0,
                    device: 0,
                });
                store.definitions.entry(field).or_default().seed([Version {
                    origin,
                    value: legacy_field.definition.clone(),
                }]);
                store
                    .bindings
                    .entry((owner, field))
                    .or_default()
                    .seed([Version {
                        origin,
                        value: Some(legacy_field.binding.clone()),
                    }]);
                continue;
            }
            // Every concurrent v1 spec becomes its own definition at its own
            // origin, so the conflict stays visible and resolvable.
            let lifecycle = legacy_field.definition.lifecycle;
            let lifted: Vec<(OperationId, FieldDefinition, FieldBinding)> = legacy_field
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
            store
                .definitions
                .entry(field)
                .or_default()
                .seed(lifted.iter().map(|(origin, definition, _)| Version {
                    origin: *origin,
                    value: definition.clone(),
                }));
            // A binding conflict exists only where the bindings differ.
            let latest = lifted
                .iter()
                .max_by_key(|(origin, _, _)| *origin)
                .map(|(origin, _, binding)| (*origin, binding.clone()));
            let bindings = store.bindings.entry((owner, field)).or_default();
            if lifted
                .iter()
                .all(|(_, _, binding)| latest.as_ref().is_some_and(|(_, latest)| latest == binding))
            {
                bindings.seed(latest.map(|(origin, binding)| Version {
                    origin,
                    value: Some(binding),
                }));
            } else {
                bindings.seed(lifted.iter().map(|(origin, _, binding)| Version {
                    origin: *origin,
                    value: Some(binding.clone()),
                }));
            }
        }
        for (&entry_id, entry) in &lift.entries {
            let mut register = MultiValueRegister::new();
            register.seed(entry.versions.clone());
            store.entries.insert(
                entry_id,
                EntryRecord {
                    id: entry_id,
                    item: entry.item,
                    field: entry.field,
                    register,
                },
            );
        }
        for (&node, versions) in &lift.queries {
            if let Some(Some(query)) = versions.iter().max_by_key(|v| v.origin).map(|v| &v.value) {
                store.saved_queries.insert(node, query.clone());
            }
        }
        for (&field, register) in &store.definitions {
            let history = store.definition_history.entry(field).or_default();
            for version in register.to_versions() {
                history.insert(version.origin, version.value);
            }
        }
        store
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
                let record = self.entries.entry(*id).or_insert_with(|| EntryRecord {
                    id: *id,
                    item: *item,
                    field: *field,
                    register: MultiValueRegister::new(),
                });
                record.register.apply(origin, value.clone(), observed);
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
                self.entries.insert(
                    *id,
                    EntryRecord {
                        id: *id,
                        item: entry.item,
                        field: entry.field,
                        register: reg,
                    },
                );
            }
            FactChange::Entry(id, None) => {
                self.entries.remove(id);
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
        self.entries
            .values()
            .filter(|rec| rec.item == item && rec.field == field)
            .map(EntryRecord::to_field_entry)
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
        for rec in self.entries.values() {
            if rec.item == item {
                fields.insert(rec.field);
            }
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
                let detailed = self.validate_field_detailed(taxonomy, item, field);
                let definition = detailed.effective.definition?;
                let entries = self.entries_for(item, field);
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
