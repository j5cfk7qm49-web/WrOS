//! Effective binding resolution, typed value validation, diagnostics, and
//! disambiguation of distinct field IDs sharing a display name.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use thiserror::Error;

use crate::graph::fields::{
    Cardinality, ChoiceId, Diagnostic, DiagnosticKind, EntryId, FieldBinding, FieldDefinition,
    FieldEntry, FiniteNumber, Restrictions, StoredValue, Validation, Value, ValueKind,
};
use crate::graph::taxonomy::TypeId;
use crate::graph::{Lifecycle, OperationId, Version};
use crate::model::{FieldId, NodeId};

/// Read-only view of resolved taxonomy and item liveness.
///
/// Session 4 owns taxonomy traversal and cycle resolution. Field validation
/// depends only on already-resolved effective types for an item and whether
/// referenced types and items are live.
pub trait TaxonomyView {
    /// All active types an item belongs to, including inherited ancestors.
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId>;

    /// All types an item belongs to (including inherited ancestors) resolved
    /// against `is_live` instead of the view's current lifecycle state.
    fn effective_types_with_liveness(
        &self,
        item: NodeId,
        is_live: &dyn Fn(TypeId) -> bool,
    ) -> BTreeSet<TypeId> {
        self.effective_types(item)
            .into_iter()
            .filter(|ty| is_live(*ty))
            .collect()
    }

    /// Whether a type definition is currently live (not retired).
    fn is_type_live(&self, ty: TypeId) -> bool;

    /// Whether an item is currently live (not deleted or missing).
    fn is_item_live(&self, item: NodeId) -> bool;

    /// Optional human-readable name for a type, used to disambiguate distinct
    /// fields that share the same display name.
    fn type_display_name(&self, _ty: TypeId) -> Option<String> {
        None
    }
}

/// A link target satisfies a required type only while that type is live: a
/// retired type never counts, whatever memberships the view reports.
fn satisfies_target_type(
    taxonomy: &dyn TaxonomyView,
    target_types: &BTreeSet<TypeId>,
    required: TypeId,
) -> bool {
    target_types.contains(&required) && taxonomy.is_type_live(required)
}

/// Simple lookup-backed `TaxonomyView` for standalone callers and tests.
///
/// Callers supply pre-resolved effective types directly; taxonomy traversal
/// remains outside this module.
#[derive(Clone, Debug, Default)]
pub struct StaticTaxonomy {
    pub item_types: BTreeMap<NodeId, BTreeSet<TypeId>>,
    pub type_parents: BTreeMap<TypeId, BTreeSet<TypeId>>,
    pub retired_types: BTreeSet<TypeId>,
    pub non_live_items: BTreeSet<NodeId>,
    pub type_names: BTreeMap<TypeId, String>,
}

impl StaticTaxonomy {
    pub fn set_effective_types(&mut self, item: NodeId, types: impl IntoIterator<Item = TypeId>) {
        self.item_types.insert(item, types.into_iter().collect());
    }

    pub fn set_type_parents(&mut self, ty: TypeId, parents: impl IntoIterator<Item = TypeId>) {
        self.type_parents.insert(ty, parents.into_iter().collect());
    }

    pub fn set_type_name(&mut self, ty: TypeId, name: impl Into<String>) {
        self.type_names.insert(ty, name.into());
    }

    pub fn retire_type(&mut self, ty: TypeId) {
        self.retired_types.insert(ty);
    }

    pub fn mark_item_not_live(&mut self, item: NodeId) {
        self.non_live_items.insert(item);
    }
}

impl TaxonomyView for StaticTaxonomy {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.effective_types_with_liveness(item, &|ty| self.is_type_live(ty))
    }

    fn effective_types_with_liveness(
        &self,
        item: NodeId,
        is_live: &dyn Fn(TypeId) -> bool,
    ) -> BTreeSet<TypeId> {
        if !self.is_item_live(item) {
            return BTreeSet::new();
        }
        let mut resolved = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut stack: Vec<TypeId> = self
            .item_types
            .get(&item)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        while let Some(ty) = stack.pop() {
            if !visited.insert(ty) {
                continue;
            }
            if is_live(ty) {
                resolved.insert(ty);
            }
            if let Some(parents) = self.type_parents.get(&ty) {
                for &parent in parents {
                    if !visited.contains(&parent) {
                        stack.push(parent);
                    }
                }
            }
        }
        resolved
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        !self.retired_types.contains(&ty)
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        !self.non_live_items.contains(&item)
    }

    fn type_display_name(&self, ty: TypeId) -> Option<String> {
        self.type_names.get(&ty).cloned()
    }
}

/// Where a schema restriction or definition originated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RestrictionOrigin {
    FieldDefinition(FieldId),
    Binding(TypeId),
}

/// Effective cardinality resolved across active bindings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectiveCardinality {
    One,
    Many,
    Conflict {
        one_origins: Vec<TypeId>,
        many_origins: Vec<TypeId>,
    },
}

/// Detailed description of a schema conflict and its competing origins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SchemaConflictDetail {
    CardinalityDispute {
        field: FieldId,
        one_origins: Vec<TypeId>,
        many_origins: Vec<TypeId>,
    },
    DisjointPermittedValues {
        field: FieldId,
        origins: Vec<RestrictionOrigin>,
    },
    IncompatibleTargetTypes {
        field: FieldId,
        origins: Vec<RestrictionOrigin>,
    },
    ConflictingDefinitions {
        field: FieldId,
        origins: Vec<OperationId>,
    },
    ConflictingBindingVersions {
        owner: TypeId,
        field: FieldId,
        origins: Vec<OperationId>,
    },
}

/// Effective restrictions combined across a field definition and all active
/// bindings for an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveRestrictions {
    /// Intersection of all finite `permitted` sets (and active choices for
    /// `ValueKind::Choice`). `None` means no finite set restriction applies.
    pub permitted: Option<BTreeSet<Value>>,
    /// Every `target_types` restriction clause that a link target must satisfy.
    /// Within one clause, types are alternatives; across clauses, every clause
    /// must be met.
    pub target_type_clauses: Vec<(RestrictionOrigin, BTreeSet<TypeId>)>,
}

/// Resolved effective binding state for one `FieldId` on an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveField {
    pub field: FieldId,
    pub definition: Option<FieldDefinition>,
    pub bindings: Vec<FieldBinding>,
    pub sources: Vec<TypeId>,
    pub cardinality: EffectiveCardinality,
    pub essential: bool,
    pub default_shown: bool,
    pub shown: bool,
    pub restrictions: EffectiveRestrictions,
    pub schema_conflicts: Vec<SchemaConflictDetail>,
}

/// Disambiguated display label for a field in a picker, inspector, or query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLabel {
    pub field: FieldId,
    pub name: String,
    pub disambiguated: String,
    pub ambiguous_name: bool,
    pub qualifiers: Vec<String>,
}

/// Structured rejection when validating a new value before writing.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum WriteRejection {
    #[error("Field definition {0:?} does not exist")]
    FieldNotFound(FieldId),
    #[error("Field {0:?} is retired and cannot accept new values")]
    FieldRetired(FieldId),
    #[error("Field has an unresolved schema conflict")]
    SchemaConflict(Vec<SchemaConflictDetail>),
    #[error("Value kind {actual:?} does not match field kind {expected:?}")]
    KindMismatch {
        expected: ValueKind,
        actual: ValueKind,
    },
    #[error("Value is not a valid HTTP(S) URL")]
    InvalidUrl,
    #[error("Choice {0:?} is retired or not defined on this field")]
    RetiredOrUnknownChoice(ChoiceId),
    #[error("Value is not in the effective permitted set")]
    DisallowedValue,
    #[error("Target item {0:?} does not satisfy the effective target-type restrictions")]
    InvalidTarget(NodeId),
    #[error("Field allows only one value")]
    CardinalityExceeded,
    #[error("Raw value could not be parsed for kind {0:?}")]
    Unparseable(ValueKind),
    #[error("Entry {0:?} belongs to another item or field")]
    EntryMismatch(EntryId),
}

/// Detailed validation output alongside the shared `Validation` contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailedValidation {
    pub validation: Validation,
    pub effective: EffectiveField,
    pub incomplete: bool,
}

/// Provisional display selection for an entry with concurrent versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvisionalValue<'a> {
    pub origin: OperationId,
    pub value: &'a Option<StoredValue>,
    pub is_provisional: bool,
}

/// Select the deterministic provisional display version for an entry.
///
/// Returns `is_provisional = true` whenever the entry has more than one
/// competing causal version so callers always label provisional displays.
pub fn provisional_value(entry: &FieldEntry) -> Option<ProvisionalValue<'_>> {
    let best = entry.versions.iter().max_by_key(|v| v.origin)?;
    Some(ProvisionalValue {
        origin: best.origin,
        value: &best.value,
        is_provisional: entry.versions.len() > 1,
    })
}

/// Validate an HTTP(S) URL using the same syntax rules as v1 `FieldKind::Url`.
pub fn is_valid_url(raw: &str) -> bool {
    raw.split_once("://").is_some_and(|(scheme, address)| {
        matches!(scheme, "https" | "http")
            && !address.split('/').next().unwrap_or("").is_empty()
            && !address.contains(char::is_whitespace)
    })
}

/// Parse a raw string into a typed `Value` according to `definition`, retaining
/// the original string in `StoredValue`.
pub fn parse_stored_value(definition: &FieldDefinition, raw: &str) -> StoredValue {
    StoredValue {
        typed: parse_value(definition, raw),
        original: Some(raw.to_owned()),
    }
}

/// Parse a raw string into a typed `Value` according to `definition`.
pub fn parse_value(definition: &FieldDefinition, raw: &str) -> Option<Value> {
    match definition.kind {
        ValueKind::Text => Some(Value::Text(raw.to_owned())),
        ValueKind::Number => raw
            .parse::<f64>()
            .ok()
            .and_then(|n| FiniteNumber::try_from(n).ok())
            .map(Value::Number),
        ValueKind::Date => raw.parse::<NaiveDate>().ok().map(Value::Date),
        ValueKind::Url => is_valid_url(raw).then(|| Value::Url(raw.to_owned())),
        ValueKind::Choice => {
            let mut matches = definition
                .choices
                .iter()
                .filter(|c| c.lifecycle == Lifecycle::Live && c.label == raw);
            let first = matches.next()?;
            if matches.next().is_some() {
                // Ambiguous choice label; caller must pick by ChoiceId.
                return None;
            }
            Some(Value::Choice(first.id.clone()))
        }
        ValueKind::Link => raw.parse::<NodeId>().ok().map(Value::Link),
        ValueKind::FileHash => {
            if raw.len() != 64
                || !raw
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            {
                return None;
            }
            let mut hash = [0u8; 32];
            for (index, byte) in hash.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok()?;
            }
            Some(Value::FileHash(hash))
        }
    }
}

/// Resolve effective bindings, restrictions, and schema conflicts for a field
/// on an item.
#[allow(clippy::too_many_arguments)]
pub fn resolve_effective_field(
    field: FieldId,
    definition_versions: &[Version<FieldDefinition>],
    binding_versions_by_owner: &BTreeMap<TypeId, Vec<Version<Option<FieldBinding>>>>,
    effective_types: &BTreeSet<TypeId>,
    taxonomy: &dyn TaxonomyView,
    local_visibility_override: Option<bool>,
) -> EffectiveField {
    let mut schema_conflicts = Vec::new();

    // 1. Definition resolution & concurrent definition conflicts.
    let definition = definition_versions
        .iter()
        .max_by_key(|v| v.origin)
        .map(|v| v.value.clone());
    if definition_versions.len() > 1 {
        let mut origins: Vec<OperationId> = definition_versions.iter().map(|v| v.origin).collect();
        origins.sort();
        schema_conflicts.push(SchemaConflictDetail::ConflictingDefinitions { field, origins });
    }

    // 2. Collect active bindings from the item's live effective types.
    //    The same FieldId inherited by several routes appears once with all
    //    its active binding sources.
    let mut bindings = Vec::new();
    let mut sources = Vec::new();
    for &owner in effective_types {
        if !taxonomy.is_type_live(owner) {
            continue;
        }
        let Some(versions) = binding_versions_by_owner.get(&owner) else {
            continue;
        };
        let live: Vec<(OperationId, &FieldBinding)> = versions
            .iter()
            .filter_map(|v| v.value.as_ref().map(|binding| (v.origin, binding)))
            .collect();
        if let Some((_, first)) = live.first() {
            if live.iter().any(|(_, binding)| binding != first) {
                let mut origins: Vec<OperationId> =
                    live.iter().map(|(origin, _)| *origin).collect();
                origins.sort();
                schema_conflicts.push(SchemaConflictDetail::ConflictingBindingVersions {
                    owner,
                    field,
                    origins,
                });
            }
            if let Some((_, binding)) = live.iter().max_by_key(|(origin, _)| *origin) {
                sources.push(owner);
                bindings.push((*binding).clone());
            }
        }
    }

    // 3. Cardinality resolution (One vs Many dispute).
    let mut one_origins = Vec::new();
    let mut many_origins = Vec::new();
    for binding in &bindings {
        match binding.cardinality {
            Cardinality::One => one_origins.push(binding.owner),
            Cardinality::Many => many_origins.push(binding.owner),
        }
    }
    let cardinality = match (one_origins.is_empty(), many_origins.is_empty()) {
        (false, false) => {
            schema_conflicts.push(SchemaConflictDetail::CardinalityDispute {
                field,
                one_origins: one_origins.clone(),
                many_origins: many_origins.clone(),
            });
            EffectiveCardinality::Conflict {
                one_origins,
                many_origins,
            }
        }
        (true, false) => EffectiveCardinality::Many,
        // Default to One when all bindings are One or no active binding exists.
        _ => EffectiveCardinality::One,
    };

    // 4. Essential & visibility.
    let field_live = definition
        .as_ref()
        .is_some_and(|def| def.lifecycle == Lifecycle::Live);
    let essential = field_live && bindings.iter().any(|b| b.essential);
    let default_shown = bindings.iter().any(|b| b.shown);
    let shown = local_visibility_override.unwrap_or(default_shown);

    // 5. Effective permitted values (set intersection across definition + bindings).
    let mut permitted_sources: Vec<(RestrictionOrigin, BTreeSet<Value>)> = Vec::new();
    if let Some(def) = &definition {
        if def.kind == ValueKind::Choice && !def.choices.is_empty() {
            let live_choices: BTreeSet<Value> = def
                .choices
                .iter()
                .filter(|c| c.lifecycle == Lifecycle::Live)
                .map(|c| Value::Choice(c.id.clone()))
                .collect();
            permitted_sources.push((RestrictionOrigin::FieldDefinition(field), live_choices));
        }
        if let Some(set) = &def.restrictions.permitted {
            permitted_sources.push((RestrictionOrigin::FieldDefinition(field), set.clone()));
        }
    }
    for binding in &bindings {
        if let Some(set) = &binding.restrictions.permitted {
            permitted_sources.push((RestrictionOrigin::Binding(binding.owner), set.clone()));
        }
    }

    let effective_permitted = if let Some((_, first)) = permitted_sources.first() {
        let mut intersection = first.clone();
        for (_, next) in permitted_sources.iter().skip(1) {
            intersection = intersection.intersection(next).cloned().collect();
        }
        if intersection.is_empty() {
            let origins: Vec<RestrictionOrigin> =
                permitted_sources.iter().map(|(o, _)| *o).collect();
            schema_conflicts.push(SchemaConflictDetail::DisjointPermittedValues { field, origins });
        }
        Some(intersection)
    } else {
        None
    };

    // 6. Effective target-type clauses (conjunction across restrictions,
    //    alternatives within each restriction).
    let mut target_type_clauses: Vec<(RestrictionOrigin, BTreeSet<TypeId>)> = Vec::new();
    if let Some(def) = &definition
        && let Some(types) = &def.restrictions.target_types
    {
        target_type_clauses.push((RestrictionOrigin::FieldDefinition(field), types.clone()));
    }
    for binding in &bindings {
        if let Some(types) = &binding.restrictions.target_types {
            target_type_clauses.push((RestrictionOrigin::Binding(binding.owner), types.clone()));
        }
    }

    if !target_type_clauses.is_empty() {
        let non_link_field = definition
            .as_ref()
            .is_some_and(|def| def.kind != ValueKind::Link);
        let unsatisfiable_origins: Vec<RestrictionOrigin> = target_type_clauses
            .iter()
            .filter(|(_, allowed)| !allowed.iter().any(|ty| taxonomy.is_type_live(*ty)))
            .map(|(origin, _)| *origin)
            .collect();
        if non_link_field {
            let origins = target_type_clauses.iter().map(|(o, _)| *o).collect();
            schema_conflicts.push(SchemaConflictDetail::IncompatibleTargetTypes { field, origins });
        } else if !unsatisfiable_origins.is_empty() {
            schema_conflicts.push(SchemaConflictDetail::IncompatibleTargetTypes {
                field,
                origins: unsatisfiable_origins,
            });
        }
    }

    EffectiveField {
        field,
        definition,
        bindings,
        sources,
        cardinality,
        essential,
        default_shown,
        shown,
        restrictions: EffectiveRestrictions {
            permitted: effective_permitted,
            target_type_clauses,
        },
        schema_conflicts,
    }
}

/// Validate a single typed `Value` against a field definition and effective
/// restrictions. Returns the first violation's `DiagnosticKind` if invalid.
pub fn validate_typed_value(
    definition: &FieldDefinition,
    restrictions: &EffectiveRestrictions,
    taxonomy: &dyn TaxonomyView,
    value: &Value,
) -> Option<DiagnosticKind> {
    if value.kind() != definition.kind {
        return Some(DiagnosticKind::DisallowedValue);
    }
    match value {
        Value::Url(url) if !is_valid_url(url) => return Some(DiagnosticKind::DisallowedValue),
        Value::Choice(choice_id) => {
            let is_live_choice = definition
                .choices
                .iter()
                .any(|c| c.id == *choice_id && c.lifecycle == Lifecycle::Live);
            if !is_live_choice {
                return Some(DiagnosticKind::DisallowedValue);
            }
        }
        Value::Link(target) if !restrictions.target_type_clauses.is_empty() => {
            if !taxonomy.is_item_live(*target) {
                return Some(DiagnosticKind::InvalidTarget);
            }
            let target_types = taxonomy.effective_types(*target);
            let satisfies_all = restrictions.target_type_clauses.iter().all(|(_, allowed)| {
                allowed
                    .iter()
                    .any(|required| satisfies_target_type(taxonomy, &target_types, *required))
            });
            if !satisfies_all {
                return Some(DiagnosticKind::InvalidTarget);
            }
        }
        _ => {}
    }

    if let Some(permitted) = &restrictions.permitted
        && !permitted.contains(value)
    {
        return Some(DiagnosticKind::DisallowedValue);
    }

    None
}

/// Validate a prospective new value before writing it to `item` / `field`.
///
/// Enforces compatible restrictions together and refuses writes when a schema
/// conflict is unresolved or cardinality would be exceeded.
pub fn validate_new_value(
    effective: &EffectiveField,
    existing_entries: &[&FieldEntry],
    taxonomy: &dyn TaxonomyView,
    value: &Value,
    target_entry: Option<EntryId>,
) -> Result<(), WriteRejection> {
    let definition = effective
        .definition
        .as_ref()
        .ok_or(WriteRejection::FieldNotFound(effective.field))?;
    if definition.lifecycle != Lifecycle::Live {
        return Err(WriteRejection::FieldRetired(effective.field));
    }
    if !effective.schema_conflicts.is_empty() {
        return Err(WriteRejection::SchemaConflict(
            effective.schema_conflicts.clone(),
        ));
    }

    // Check cardinality when creating a new entry on a `One` field.
    if effective.cardinality == EffectiveCardinality::One {
        let other_active = existing_entries.iter().any(|entry| {
            is_entry_active(entry) && target_entry.is_none_or(|target| target != entry.id)
        });
        if other_active {
            return Err(WriteRejection::CardinalityExceeded);
        }
    }

    if value.kind() != definition.kind {
        return Err(WriteRejection::KindMismatch {
            expected: definition.kind,
            actual: value.kind(),
        });
    }

    match value {
        Value::Url(url) if !is_valid_url(url) => return Err(WriteRejection::InvalidUrl),
        Value::Choice(choice_id) => {
            let is_live_choice = definition
                .choices
                .iter()
                .any(|c| c.id == *choice_id && c.lifecycle == Lifecycle::Live);
            if !is_live_choice {
                return Err(WriteRejection::RetiredOrUnknownChoice(choice_id.clone()));
            }
        }
        Value::Link(target) if !effective.restrictions.target_type_clauses.is_empty() => {
            if !taxonomy.is_item_live(*target) {
                return Err(WriteRejection::InvalidTarget(*target));
            }
            let target_types = taxonomy.effective_types(*target);
            let satisfies_all =
                effective
                    .restrictions
                    .target_type_clauses
                    .iter()
                    .all(|(_, allowed)| {
                        allowed.iter().any(|required| {
                            satisfies_target_type(taxonomy, &target_types, *required)
                        })
                    });
            if !satisfies_all {
                return Err(WriteRejection::InvalidTarget(*target));
            }
        }
        _ => {}
    }

    if let Some(permitted) = &effective.restrictions.permitted
        && !permitted.contains(value)
    {
        return Err(WriteRejection::DisallowedValue);
    }

    Ok(())
}

/// Whether an entry currently occupies a live value slot (i.e. not empty and
/// not cleanly tombstoned by a single `None` version).
pub fn is_entry_active(entry: &FieldEntry) -> bool {
    !entry.versions.is_empty() && !(entry.versions.len() == 1 && entry.versions[0].value.is_none())
}

/// Validate all stored entries for `(item, field)` against the resolved
/// `EffectiveField`, exposing legacy and concurrent exceptions without ever
/// rewriting stored data.
pub fn validate_entries(
    item: NodeId,
    effective: EffectiveField,
    entries: &[&FieldEntry],
    taxonomy: &dyn TaxonomyView,
) -> DetailedValidation {
    let field = effective.field;
    let mut diag_set: BTreeSet<(Option<EntryId>, DiagnosticKind)> = BTreeSet::new();

    if !effective.schema_conflicts.is_empty() {
        diag_set.insert((None, DiagnosticKind::SchemaConflict));
    }

    let mut active_entries: Vec<&FieldEntry> = entries
        .iter()
        .copied()
        .filter(|entry| is_entry_active(entry))
        .collect();
    active_entries.sort_by_key(|entry| entry.id);

    let excess_values =
        effective.cardinality == EffectiveCardinality::One && active_entries.len() > 1;
    if excess_values {
        diag_set.insert((None, DiagnosticKind::ExcessValues));
    }

    let mut agreed_set: BTreeSet<Value> = BTreeSet::new();
    let allow_agreed = effective.schema_conflicts.is_empty() && !excess_values;

    for entry in &active_entries {
        if entry.versions.len() > 1 {
            diag_set.insert((Some(entry.id), DiagnosticKind::ValueConflict));
            for version in &entry.versions {
                if let Some(stored) = &version.value {
                    match &stored.typed {
                        None => {
                            diag_set.insert((Some(entry.id), DiagnosticKind::Unparseable));
                        }
                        Some(val) => {
                            if let Some(def) = &effective.definition
                                && let Some(kind) = validate_typed_value(
                                    def,
                                    &effective.restrictions,
                                    taxonomy,
                                    val,
                                )
                            {
                                diag_set.insert((Some(entry.id), kind));
                            }
                        }
                    }
                }
            }
            continue;
        }

        // Single agreed version on this entry.
        let Some(stored) = entry.versions.first().and_then(|v| v.value.as_ref()) else {
            continue;
        };
        match &stored.typed {
            None => {
                diag_set.insert((Some(entry.id), DiagnosticKind::Unparseable));
            }
            Some(val) => {
                if let Some(def) = &effective.definition {
                    if let Some(kind) =
                        validate_typed_value(def, &effective.restrictions, taxonomy, val)
                    {
                        diag_set.insert((Some(entry.id), kind));
                    } else if allow_agreed {
                        agreed_set.insert(val.clone());
                    }
                }
            }
        }
    }

    let has_agreed_nonblank = agreed_set.iter().any(|value| !value.is_blank());
    let incomplete = effective.essential && !has_agreed_nonblank;
    if incomplete {
        diag_set.insert((None, DiagnosticKind::MissingEssential));
    }

    let diagnostics = diag_set
        .into_iter()
        .map(|(entry, kind)| Diagnostic {
            item,
            field,
            entry,
            kind,
        })
        .collect();

    DetailedValidation {
        validation: Validation {
            agreed: agreed_set.into_iter().collect(),
            diagnostics,
        },
        effective,
        incomplete,
    }
}

/// Produce disambiguated display labels for a set of fields.
///
/// Two distinct `FieldId`s with the same display name keep both IDs and are
/// qualified with their owning type names (or a stable ID tag fallback if no
/// type name is available). Renaming either field updates labels immediately.
pub fn disambiguate_fields(
    fields: &[(FieldId, &str, &[TypeId])],
    taxonomy: &dyn TaxonomyView,
) -> Vec<FieldLabel> {
    let mut name_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for &(_, name, _) in fields {
        *name_counts.entry(name).or_default() += 1;
    }

    let mut labels = fields
        .iter()
        .map(|&(field, name, sources)| {
            let ambiguous_name = name_counts.get(name).copied().unwrap_or(0) > 1;
            let mut qualifiers: Vec<String> = sources
                .iter()
                .map(|&ty| {
                    taxonomy
                        .type_display_name(ty)
                        .unwrap_or_else(|| format_type_fallback(ty))
                })
                .collect();
            qualifiers.sort();
            qualifiers.dedup();

            let disambiguated = if !ambiguous_name {
                name.to_owned()
            } else if !qualifiers.is_empty() {
                format!("{name} ({})", qualifiers.join(", "))
            } else {
                format!("{name} ({})", format_field_fallback(field))
            };

            FieldLabel {
                field,
                name: name.to_owned(),
                disambiguated,
                ambiguous_name,
                qualifiers,
            }
        })
        .collect::<Vec<_>>();

    let mut label_counts: BTreeMap<String, usize> = BTreeMap::new();
    for label in &labels {
        *label_counts.entry(label.disambiguated.clone()).or_default() += 1;
    }
    let mut reserved: BTreeSet<String> = labels
        .iter()
        .filter(|l| label_counts.get(&l.disambiguated).copied().unwrap_or(0) == 1)
        .map(|l| l.disambiguated.clone())
        .collect();
    for label in &mut labels {
        if label_counts.get(&label.disambiguated).copied().unwrap_or(0) > 1 {
            let base = label.disambiguated.clone();
            let id_tag = format_field_fallback(label.field);
            let mut candidate = format!("{base} [{id_tag}]");
            let mut counter = 2usize;
            while !reserved.insert(candidate.clone()) {
                candidate = format!("{base} [{id_tag} #{counter}]");
                counter += 1;
            }
            label.disambiguated = candidate;
        }
    }
    labels
}

fn format_type_fallback(ty: TypeId) -> String {
    match ty {
        TypeId::Item(node) => node.external_id(),
        TypeId::LegacyCompanion(node) => format!("legacy:{}", node.external_id()),
    }
}

fn format_field_fallback(field: FieldId) -> String {
    match field {
        FieldId::Builtin { tag, slot } => format!("{}:{slot}", tag.name()),
        FieldId::Custom(op) => format!("custom:{:x}-{}", op.clock, op.device),
        FieldId::Graph(c) => format!(
            "graph:{:x}-{}:{}",
            c.operation.clock, c.operation.device, c.slot
        ),
    }
}

/// Merge two `Restrictions` by intersecting `permitted` sets and taking the
/// union of `target_types` clauses (convenience helper for callers).
pub fn is_restrictions_empty(r: &Restrictions) -> bool {
    r.permitted.is_none() && r.target_types.is_none()
}

#[cfg(test)]
mod rc36_tests {
    use super::*;
    use crate::graph::{Creation, GraphOpId, OperationId, Version};
    use crate::model::OpId;

    #[test]
    fn rc36_cr250_020() {
        let item = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let field = FieldId::Custom(OpId {
            clock: 2,
            device: 1,
        });
        let op = OperationId::Graph(GraphOpId {
            clock: 3,
            device: 1,
        });
        let entry_id = EntryId::Created(Creation {
            operation: GraphOpId {
                clock: 3,
                device: 1,
            },
            slot: 0,
        });
        let entry = FieldEntry {
            id: entry_id,
            item,
            field,
            versions: vec![Version {
                origin: op,
                value: Some(StoredValue {
                    typed: Some(Value::Text("orphan".into())),
                    original: Some("orphan".into()),
                }),
            }],
        };

        let taxonomy = StaticTaxonomy::default();
        let effective = resolve_effective_field(
            field,
            &[],
            &BTreeMap::new(),
            &BTreeSet::new(),
            &taxonomy,
            None,
        );
        assert!(effective.definition.is_none());

        let detailed = validate_entries(item, effective, &[&entry], &taxonomy);
        assert!(
            detailed.validation.agreed.is_empty(),
            "entry without field definition must not be reported as agreed, got {:?}",
            detailed.validation.agreed
        );
    }

    #[test]
    fn rc36_cr250_021() {
        let source_ty = TypeId::LegacyCompanion(NodeId::Note(OpId {
            clock: 1,
            device: 1,
        }));
        let mut taxonomy = StaticTaxonomy::default();
        taxonomy.set_type_name(source_ty, "Source");

        let f1 = FieldId::Custom(OpId {
            clock: 10,
            device: 1,
        });
        let f2 = FieldId::Custom(OpId {
            clock: 11,
            device: 1,
        });
        let f3 = FieldId::Custom(OpId {
            clock: 12,
            device: 1,
        });
        let f1_suffix = format_field_fallback(f1);
        let colliding_name = format!("Date (Source) [{f1_suffix}]");

        let labels = disambiguate_fields(
            &[
                (f1, "Date", &[source_ty]),
                (f2, "Date", &[source_ty]),
                (f3, colliding_name.as_str(), &[source_ty]),
            ],
            &taxonomy,
        );
        let unique: BTreeSet<&str> = labels.iter().map(|l| l.disambiguated.as_str()).collect();
        assert_eq!(
            unique.len(),
            labels.len(),
            "all disambiguated labels must be unique after suffixing, got {:?}",
            labels
                .iter()
                .map(|l| l.disambiguated.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(labels[2].disambiguated, colliding_name);
    }

    #[test]
    fn cr265_4972635428_live_ancestor_reachable_through_retired_type() {
        let item = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let child = TypeId::LegacyCompanion(NodeId::Note(OpId {
            clock: 2,
            device: 1,
        }));
        let retired_mid = TypeId::LegacyCompanion(NodeId::Note(OpId {
            clock: 3,
            device: 1,
        }));
        let live_grand = TypeId::LegacyCompanion(NodeId::Note(OpId {
            clock: 4,
            device: 1,
        }));

        let mut taxonomy = StaticTaxonomy::default();
        taxonomy.set_effective_types(item, [child]);
        taxonomy.set_type_parents(child, [retired_mid]);
        taxonomy.set_type_parents(retired_mid, [live_grand]);
        // Cycle through retired node must still terminate cleanly.
        taxonomy.set_type_parents(live_grand, [retired_mid]);
        taxonomy.retire_type(retired_mid);

        let effective = taxonomy.effective_types(item, &|ty| taxonomy.is_type_live(ty));
        assert_eq!(
            effective,
            BTreeSet::from([child, live_grand]),
            "live grandparent must remain reachable through retired parent"
        );
    }
}
