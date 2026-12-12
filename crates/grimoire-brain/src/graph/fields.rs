//! Session 5 owns field validation, inheritance and schema previews. Keep
//! FieldId, typed equality, raw imported values and causal provenance stable.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::graph::taxonomy::TypeId;
use crate::graph::{Creation, Lifecycle, NotBuiltYet, Version};
use crate::model::{FieldId, NodeId};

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
