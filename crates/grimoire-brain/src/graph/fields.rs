//! Session 5 owns field validation, inheritance and schema previews. Keep
//! FieldId, typed equality, raw imported values and causal provenance stable.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::graph::taxonomy::TypeId;
use crate::graph::{Creation, Lifecycle, NotBuiltYet, Version};
use crate::model::{FieldId, NodeId};

pub mod commands;
pub mod preview;
pub mod store;
pub mod validate;

pub use commands::{FIELDS_PAYLOAD_VERSION, FieldCommand, MultiValueRegister};
pub use preview::{
    PinnedSchemaPreview, PreviewConfirmError, PreviewSummary, confirm_preview, preview_schema,
    refresh_preview,
};
pub use store::{FieldStore, FieldValidator, TextSaveOutcome};
pub use validate::{
    DetailedValidation, EffectiveCardinality, EffectiveField, EffectiveRestrictions, FieldLabel,
    ProvisionalValue, RestrictionOrigin, SchemaConflictDetail, StaticTaxonomy, TaxonomyView,
    WriteRejection, disambiguate_fields, is_entry_active, is_valid_url, parse_stored_value,
    parse_value, provisional_value, resolve_effective_field, validate_entries, validate_new_value,
    validate_typed_value,
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// Decode the round-trippable decimal directly so JSON parser rounding does
// not change a stored query literal or an equality key.
#[serde(try_from = "String", into = "String")]
pub struct FiniteNumber(f64);

impl TryFrom<f64> for FiniteNumber {
    type Error = &'static str;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        if value.is_finite() {
            // Normalize the two signed zero encodings for equality and sorting.
            Ok(Self(if value == 0.0 { 0.0 } else { value }))
        } else {
            Err("Expected a finite Brain field number")
        }
    }
}

impl From<FiniteNumber> for f64 {
    fn from(value: FiniteNumber) -> Self {
        value.0
    }
}

impl TryFrom<String> for FiniteNumber {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_from(
            value
                .parse::<f64>()
                .map_err(|_| "Invalid Brain field number")?,
        )
    }
}

impl From<FiniteNumber> for String {
    fn from(value: FiniteNumber) -> Self {
        value.0.to_string()
    }
}

impl Eq for FiniteNumber {}

impl PartialOrd for FiniteNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FiniteNumber {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ChoiceId {
    Legacy { field: FieldId, label: String },
    Created(Creation),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Value {
    Text(String),
    Number(FiniteNumber),
    Date(NaiveDate),
    Url(String),
    Choice(ChoiceId),
    Link(NodeId),
    FileHash([u8; 32]),
}

impl Value {
    pub fn kind(&self) -> ValueKind {
        match self {
            Self::Text(_) => ValueKind::Text,
            Self::Number(_) => ValueKind::Number,
            Self::Date(_) => ValueKind::Date,
            Self::Url(_) => ValueKind::Url,
            Self::Choice(_) => ValueKind::Choice,
            Self::Link(_) => ValueKind::Link,
            Self::FileHash(_) => ValueKind::FileHash,
        }
    }

    pub fn is_blank(&self) -> bool {
        match self {
            Self::Text(s) | Self::Url(s) => s.trim().is_empty(),
            Self::Number(_)
            | Self::Date(_)
            | Self::Choice(_)
            | Self::Link(_)
            | Self::FileHash(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueKind {
    Text,
    Number,
    Date,
    Url,
    Choice,
    Link,
    FileHash,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: ChoiceId,
    pub label: String,
    pub lifecycle: Lifecycle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restrictions {
    pub permitted: Option<BTreeSet<Value>>,
    pub target_types: Option<BTreeSet<TypeId>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDefinition {
    pub id: FieldId,
    pub name: String,
    pub kind: ValueKind,
    pub restrictions: Restrictions,
    pub choices: Vec<Choice>,
    pub lifecycle: Lifecycle,
}

impl FieldDefinition {
    /// Look up a choice's display label by stable `ChoiceId`, including retired
    /// choices so old assignments remain readable.
    pub fn choice_label(&self, id: &ChoiceId) -> Option<&str> {
        self.choices
            .iter()
            .find(|choice| choice.id == *id)
            .map(|choice| choice.label.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cardinality {
    One,
    Many,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldBinding {
    pub owner: TypeId,
    pub field: FieldId,
    pub cardinality: Cardinality,
    pub essential: bool,
    pub shown: bool,
    pub restrictions: Restrictions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EntryId {
    Legacy { item: NodeId, field: FieldId },
    Created(Creation),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredValue {
    pub typed: Option<Value>,
    pub original: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldEntry {
    pub id: EntryId,
    pub item: NodeId,
    pub field: FieldId,
    /// None is a removal. A value with no typed representation is retained
    /// for diagnosis and recovery.
    pub versions: Vec<Version<Option<StoredValue>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DiagnosticKind {
    MissingEssential,
    Unparseable,
    DisallowedValue,
    InvalidTarget,
    ExcessValues,
    ValueConflict,
    SchemaConflict,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub item: NodeId,
    pub field: FieldId,
    pub entry: Option<EntryId>,
    pub kind: DiagnosticKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Validation {
    pub agreed: Vec<Value>,
    pub diagnostics: Vec<Diagnostic>,
}

pub trait FieldValidation {
    fn validate_field(&self, _item: NodeId, _field: FieldId) -> Result<Validation, NotBuiltYet> {
        Err(NotBuiltYet)
    }
}
