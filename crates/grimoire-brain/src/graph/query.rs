//! Session 8 owns parsing, validation and simple compilation, and session 9
//! owns recursive execution. Keep saved queries engine-independent and keep
//! the exact legacy filters, including text ranking and raw field equality.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::graph::edges::{EdgeId, EdgeKind, UnavailableEndpoint};
use crate::graph::fields::{DiagnosticKind, Value};
use crate::graph::items::{Parent, PlacementId};
use crate::graph::taxonomy::TypeId;
use crate::graph::{NotBuiltYet, OperationId};
use crate::library::EditionKey;
use crate::model::{FieldId, NodeId};
use crate::schema::SavedQuery;

pub mod check;
pub mod parser;
pub mod rules;
pub mod runner;
pub mod sql;

pub use check::{
    CheckedLegacyQuery, CheckedQuery, ColumnKind, ExecutionKind, Stratum, check_definition,
};
pub use parser::{
    BindingTarget, NameCatalog, parse_and_bind, parse_query, render_query, render_stable_query,
};
pub use sql::{
    CompiledSql, QUERY_SCHEMA_SQL, ReferenceStore, SqlCompileError, SqlParam, compile_simple,
    eval_reference, literal_phrase,
};

pub const QUERY_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDefinition {
    pub version: u32,
    pub definition: QueryDefinition,
}

impl From<SavedQuery> for SavedDefinition {
    fn from(query: SavedQuery) -> Self {
        Self {
            version: QUERY_VERSION,
            definition: QueryDefinition::Legacy(query),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryDefinition {
    Legacy(SavedQuery),
    Advanced(Query),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    pub columns: Vec<Term>,
    pub body: Vec<Clause>,
    pub rules: Vec<Rule>,
}

/// Repeated heads with one predicate name are rule alternatives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub parameters: Vec<String>,
    pub body: Vec<Clause>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Clause {
    Positive(Atom),
    Negative(Atom),
    Compare {
        left: Term,
        operator: Comparison,
        right: Term,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Atom {
    pub relation: Relation,
    pub terms: Vec<Term>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Relation {
    Item,
    Text,
    Tag,
    TagUnder,
    DirectType,
    Type,
    Extends,
    Value,
    Edge,
    Placed,
    Source,
    Incomplete,
    Conflict,
    Alternative,
    Unresolved,
    Rule(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Term {
    Variable(String),
    Literal(Cell),
    Wildcard,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Cell {
    Item(NodeId),
    Parent(Parent),
    Placement(PlacementId),
    Edge(EdgeId),
    EdgeKind(EdgeKind),
    Type(TypeId),
    Field(FieldId),
    Value(Value),
    Operation(OperationId),
    Edition(EditionKey),
    Diagnostic(DiagnosticKind),
    Unavailable(UnavailableEndpoint),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub text_bytes: usize,
    pub rules: usize,
    pub clauses: usize,
    pub rows: usize,
    pub page_rows: usize,
    pub candidates: usize,
    pub wall_time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            text_bytes: 16 * 1024,
            rules: 32,
            clauses: 128,
            rows: 1_000,
            page_rows: 100,
            candidates: 50_000,
            wall_time: Duration::from_secs(1),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CancelHandle(Arc<AtomicBool>);

impl CancelHandle {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    TextBytes,
    Rules,
    Clauses,
    Rows,
    StagedCandidates,
    WallTime,
    ScratchSpace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryProblem {
    pub message: String,
    pub span: Option<std::ops::Range<usize>>,
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error(transparent)]
    NotBuiltYet(#[from] NotBuiltYet),
    #[error("Unsupported Brain query version {0}")]
    UnsupportedVersion(u32),
    #[error("Invalid Brain query")]
    Invalid(Vec<QueryProblem>),
}

pub trait QueryCompiler {
    type Checked;

    fn parse(&self, _text: &str, _limits: Limits) -> Result<Query, QueryError> {
        Err(NotBuiltYet.into())
    }

    fn check(&self, query: &SavedDefinition, _limits: Limits) -> Result<Self::Checked, QueryError> {
        if query.version != QUERY_VERSION {
            return Err(QueryError::UnsupportedVersion(query.version));
        }
        Err(NotBuiltYet.into())
    }
}

/// Default implementation of [`QueryCompiler`] for Brain queries.
#[derive(Clone, Copy, Debug, Default)]
pub struct StandardQueryCompiler;

impl QueryCompiler for StandardQueryCompiler {
    type Checked = CheckedQuery;

    fn parse(&self, text: &str, limits: Limits) -> Result<Query, QueryError> {
        parser::parse_query(text, limits)
    }

    fn check(&self, query: &SavedDefinition, limits: Limits) -> Result<Self::Checked, QueryError> {
        check::check_definition(query, limits)
    }
}
