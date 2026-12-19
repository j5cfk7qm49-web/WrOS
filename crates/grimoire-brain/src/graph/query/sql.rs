//! Parameterized SQL compiler for legacy and non-recursive Brain queries,
//! together with the in-memory reference evaluator used to verify query
//! semantics across fixtures.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use thiserror::Error;

use crate::graph::OperationId;
use crate::graph::edges::{EdgeId, EdgeKind, UnavailableEndpoint};
use crate::graph::fields::{DiagnosticKind, Value, ValueKind};
use crate::graph::items::{ItemStatus, Parent, PlacementId};
use crate::graph::query::check::{
    CheckedAdvancedQuery, CheckedLegacyQuery, CheckedQuery, ColumnKind, MAX_TEXT_QUERY_BYTES,
    value_kind,
};
use crate::graph::query::parser::{
    encode_choice_id, encode_diagnostic_kind, encode_edge_id, encode_edge_kind, encode_edition_key,
    encode_field_id, encode_hash, encode_operation_id, encode_parent, encode_placement_id,
    encode_type_id, encode_unavailable_endpoint,
};
use crate::graph::query::{Atom, Cell, Clause, Comparison, Relation, Rule, Term};
use crate::graph::taxonomy::{TagId, TypeId};
use crate::library::EditionKey;
use crate::model::{FieldId, NodeId};
use crate::schema::SavedQuery;

/// SQLite schema for the indexed Brain query tables targeted by [`compile_simple`].
pub const QUERY_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS graph_items (
    rowid INTEGER PRIMARY KEY AUTOINCREMENT,
    item TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL,
    body_json TEXT NOT NULL,
    status TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_graph_items_status ON graph_items(status, item);

CREATE VIRTUAL TABLE IF NOT EXISTS graph_fts USING fts5(
    body, content='', contentless_delete=1
);
CREATE TRIGGER IF NOT EXISTS graph_fts_insert AFTER INSERT ON graph_items BEGIN
    INSERT INTO graph_fts(rowid, body) VALUES (NEW.rowid, NEW.body);
END;
CREATE TRIGGER IF NOT EXISTS graph_fts_update AFTER UPDATE OF body ON graph_items
WHEN OLD.body <> NEW.body BEGIN
    DELETE FROM graph_fts WHERE rowid = OLD.rowid;
    INSERT INTO graph_fts(rowid, body) VALUES (NEW.rowid, NEW.body);
END;
CREATE TRIGGER IF NOT EXISTS graph_fts_delete AFTER DELETE ON graph_items BEGIN
    DELETE FROM graph_fts WHERE rowid = OLD.rowid;
END;

CREATE TABLE IF NOT EXISTS graph_tags (
    item TEXT NOT NULL,
    tag TEXT NOT NULL,
    PRIMARY KEY (item, tag)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_tags_tag ON graph_tags(tag, item);

CREATE TABLE IF NOT EXISTS graph_tag_parents (
    child TEXT NOT NULL,
    parent TEXT NOT NULL,
    PRIMARY KEY (child, parent)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_tag_parents_parent ON graph_tag_parents(parent, child);

CREATE TABLE IF NOT EXISTS graph_direct_types (
    item TEXT NOT NULL,
    type_id TEXT NOT NULL,
    PRIMARY KEY (item, type_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_direct_types_type ON graph_direct_types(type_id, item);

CREATE TABLE IF NOT EXISTS graph_type_extends (
    child TEXT NOT NULL,
    parent TEXT NOT NULL,
    PRIMARY KEY (child, parent)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_type_extends_parent ON graph_type_extends(parent, child);

CREATE TABLE IF NOT EXISTS graph_values (
    item TEXT NOT NULL,
    field TEXT NOT NULL,
    value_kind TEXT NOT NULL,
    sort_key TEXT NOT NULL,
    num_val REAL,
    text_val TEXT,
    raw_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_graph_values_item_field ON graph_values(item, field);
CREATE INDEX IF NOT EXISTS idx_graph_values_field_sort ON graph_values(field, value_kind, sort_key, item);

CREATE TABLE IF NOT EXISTS graph_legacy_fields (
    item TEXT NOT NULL,
    field TEXT NOT NULL,
    raw_value TEXT NOT NULL,
    PRIMARY KEY (item, field)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_legacy_fields_fv ON graph_legacy_fields(field, raw_value, item);

CREATE TABLE IF NOT EXISTS graph_edges (
    edge TEXT PRIMARY KEY,
    from_item TEXT NOT NULL,
    kind TEXT NOT NULL,
    to_item TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_edges_from ON graph_edges(from_item, kind, to_item);
CREATE INDEX IF NOT EXISTS idx_graph_edges_to ON graph_edges(to_item, kind, from_item);

CREATE TABLE IF NOT EXISTS graph_placements (
    placement TEXT PRIMARY KEY,
    parent TEXT NOT NULL,
    parent_item TEXT,
    child TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_graph_placements_parent ON graph_placements(parent, child);
CREATE INDEX IF NOT EXISTS idx_graph_placements_child ON graph_placements(child, parent);

CREATE TABLE IF NOT EXISTS graph_sources (
    item TEXT NOT NULL,
    edition TEXT NOT NULL,
    PRIMARY KEY (item, edition)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS graph_incomplete (
    item TEXT PRIMARY KEY
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS graph_conflicts (
    item TEXT NOT NULL,
    field TEXT NOT NULL,
    kind TEXT NOT NULL,
    PRIMARY KEY (item, field, kind)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS graph_alternatives (
    item TEXT NOT NULL,
    field TEXT NOT NULL,
    value_kind TEXT NOT NULL,
    sort_key TEXT NOT NULL,
    num_val REAL,
    text_val TEXT,
    raw_json TEXT NOT NULL,
    operation TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_graph_alternatives_item_field ON graph_alternatives(item, field);

CREATE TABLE IF NOT EXISTS graph_unresolved (
    edge TEXT NOT NULL,
    target TEXT NOT NULL,
    reason TEXT NOT NULL,
    PRIMARY KEY (edge, target, reason)
) WITHOUT ROWID;
";

#[derive(Clone, Debug, PartialEq)]
pub enum SqlParam {
    Text(String),
    Integer(i64),
    Real(f64),
    Blob(Vec<u8>),
    Null,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSpec {
    pub name: String,
    pub kind: ColumnKind,
}

/// SQLite supports at most 64 tables in a single join.
pub(crate) const MAX_SQLITE_JOIN_TABLES: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct CompiledSql {
    pub sql: String,
    pub params: Vec<SqlParam>,
    pub columns: Vec<ColumnSpec>,
    /// True for `SavedQuery::Text`, which preserves FTS5 relevance ranking
    /// rather than alphabetical total sort.
    pub preserves_legacy_order: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SqlCompileError {
    #[error("Query uses recursive rules and requires the fixed-point rule runner")]
    RequiresRecursiveRunner,
    #[error("Search text exceeds {MAX_TEXT_QUERY_BYTES} bytes")]
    TextTooLong,
    #[error("Internal query compilation error: {0}")]
    Internal(String),
}

/// Exact WrOS FTS5 phrase quoting: wraps trimmed text in double quotes and
/// doubles embedded quotes so punctuation or FTS operators stay literal data.
pub fn literal_phrase(value: &str) -> Result<Option<String>, SqlCompileError> {
    let trimmed = value.trim();
    if trimmed.len() > MAX_TEXT_QUERY_BYTES {
        return Err(SqlCompileError::TextTooLong);
    }
    Ok((!trimmed.is_empty()).then(|| format!("\"{}\"", trimmed.replace('"', "\"\""))))
}

/// Compile a checked legacy or non-recursive advanced query into parameterized SQLite SQL.
pub fn compile_simple(
    checked: &CheckedQuery,
    limit: usize,
    offset: usize,
) -> Result<CompiledSql, SqlCompileError> {
    match checked {
        CheckedQuery::Legacy(legacy) => compile_legacy(legacy, limit, offset),
        CheckedQuery::Advanced(adv) => {
            if adv.execution != crate::graph::query::check::ExecutionKind::Simple {
                return Err(SqlCompileError::RequiresRecursiveRunner);
            }
            compile_advanced(adv, limit, offset)
        }
    }
}

fn compile_legacy(
    legacy: &CheckedLegacyQuery,
    limit: usize,
    offset: usize,
) -> Result<CompiledSql, SqlCompileError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);
    let columns = vec![ColumnSpec {
        name: "item".to_string(),
        kind: ColumnKind::Item,
    }];

    match &legacy.query {
        SavedQuery::Text(text) => {
            let Some(pattern) = literal_phrase(text)? else {
                return Ok(CompiledSql {
                    sql: "SELECT item FROM graph_items WHERE 0 LIMIT ?1 OFFSET ?2".to_string(),
                    params: vec![SqlParam::Integer(limit_i64), SqlParam::Integer(offset_i64)],
                    columns,
                    preserves_legacy_order: true,
                });
            };
            Ok(CompiledSql {
                sql: "WITH candidates AS MATERIALIZED (SELECT rowid, rank FROM graph_fts WHERE graph_fts MATCH ?1 ORDER BY rowid LIMIT 128) SELECT items.item FROM candidates JOIN graph_items AS items ON items.rowid = candidates.rowid WHERE items.status IN ('live', 'unfiled') ORDER BY candidates.rank, candidates.rowid LIMIT ?2 OFFSET ?3".to_string(),
                params: vec![
                    SqlParam::Text(pattern),
                    SqlParam::Integer(limit_i64),
                    SqlParam::Integer(offset_i64),
                ],
                columns,
                preserves_legacy_order: true,
            })
        }
        SavedQuery::Tagged(tag) => Ok(CompiledSql {
            sql: "SELECT hit.item FROM graph_tags AS hit JOIN graph_items AS items ON items.item = hit.item WHERE items.status IN ('live', 'unfiled') AND hit.tag = ?1 ORDER BY hit.item LIMIT ?2 OFFSET ?3".to_string(),
            params: vec![
                SqlParam::Text(tag.external_id()),
                SqlParam::Integer(limit_i64),
                SqlParam::Integer(offset_i64),
            ],
            columns,
            preserves_legacy_order: false,
        }),
        SavedQuery::Field { field, value } => Ok(CompiledSql {
            sql: "SELECT hit.item FROM graph_legacy_fields AS hit JOIN graph_items AS items ON items.item = hit.item WHERE items.status IN ('live', 'unfiled') AND hit.field = ?1 AND hit.raw_value = ?2 ORDER BY hit.item LIMIT ?3 OFFSET ?4".to_string(),
            params: vec![
                SqlParam::Text(encode_field_id(*field)),
                SqlParam::Text(value.clone()),
                SqlParam::Integer(limit_i64),
                SqlParam::Integer(offset_i64),
            ],
            columns,
            preserves_legacy_order: false,
        }),
        SavedQuery::LinksTo(target) => Ok(CompiledSql {
            sql: "SELECT DISTINCT e.from_item FROM graph_edges AS e JOIN graph_items AS items ON items.item = e.from_item WHERE items.status IN ('live', 'unfiled') AND e.kind = ?1 AND e.to_item = ?2 ORDER BY e.from_item LIMIT ?3 OFFSET ?4".to_string(),
            params: vec![
                SqlParam::Text(encode_edge_kind(EdgeKind::Plain)),
                SqlParam::Text(target.external_id()),
                SqlParam::Integer(limit_i64),
                SqlParam::Integer(offset_i64),
            ],
            columns,
            preserves_legacy_order: false,
        }),
        SavedQuery::LinksFrom(node) => Ok(CompiledSql {
            sql: "SELECT DISTINCT e.to_item FROM graph_edges AS e JOIN graph_items AS items ON items.item = e.to_item WHERE items.status IN ('live', 'unfiled') AND e.kind = ?1 AND e.from_item = ?2 ORDER BY e.to_item LIMIT ?3 OFFSET ?4".to_string(),
            params: vec![
                SqlParam::Text(encode_edge_kind(EdgeKind::Plain)),
                SqlParam::Text(node.external_id()),
                SqlParam::Integer(limit_i64),
                SqlParam::Integer(offset_i64),
            ],
            columns,
            preserves_legacy_order: false,
        }),
    }
}

#[derive(Clone, Debug)]
enum VarExpr {
    Scalar {
        col: String,
        kind: ColumnKind,
    },
    Value {
        kind_col: String,
        sort_col: String,
        num_col: String,
        text_col: String,
        json_col: String,
    },
}

struct SqlBuilder {
    params: Vec<SqlParam>,
    alias_counter: usize,
    needs_tag_under: bool,
    needs_effective_type: bool,
    rule_cte_names: BTreeMap<String, String>,
    rule_signatures: BTreeMap<String, Vec<ColumnKind>>,
}

impl SqlBuilder {
    fn new(rule_signatures: BTreeMap<String, Vec<ColumnKind>>) -> Self {
        Self {
            params: Vec::new(),
            alias_counter: 0,
            needs_tag_under: false,
            needs_effective_type: false,
            rule_cte_names: BTreeMap::new(),
            rule_signatures,
        }
    }

    fn next_alias(&mut self, prefix: &str) -> String {
        let id = self.alias_counter;
        self.alias_counter += 1;
        format!("{prefix}{id}")
    }

    fn bind_param(&mut self, param: SqlParam) -> String {
        self.params.push(param);
        format!("?{}", self.params.len())
    }

    fn bind_text(&mut self, value: impl Into<String>) -> String {
        self.bind_param(SqlParam::Text(value.into()))
    }

    fn bind_real(&mut self, value: f64) -> String {
        self.bind_param(SqlParam::Real(value))
    }

    fn compile_conjunction(
        &mut self,
        clauses: &[Clause],
        project_vars: &[(String, ColumnKind)],
        distinct_and_ordered: bool,
        limit_offset: Option<(usize, usize)>,
    ) -> Result<String, SqlCompileError> {
        let mut from_parts: Vec<String> = Vec::new();
        let mut where_parts: Vec<String> = Vec::new();
        let mut env: BTreeMap<String, VarExpr> = BTreeMap::new();

        // First pass: positive atoms establish tables and variable bindings.
        for clause in clauses {
            if let Clause::Positive(atom) = clause {
                self.compile_positive_atom(atom, &mut from_parts, &mut where_parts, &mut env)?;
            }
        }

        // Second pass: negative atoms (`NOT EXISTS`).
        for clause in clauses {
            if let Clause::Negative(atom) = clause {
                let expr = self.compile_negative_atom(atom, &env)?;
                where_parts.push(expr);
            }
        }

        // Third pass: comparisons.
        for clause in clauses {
            if let Clause::Compare {
                left,
                operator,
                right,
            } = clause
            {
                let expr = self.compile_comparison(left, *operator, right, &env)?;
                where_parts.push(expr);
            }
        }

        if from_parts.is_empty() {
            return Err(SqlCompileError::Internal(
                "Query body has no positive atoms".to_string(),
            ));
        }
        if from_parts.len() > MAX_SQLITE_JOIN_TABLES {
            return Err(SqlCompileError::Internal(format!(
                "Query conjunction joins {} tables, exceeding SQLite's {MAX_SQLITE_JOIN_TABLES}-table limit",
                from_parts.len()
            )));
        }

        let from_sql = from_parts.join(" CROSS JOIN ");
        let where_sql = if where_parts.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", where_parts.join(" AND "))
        };

        if distinct_and_ordered {
            let mut inner_cols = Vec::new();
            let mut outer_cols = Vec::new();
            let mut order_cols = Vec::new();
            for (idx, (var, _kind)) in project_vars.iter().enumerate() {
                let binding = env.get(var).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Unbound projected variable `?{var}`"))
                })?;
                match binding {
                    VarExpr::Scalar { col, .. } => {
                        inner_cols.push(format!("{col} AS c{idx}"));
                        outer_cols.push(format!("c{idx}"));
                        order_cols.push(format!("c{idx}"));
                    }
                    VarExpr::Value {
                        sort_col, json_col, ..
                    } => {
                        inner_cols.push(format!("{json_col} AS c{idx}"));
                        inner_cols.push(format!("{sort_col} AS s{idx}"));
                        outer_cols.push(format!("c{idx}"));
                        order_cols.push(format!("s{idx}"));
                    }
                }
            }
            let mut sql = format!(
                "SELECT {} FROM (SELECT DISTINCT {} FROM {from_sql}{where_sql}) ORDER BY {}",
                outer_cols.join(", "),
                inner_cols.join(", "),
                order_cols.join(", ")
            );
            if let Some((limit, offset)) = limit_offset {
                let lp =
                    self.bind_param(SqlParam::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
                let op =
                    self.bind_param(SqlParam::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
                sql.push_str(&format!(" LIMIT {lp} OFFSET {op}"));
            }
            Ok(sql)
        } else {
            // Rule CTE clause: project every parameter (expanding Value params to 5 columns).
            let mut select_cols = Vec::new();
            let mut rule_where = where_parts.clone();
            for (var, expected_kind) in project_vars {
                let binding = env.get(var).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Unbound rule variable `?{var}`"))
                })?;
                match (binding, expected_kind) {
                    // Coerce to the rule's signature as the staged compiler
                    // does: a note parent becomes its item, root is dropped
                    // from an Item column, and an item becomes a Parent.
                    (VarExpr::Scalar { col, kind }, exp) => {
                        if *kind == ColumnKind::Parent && *exp == ColumnKind::Item {
                            rule_where.push(format!("{col} LIKE 'item:%'"));
                            select_cols.push(format!("substr({col}, 6)"));
                        } else if *kind == ColumnKind::Item && *exp == ColumnKind::Parent {
                            select_cols.push(format!("('item:' || {col})"));
                        } else {
                            select_cols.push(col.clone());
                        }
                    }
                    (
                        VarExpr::Value {
                            kind_col,
                            sort_col,
                            num_col,
                            text_col,
                            json_col,
                        },
                        ColumnKind::Value,
                    ) => {
                        select_cols.push(kind_col.clone());
                        select_cols.push(sort_col.clone());
                        select_cols.push(num_col.clone());
                        select_cols.push(text_col.clone());
                        select_cols.push(json_col.clone());
                    }
                    _ => {
                        return Err(SqlCompileError::Internal(format!(
                            "Type mismatch projecting rule variable `?{var}`"
                        )));
                    }
                }
            }
            let rule_where_sql = if rule_where.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", rule_where.join(" AND "))
            };
            Ok(format!(
                "SELECT {} FROM {from_sql}{rule_where_sql}",
                select_cols.join(", ")
            ))
        }
    }

    fn compile_positive_atom(
        &mut self,
        atom: &Atom,
        from_parts: &mut Vec<String>,
        where_parts: &mut Vec<String>,
        env: &mut BTreeMap<String, VarExpr>,
    ) -> Result<(), SqlCompileError> {
        let alias = self.next_alias("t");
        match &atom.relation {
            Relation::Item => {
                from_parts.push(format!("graph_items AS {alias}"));
                where_parts.push(format!("{alias}.status IN ('live', 'unfiled')"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
            }
            Relation::Text => {
                from_parts.push(format!("graph_items AS {alias}"));
                where_parts.push(format!("{alias}.status IN ('live', 'unfiled')"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                match &atom.terms[1] {
                    Term::Literal(Cell::Value(Value::Text(phrase))) => {
                        if let Some(quoted) = literal_phrase(phrase)? {
                            let p = self.bind_text(quoted);
                            where_parts.push(format!(
                                "{alias}.rowid IN (SELECT rowid FROM graph_fts WHERE graph_fts MATCH {p})"
                            ));
                        } else {
                            where_parts.push("0 = 1".to_string());
                        }
                    }
                    other => {
                        let expr = VarExpr::Value {
                            kind_col: "'text'".to_string(),
                            sort_col: format!("('0:' || {alias}.body)"),
                            num_col: "NULL".to_string(),
                            text_col: format!("{alias}.body"),
                            json_col: format!("{alias}.body_json"),
                        };
                        self.bind_value_term(other, expr, where_parts, env)?;
                    }
                }
            }
            Relation::Tag => {
                from_parts.push(format!("graph_tags AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_live WHERE {alias}_live.item = {alias}.item AND {alias}_live.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.tag"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
            }
            Relation::TagUnder => {
                self.needs_tag_under = true;
                from_parts.push(format!("_tag_under AS {alias}"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.tag"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.ancestor"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
            }
            Relation::DirectType => {
                from_parts.push(format!("graph_direct_types AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_live WHERE {alias}_live.item = {alias}.item AND {alias}_live.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.type_id"),
                    ColumnKind::Type,
                    where_parts,
                    env,
                )?;
            }
            Relation::Type => {
                self.needs_effective_type = true;
                from_parts.push(format!("_effective_type AS {alias}"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.type_id"),
                    ColumnKind::Type,
                    where_parts,
                    env,
                )?;
            }
            Relation::Extends => {
                from_parts.push(format!("graph_type_extends AS {alias}"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.child"),
                    ColumnKind::Type,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.parent"),
                    ColumnKind::Type,
                    where_parts,
                    env,
                )?;
            }
            Relation::Value => {
                from_parts.push(format!("graph_values AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_live WHERE {alias}_live.item = {alias}.item AND {alias}_live.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.field"),
                    ColumnKind::Field,
                    where_parts,
                    env,
                )?;
                let expr = VarExpr::Value {
                    kind_col: format!("{alias}.value_kind"),
                    sort_col: format!("{alias}.sort_key"),
                    num_col: format!("{alias}.num_val"),
                    text_col: format!("{alias}.text_val"),
                    json_col: format!("{alias}.raw_json"),
                };
                self.bind_value_term(&atom.terms[2], expr, where_parts, env)?;
            }
            Relation::Edge => {
                from_parts.push(format!("graph_edges AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_f WHERE {alias}_f.item = {alias}.from_item AND {alias}_f.status IN ('live', 'unfiled'))"
                ));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_t WHERE {alias}_t.item = {alias}.to_item AND {alias}_t.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.edge"),
                    ColumnKind::Edge,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.from_item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[2],
                    format!("{alias}.kind"),
                    ColumnKind::EdgeKind,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[3],
                    format!("{alias}.to_item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
            }
            Relation::Placed => {
                from_parts.push(format!("graph_placements AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_c WHERE {alias}_c.item = {alias}.child AND {alias}_c.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.placement"),
                    ColumnKind::Placement,
                    where_parts,
                    env,
                )?;
                self.bind_parent_term(&atom.terms[1], &alias, where_parts, env)?;
                self.bind_scalar_term(
                    &atom.terms[2],
                    format!("{alias}.child"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
            }
            Relation::Source => {
                from_parts.push(format!("graph_sources AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_live WHERE {alias}_live.item = {alias}.item AND {alias}_live.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.edition"),
                    ColumnKind::Edition,
                    where_parts,
                    env,
                )?;
            }
            Relation::Incomplete => {
                from_parts.push(format!("graph_incomplete AS {alias}"));
                where_parts.push(format!(
                    "EXISTS (SELECT 1 FROM graph_items AS {alias}_live WHERE {alias}_live.item = {alias}.item AND {alias}_live.status IN ('live', 'unfiled'))"
                ));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
            }
            Relation::Conflict => {
                from_parts.push(format!("graph_conflicts AS {alias}"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.field"),
                    ColumnKind::Field,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[2],
                    format!("{alias}.kind"),
                    ColumnKind::Diagnostic,
                    where_parts,
                    env,
                )?;
            }
            Relation::Alternative => {
                from_parts.push(format!("graph_alternatives AS {alias}"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.item"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.field"),
                    ColumnKind::Field,
                    where_parts,
                    env,
                )?;
                let expr = VarExpr::Value {
                    kind_col: format!("{alias}.value_kind"),
                    sort_col: format!("{alias}.sort_key"),
                    num_col: format!("{alias}.num_val"),
                    text_col: format!("{alias}.text_val"),
                    json_col: format!("{alias}.raw_json"),
                };
                self.bind_value_term(&atom.terms[2], expr, where_parts, env)?;
                self.bind_scalar_term(
                    &atom.terms[3],
                    format!("{alias}.operation"),
                    ColumnKind::Operation,
                    where_parts,
                    env,
                )?;
            }
            Relation::Unresolved => {
                from_parts.push(format!("graph_unresolved AS {alias}"));
                self.bind_scalar_term(
                    &atom.terms[0],
                    format!("{alias}.edge"),
                    ColumnKind::Edge,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[1],
                    format!("{alias}.target"),
                    ColumnKind::Item,
                    where_parts,
                    env,
                )?;
                self.bind_scalar_term(
                    &atom.terms[2],
                    format!("{alias}.reason"),
                    ColumnKind::Unavailable,
                    where_parts,
                    env,
                )?;
            }
            Relation::Rule(name) => {
                let cte_name = self.rule_cte_names.get(name).cloned().ok_or_else(|| {
                    SqlCompileError::Internal(format!("Missing CTE for rule `{name}`"))
                })?;
                let sig = self.rule_signatures.get(name).cloned().ok_or_else(|| {
                    SqlCompileError::Internal(format!("Missing signature for rule `{name}`"))
                })?;
                from_parts.push(format!("{cte_name} AS {alias}"));
                let mut col_idx = 0usize;
                for (term, kind) in atom.terms.iter().zip(sig.iter()) {
                    if *kind == ColumnKind::Value {
                        let expr = VarExpr::Value {
                            kind_col: format!("{alias}.c{col_idx}"),
                            sort_col: format!("{alias}.c{}", col_idx + 1),
                            num_col: format!("{alias}.c{}", col_idx + 2),
                            text_col: format!("{alias}.c{}", col_idx + 3),
                            json_col: format!("{alias}.c{}", col_idx + 4),
                        };
                        col_idx += 5;
                        self.bind_value_term(term, expr, where_parts, env)?;
                    } else {
                        self.bind_scalar_term(
                            term,
                            format!("{alias}.c{col_idx}"),
                            *kind,
                            where_parts,
                            env,
                        )?;
                        col_idx += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn compile_negative_atom(
        &mut self,
        atom: &Atom,
        outer_env: &BTreeMap<String, VarExpr>,
    ) -> Result<String, SqlCompileError> {
        // Special case: `not text(?i, "phrase")` with empty phrase is always true.
        if atom.relation == Relation::Text
            && let Some(Term::Literal(Cell::Value(Value::Text(phrase)))) = atom.terms.get(1)
            && literal_phrase(phrase)?.is_none()
        {
            return Ok("1 = 1".to_string());
        }

        let mut inner_from = Vec::new();
        let mut inner_where = Vec::new();
        let mut inner_env = outer_env.clone();
        self.compile_positive_atom(atom, &mut inner_from, &mut inner_where, &mut inner_env)?;

        let from_sql = inner_from.join(" CROSS JOIN ");
        let where_sql = if inner_where.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", inner_where.join(" AND "))
        };
        Ok(format!("NOT EXISTS (SELECT 1 FROM {from_sql}{where_sql})"))
    }

    fn bind_parent_term(
        &mut self,
        term: &Term,
        alias: &str,
        where_parts: &mut Vec<String>,
        env: &mut BTreeMap<String, VarExpr>,
    ) -> Result<(), SqlCompileError> {
        match term {
            Term::Wildcard => Ok(()),
            Term::Literal(Cell::Parent(parent)) => {
                let p = self.bind_text(encode_parent(*parent));
                where_parts.push(format!("{alias}.parent = {p}"));
                Ok(())
            }
            Term::Literal(Cell::Item(node)) => {
                let p = self.bind_text(encode_parent(Parent::Item(*node)));
                where_parts.push(format!("{alias}.parent = {p}"));
                Ok(())
            }
            Term::Variable(var) => {
                if let Some(existing) = env.get(var).cloned() {
                    match existing {
                        VarExpr::Scalar {
                            col,
                            kind: ColumnKind::Parent,
                        } => {
                            where_parts.push(format!("{alias}.parent = {col}"));
                            Ok(())
                        }
                        VarExpr::Scalar {
                            col,
                            kind: ColumnKind::Item,
                        } => {
                            where_parts.push(format!("{alias}.parent_item = {col}"));
                            Ok(())
                        }
                        _ => Err(SqlCompileError::Internal(format!(
                            "Incompatible binding for parent variable `?{var}`"
                        ))),
                    }
                } else {
                    env.insert(
                        var.clone(),
                        VarExpr::Scalar {
                            col: format!("{alias}.parent"),
                            kind: ColumnKind::Parent,
                        },
                    );
                    Ok(())
                }
            }
            Term::Literal(_) => Err(SqlCompileError::Internal(
                "Invalid literal in parent position".to_string(),
            )),
        }
    }

    fn bind_scalar_term(
        &mut self,
        term: &Term,
        col: String,
        kind: ColumnKind,
        where_parts: &mut Vec<String>,
        env: &mut BTreeMap<String, VarExpr>,
    ) -> Result<(), SqlCompileError> {
        match term {
            Term::Wildcard => Ok(()),
            Term::Literal(cell) => {
                let encoded = encode_scalar_cell(cell, kind)?;
                let p = self.bind_text(encoded);
                where_parts.push(format!("{col} = {p}"));
                Ok(())
            }
            Term::Variable(var) => {
                if let Some(existing) = env.get(var).cloned() {
                    match existing {
                        VarExpr::Scalar {
                            col: prev_col,
                            kind: prev_kind,
                        } => {
                            if prev_kind == ColumnKind::Parent && kind == ColumnKind::Item {
                                where_parts.push(format!("{prev_col} = ('item:' || {col})"));
                                // Refine to Item for downstream projections
                                env.insert(var.clone(), VarExpr::Scalar { col, kind });
                            } else if prev_kind == ColumnKind::Item && kind == ColumnKind::Parent {
                                where_parts.push(format!("{col} = ('item:' || {prev_col})"));
                            } else {
                                where_parts.push(format!("{col} = {prev_col}"));
                            }
                            Ok(())
                        }
                        VarExpr::Value { .. } => Err(SqlCompileError::Internal(format!(
                            "Variable `?{var}` cannot be both scalar and Value"
                        ))),
                    }
                } else {
                    env.insert(var.clone(), VarExpr::Scalar { col, kind });
                    Ok(())
                }
            }
        }
    }

    fn bind_value_term(
        &mut self,
        term: &Term,
        expr: VarExpr,
        where_parts: &mut Vec<String>,
        env: &mut BTreeMap<String, VarExpr>,
    ) -> Result<(), SqlCompileError> {
        let VarExpr::Value {
            kind_col,
            sort_col,
            num_col,
            text_col,
            json_col,
        } = expr
        else {
            return Err(SqlCompileError::Internal(
                "Expected Value expression".to_string(),
            ));
        };

        match term {
            Term::Wildcard => Ok(()),
            Term::Literal(Cell::Value(val)) => {
                let pred = self.value_vs_literal_predicate(
                    &kind_col,
                    &num_col,
                    &text_col,
                    Comparison::Eq,
                    val,
                );
                where_parts.push(pred);
                Ok(())
            }
            Term::Variable(var) => {
                if let Some(existing) = env.get(var).cloned() {
                    match existing {
                        VarExpr::Value {
                            kind_col: pk,
                            num_col: pn,
                            text_col: pt,
                            ..
                        } => {
                            where_parts.push(value_vs_value_predicate(
                                &kind_col,
                                &num_col,
                                &text_col,
                                Comparison::Eq,
                                &pk,
                                &pn,
                                &pt,
                            ));
                            Ok(())
                        }
                        VarExpr::Scalar { .. } => Err(SqlCompileError::Internal(format!(
                            "Variable `?{var}` cannot be both Value and scalar"
                        ))),
                    }
                } else {
                    env.insert(
                        var.clone(),
                        VarExpr::Value {
                            kind_col,
                            sort_col,
                            num_col,
                            text_col,
                            json_col,
                        },
                    );
                    Ok(())
                }
            }
            Term::Literal(_) => Err(SqlCompileError::Internal(
                "Expected Value literal".to_string(),
            )),
        }
    }

    fn compile_comparison(
        &mut self,
        left: &Term,
        op: Comparison,
        right: &Term,
        env: &BTreeMap<String, VarExpr>,
    ) -> Result<String, SqlCompileError> {
        match (left, right) {
            (Term::Variable(lv), Term::Literal(Cell::Value(rv))) => {
                let Some(VarExpr::Value {
                    kind_col,
                    num_col,
                    text_col,
                    ..
                }) = env.get(lv)
                else {
                    return Err(SqlCompileError::Internal(format!(
                        "Expected Value variable `?{lv}`"
                    )));
                };
                Ok(self.value_vs_literal_predicate(kind_col, num_col, text_col, op, rv))
            }
            (Term::Literal(Cell::Value(lv)), Term::Variable(rv)) => {
                let Some(VarExpr::Value {
                    kind_col,
                    num_col,
                    text_col,
                    ..
                }) = env.get(rv)
                else {
                    return Err(SqlCompileError::Internal(format!(
                        "Expected Value variable `?{rv}`"
                    )));
                };
                Ok(self.value_vs_literal_predicate(kind_col, num_col, text_col, flip_op(op), lv))
            }
            (Term::Variable(lv), Term::Variable(rv)) => match (env.get(lv), env.get(rv)) {
                (
                    Some(VarExpr::Value {
                        kind_col: lk,
                        num_col: ln,
                        text_col: lt,
                        ..
                    }),
                    Some(VarExpr::Value {
                        kind_col: rk,
                        num_col: rn,
                        text_col: rt,
                        ..
                    }),
                ) => Ok(value_vs_value_predicate(lk, ln, lt, op, rk, rn, rt)),
                (
                    Some(VarExpr::Scalar { col: lc, kind: lk }),
                    Some(VarExpr::Scalar { col: rc, kind: rk }),
                ) => {
                    let sql_op = sql_comparison_op(op);
                    if *lk == ColumnKind::Parent && *rk == ColumnKind::Item {
                        Ok(format!("({lc} {sql_op} ('item:' || {rc}))"))
                    } else if *lk == ColumnKind::Item && *rk == ColumnKind::Parent {
                        Ok(format!("(('item:' || {lc}) {sql_op} {rc})"))
                    } else {
                        Ok(format!("({lc} {sql_op} {rc})"))
                    }
                }
                _ => Err(SqlCompileError::Internal(format!(
                    "Incompatible variables `?{lv}` and `?{rv}` in comparison"
                ))),
            },
            (Term::Variable(lv), Term::Literal(rc)) => {
                let Some(VarExpr::Scalar { col, kind }) = env.get(lv) else {
                    return Err(SqlCompileError::Internal(format!(
                        "Expected scalar variable `?{lv}`"
                    )));
                };
                let p = self.bind_text(encode_scalar_cell(rc, *kind)?);
                Ok(format!("({col} {} {p})", sql_comparison_op(op)))
            }
            (Term::Literal(lc), Term::Variable(rv)) => {
                let Some(VarExpr::Scalar { col, kind }) = env.get(rv) else {
                    return Err(SqlCompileError::Internal(format!(
                        "Expected scalar variable `?{rv}`"
                    )));
                };
                let p = self.bind_text(encode_scalar_cell(lc, *kind)?);
                Ok(format!("({p} {} {col})", sql_comparison_op(op)))
            }
            (Term::Literal(lc), Term::Literal(rc)) => {
                let matched = eval_cell_comparison(lc, op, rc);
                Ok(if matched {
                    "1 = 1".to_string()
                } else {
                    "0 = 1".to_string()
                })
            }
            _ => Err(SqlCompileError::Internal(
                "Wildcard is not allowed in comparison".to_string(),
            )),
        }
    }

    fn value_vs_literal_predicate(
        &mut self,
        kind_col: &str,
        num_col: &str,
        text_col: &str,
        op: Comparison,
        val: &Value,
    ) -> String {
        let kind_tag = encode_value_kind(value_kind(val));
        let kp = self.bind_text(kind_tag);
        let sql_op = sql_comparison_op(op);

        let val_cmp = match val {
            Value::Number(n) => {
                let f: f64 = (*n).into();
                let vp = self.bind_real(if f == 0.0 { 0.0 } else { f });
                format!("{num_col} {sql_op} {vp}")
            }
            _ => {
                let vp = self.bind_text(encode_value_text_rep(val));
                format!("{text_col} {sql_op} {vp}")
            }
        };

        if op == Comparison::Ne {
            format!("({kind_col} <> {kp} OR {val_cmp})")
        } else {
            format!("({kind_col} = {kp} AND {val_cmp})")
        }
    }
}

fn value_vs_value_predicate(
    lk: &str,
    ln: &str,
    lt: &str,
    op: Comparison,
    rk: &str,
    rn: &str,
    rt: &str,
) -> String {
    let sql_op = sql_comparison_op(op);
    if op == Comparison::Ne {
        format!(
            "({lk} <> {rk} OR ({lk} = 'number' AND {ln} <> {rn}) OR ({lk} <> 'number' AND {lt} <> {rt}))"
        )
    } else {
        format!(
            "({lk} = {rk} AND (({lk} = 'number' AND {ln} {sql_op} {rn}) OR ({lk} <> 'number' AND {lt} {sql_op} {rt})))"
        )
    }
}

fn compile_advanced(
    adv: &CheckedAdvancedQuery,
    limit: usize,
    offset: usize,
) -> Result<CompiledSql, SqlCompileError> {
    let mut builder = SqlBuilder::new(adv.rule_signatures.clone());

    // Group rules by name.
    let mut grouped: BTreeMap<&str, Vec<&Rule>> = BTreeMap::new();
    for rule in &adv.query.rules {
        grouped.entry(rule.name.as_str()).or_default().push(rule);
    }

    // Assign safe internal CTE names to each rule in topological stratum order.
    let mut rule_ctes: Vec<String> = Vec::new();
    for stratum in &adv.strata {
        for rule_name in &stratum.rules {
            let cte_name = format!("_rule_{}", builder.rule_cte_names.len());
            builder
                .rule_cte_names
                .insert(rule_name.clone(), cte_name.clone());

            let sig = adv.rule_signatures.get(rule_name).ok_or_else(|| {
                SqlCompileError::Internal(format!("Missing signature for rule `{rule_name}`"))
            })?;
            let clauses = grouped.get(rule_name.as_str()).ok_or_else(|| {
                SqlCompileError::Internal(format!("Missing clauses for rule `{rule_name}`"))
            })?;

            let mut total_cols = 0usize;
            for kind in sig {
                total_cols += if *kind == ColumnKind::Value { 5 } else { 1 };
            }
            let col_names: Vec<String> = (0..total_cols).map(|i| format!("c{i}")).collect();

            let mut union_parts = Vec::with_capacity(clauses.len());
            for rule in clauses {
                let proj: Vec<(String, ColumnKind)> = rule
                    .parameters
                    .iter()
                    .cloned()
                    .zip(sig.iter().copied())
                    .collect();
                let part = builder.compile_conjunction(&rule.body, &proj, false, None)?;
                union_parts.push(part);
            }
            rule_ctes.push(format!(
                "{cte_name}({}) AS ({})",
                col_names.join(", "),
                union_parts.join(" UNION ")
            ));
        }
    }

    let proj_vars: Vec<(String, ColumnKind)> = adv
        .query
        .columns
        .iter()
        .zip(adv.column_kinds.iter())
        .filter_map(|(t, k)| match t {
            Term::Variable(v) => Some((v.clone(), *k)),
            _ => None,
        })
        .collect();

    let main_sql =
        builder.compile_conjunction(&adv.query.body, &proj_vars, true, Some((limit, offset)))?;

    let mut ctes = Vec::new();
    let mut recursive = false;
    if builder.needs_tag_under {
        recursive = true;
        ctes.push(
            "_tag_under(tag, ancestor) AS (SELECT tag, tag FROM graph_tags UNION SELECT child, child FROM graph_tag_parents UNION SELECT parent, parent FROM graph_tag_parents UNION SELECT child, parent FROM graph_tag_parents UNION SELECT u.tag, p.parent FROM _tag_under AS u JOIN graph_tag_parents AS p ON u.ancestor = p.child)".to_string(),
        );
    }
    if builder.needs_effective_type {
        recursive = true;
        ctes.push(
            "_effective_type(item, type_id) AS (SELECT dt.item, dt.type_id FROM graph_direct_types AS dt JOIN graph_items AS gi ON gi.item = dt.item WHERE gi.status IN ('live', 'unfiled') UNION SELECT et.item, te.parent FROM _effective_type AS et JOIN graph_type_extends AS te ON et.type_id = te.child)".to_string(),
        );
    }
    ctes.extend(rule_ctes);

    let full_sql = if ctes.is_empty() {
        main_sql
    } else if recursive {
        format!("WITH RECURSIVE {} {main_sql}", ctes.join(", "))
    } else {
        format!("WITH {} {main_sql}", ctes.join(", "))
    };

    let columns = proj_vars
        .into_iter()
        .map(|(name, kind)| ColumnSpec { name, kind })
        .collect();

    Ok(CompiledSql {
        sql: full_sql,
        params: builder.params,
        columns,
        preserves_legacy_order: false,
    })
}

fn sql_comparison_op(op: Comparison) -> &'static str {
    match op {
        Comparison::Eq => "=",
        Comparison::Ne => "<>",
        Comparison::Lt => "<",
        Comparison::Le => "<=",
        Comparison::Gt => ">",
        Comparison::Ge => ">=",
    }
}

fn flip_op(op: Comparison) -> Comparison {
    match op {
        Comparison::Eq => Comparison::Eq,
        Comparison::Ne => Comparison::Ne,
        Comparison::Lt => Comparison::Gt,
        Comparison::Le => Comparison::Ge,
        Comparison::Gt => Comparison::Lt,
        Comparison::Ge => Comparison::Le,
    }
}

fn encode_scalar_cell(cell: &Cell, expected: ColumnKind) -> Result<String, SqlCompileError> {
    match (cell, expected) {
        (Cell::Item(id), ColumnKind::Item) => Ok(id.external_id()),
        (Cell::Item(id), ColumnKind::Parent) => Ok(encode_parent(Parent::Item(*id))),
        (Cell::Parent(p), ColumnKind::Parent) => Ok(encode_parent(*p)),
        (Cell::Parent(Parent::Item(id)), ColumnKind::Item) => Ok(id.external_id()),
        (Cell::Placement(id), ColumnKind::Placement) => Ok(encode_placement_id(*id)),
        (Cell::Edge(id), ColumnKind::Edge) => Ok(encode_edge_id(*id)),
        (Cell::EdgeKind(k), ColumnKind::EdgeKind) => Ok(encode_edge_kind(*k)),
        (Cell::Type(id), ColumnKind::Type) => Ok(encode_type_id(*id)),
        (Cell::Field(id), ColumnKind::Field) => Ok(encode_field_id(*id)),
        (Cell::Operation(op), ColumnKind::Operation) => Ok(encode_operation_id(*op)),
        (Cell::Edition(key), ColumnKind::Edition) => Ok(encode_edition_key(*key)),
        (Cell::Diagnostic(d), ColumnKind::Diagnostic) => Ok(encode_diagnostic_kind(*d).to_string()),
        (Cell::Unavailable(u), ColumnKind::Unavailable) => {
            Ok(encode_unavailable_endpoint(*u).to_string())
        }
        _ => Err(SqlCompileError::Internal(format!(
            "Cannot encode cell {cell:?} as {expected:?}"
        ))),
    }
}

pub fn encode_value_kind(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Text => "text",
        ValueKind::Number => "number",
        ValueKind::Date => "date",
        ValueKind::Url => "url",
        ValueKind::Choice => "choice",
        ValueKind::Link => "link",
        ValueKind::FileHash => "file_hash",
    }
}

pub fn encode_value_text_rep(val: &Value) -> String {
    match val {
        Value::Text(s) => s.clone(),
        Value::Number(n) => String::from(*n),
        Value::Date(d) => d.format("%Y-%m-%d").to_string(),
        Value::Url(u) => u.clone(),
        Value::Choice(c) => encode_choice_id(c),
        Value::Link(n) => n.external_id(),
        Value::FileHash(h) => encode_hash(h),
    }
}

/// Order two values of the same kind the way SQLite compares them: numbers by
/// value, every other kind by its text column (`encode_value_text_rep`). Links
/// and choices then compare as they sort, by external ID, in both engines.
pub(crate) fn compare_values_for_query(left: &Value, right: &Value) -> std::cmp::Ordering {
    match (left, right) {
        (Value::Number(_), Value::Number(_)) => left.cmp(right),
        _ => encode_value_text_rep(left).cmp(&encode_value_text_rep(right)),
    }
}

/// Locale-independent total sort key matching [`Value::cmp`].
pub fn encode_value_sort_key(value: &Value) -> String {
    match value {
        Value::Text(s) => format!("0:{s}"),
        Value::Number(n) => {
            let f: f64 = (*n).into();
            let normalized = if f == 0.0 { 0.0 } else { f };
            let bits = normalized.to_bits();
            let ordered = if (bits >> 63) != 0 {
                !bits
            } else {
                bits ^ (1u64 << 63)
            };
            format!("1:{ordered:016x}")
        }
        Value::Date(d) => format!("2:{}", d.format("%Y-%m-%d")),
        Value::Url(u) => format!("3:{u}"),
        Value::Choice(c) => format!("4:{}", encode_choice_id(c)),
        Value::Link(n) => format!("5:{}", n.external_id()),
        Value::FileHash(h) => format!("6:{}", encode_hash(h)),
    }
}

// ---------------------------------------------------------------------------
// Reference Evaluator (in-memory domain oracle for Session 8 conformance)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ReferenceItem {
    pub id: NodeId,
    pub body: String,
    pub status: ItemStatus,
}

#[derive(Clone, Debug)]
pub struct ReferenceEdge {
    pub id: EdgeId,
    pub from: NodeId,
    pub kind: EdgeKind,
    pub to: NodeId,
}

#[derive(Clone, Debug)]
pub struct ReferencePlacement {
    pub id: PlacementId,
    pub parent: Parent,
    pub child: NodeId,
}

#[derive(Clone, Debug)]
pub struct ReferenceAlternative {
    pub item: NodeId,
    pub field: FieldId,
    pub value: Value,
    pub operation: OperationId,
}

/// In-memory domain dataset for reference query evaluation and SQL fixture seeding.
#[derive(Clone, Debug, Default)]
pub struct ReferenceStore {
    pub items: Vec<ReferenceItem>,
    pub tags: Vec<(NodeId, TagId)>,
    pub tag_parents: Vec<(TagId, TagId)>,
    pub direct_types: Vec<(NodeId, TypeId)>,
    pub type_extends: Vec<(TypeId, TypeId)>,
    pub values: Vec<(NodeId, FieldId, Value)>,
    pub legacy_fields: Vec<(NodeId, FieldId, String)>,
    pub edges: Vec<ReferenceEdge>,
    pub placements: Vec<ReferencePlacement>,
    pub sources: Vec<(NodeId, EditionKey)>,
    pub incomplete: Vec<NodeId>,
    pub conflicts: Vec<(NodeId, FieldId, DiagnosticKind)>,
    pub alternatives: Vec<ReferenceAlternative>,
    pub unresolved: Vec<(EdgeId, NodeId, UnavailableEndpoint)>,
}

impl ReferenceStore {
    fn is_live(&self, id: NodeId) -> bool {
        self.items
            .iter()
            .any(|i| i.id == id && matches!(i.status, ItemStatus::Live | ItemStatus::Unfiled))
    }

    fn tag_under_pairs(&self) -> BTreeSet<(NodeId, NodeId)> {
        let mut all_tags = BTreeSet::new();
        for &(_, t) in &self.tags {
            all_tags.insert(t);
        }
        let mut adj: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for &(child, parent) in &self.tag_parents {
            all_tags.insert(child);
            all_tags.insert(parent);
            adj.entry(child).or_default().push(parent);
        }

        let mut pairs = BTreeSet::new();
        for start in all_tags {
            let mut visited = BTreeSet::new();
            let mut queue = VecDeque::new();
            visited.insert(start);
            queue.push_back(start);
            while let Some(curr) = queue.pop_front() {
                pairs.insert((start, curr));
                if let Some(parents) = adj.get(&curr) {
                    for &p in parents {
                        if visited.insert(p) {
                            queue.push_back(p);
                        }
                    }
                }
            }
        }
        pairs
    }

    fn effective_type_pairs(&self) -> BTreeSet<(NodeId, TypeId)> {
        let mut adj: BTreeMap<TypeId, Vec<TypeId>> = BTreeMap::new();
        for &(child, parent) in &self.type_extends {
            adj.entry(child).or_default().push(parent);
        }

        let mut pairs = BTreeSet::new();
        for &(item, ty) in &self.direct_types {
            if !self.is_live(item) {
                continue;
            }
            let mut visited = BTreeSet::new();
            let mut queue = VecDeque::new();
            visited.insert(ty);
            queue.push_back(ty);
            while let Some(curr) = queue.pop_front() {
                pairs.insert((item, curr));
                if let Some(parents) = adj.get(&curr) {
                    for &p in parents {
                        if visited.insert(p) {
                            queue.push_back(p);
                        }
                    }
                }
            }
        }
        pairs
    }

    /// Generate parameterized `INSERT` statements to load this reference dataset
    /// into a SQLite database initialized with [`QUERY_SCHEMA_SQL`].
    pub fn to_sqlite_inserts(&self) -> Vec<(String, Vec<SqlParam>)> {
        let mut stmts = Vec::new();
        for item in &self.items {
            let status = match item.status {
                ItemStatus::Live => "live",
                ItemStatus::Unfiled => "unfiled",
                ItemStatus::Deleted => "deleted",
                ItemStatus::Pending => "pending",
                ItemStatus::Missing => "missing",
            };
            let body_json = serde_json::to_string(&Value::Text(item.body.clone()))
                .unwrap_or_else(|_| "\"\"".to_string());
            stmts.push((
                "INSERT INTO graph_items(item, body, body_json, status) VALUES (?1, ?2, ?3, ?4)"
                    .to_string(),
                vec![
                    SqlParam::Text(item.id.external_id()),
                    SqlParam::Text(item.body.clone()),
                    SqlParam::Text(body_json),
                    SqlParam::Text(status.to_string()),
                ],
            ));
        }
        for &(item, tag) in &self.tags {
            stmts.push((
                "INSERT OR IGNORE INTO graph_tags(item, tag) VALUES (?1, ?2)".to_string(),
                vec![
                    SqlParam::Text(item.external_id()),
                    SqlParam::Text(tag.external_id()),
                ],
            ));
        }
        for &(child, parent) in &self.tag_parents {
            stmts.push((
                "INSERT OR IGNORE INTO graph_tag_parents(child, parent) VALUES (?1, ?2)"
                    .to_string(),
                vec![
                    SqlParam::Text(child.external_id()),
                    SqlParam::Text(parent.external_id()),
                ],
            ));
        }
        for &(item, ty) in &self.direct_types {
            stmts.push((
                "INSERT OR IGNORE INTO graph_direct_types(item, type_id) VALUES (?1, ?2)"
                    .to_string(),
                vec![
                    SqlParam::Text(item.external_id()),
                    SqlParam::Text(encode_type_id(ty)),
                ],
            ));
        }
        for &(child, parent) in &self.type_extends {
            stmts.push((
                "INSERT OR IGNORE INTO graph_type_extends(child, parent) VALUES (?1, ?2)"
                    .to_string(),
                vec![
                    SqlParam::Text(encode_type_id(child)),
                    SqlParam::Text(encode_type_id(parent)),
                ],
            ));
        }
        for (item, field, val) in &self.values {
            let (num_param, text_param) = value_sql_params(val);
            let raw_json = serde_json::to_string(val).unwrap_or_else(|_| "null".to_string());
            stmts.push((
                "INSERT INTO graph_values(item, field, value_kind, sort_key, num_val, text_val, raw_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)".to_string(),
                vec![
                    SqlParam::Text(item.external_id()),
                    SqlParam::Text(encode_field_id(*field)),
                    SqlParam::Text(encode_value_kind(value_kind(val)).to_string()),
                    SqlParam::Text(encode_value_sort_key(val)),
                    num_param,
                    text_param,
                    SqlParam::Text(raw_json),
                ],
            ));
        }
        for (item, field, raw) in &self.legacy_fields {
            stmts.push((
                "INSERT OR REPLACE INTO graph_legacy_fields(item, field, raw_value) VALUES (?1, ?2, ?3)".to_string(),
                vec![
                    SqlParam::Text(item.external_id()),
                    SqlParam::Text(encode_field_id(*field)),
                    SqlParam::Text(raw.clone()),
                ],
            ));
        }
        for edge in &self.edges {
            stmts.push((
                "INSERT OR REPLACE INTO graph_edges(edge, from_item, kind, to_item) VALUES (?1, ?2, ?3, ?4)".to_string(),
                vec![
                    SqlParam::Text(encode_edge_id(edge.id)),
                    SqlParam::Text(edge.from.external_id()),
                    SqlParam::Text(encode_edge_kind(edge.kind)),
                    SqlParam::Text(edge.to.external_id()),
                ],
            ));
        }
        for pl in &self.placements {
            let parent_item = match pl.parent {
                Parent::Root => SqlParam::Null,
                Parent::Item(n) => SqlParam::Text(n.external_id()),
            };
            stmts.push((
                "INSERT OR REPLACE INTO graph_placements(placement, parent, parent_item, child) VALUES (?1, ?2, ?3, ?4)".to_string(),
                vec![
                    SqlParam::Text(encode_placement_id(pl.id)),
                    SqlParam::Text(encode_parent(pl.parent)),
                    parent_item,
                    SqlParam::Text(pl.child.external_id()),
                ],
            ));
        }
        for &(item, edition) in &self.sources {
            stmts.push((
                "INSERT OR IGNORE INTO graph_sources(item, edition) VALUES (?1, ?2)".to_string(),
                vec![
                    SqlParam::Text(item.external_id()),
                    SqlParam::Text(encode_edition_key(edition)),
                ],
            ));
        }
        for &item in &self.incomplete {
            stmts.push((
                "INSERT OR IGNORE INTO graph_incomplete(item) VALUES (?1)".to_string(),
                vec![SqlParam::Text(item.external_id())],
            ));
        }
        for &(item, field, kind) in &self.conflicts {
            stmts.push((
                "INSERT OR IGNORE INTO graph_conflicts(item, field, kind) VALUES (?1, ?2, ?3)"
                    .to_string(),
                vec![
                    SqlParam::Text(item.external_id()),
                    SqlParam::Text(encode_field_id(field)),
                    SqlParam::Text(encode_diagnostic_kind(kind).to_string()),
                ],
            ));
        }
        for alt in &self.alternatives {
            let (num_param, text_param) = value_sql_params(&alt.value);
            let raw_json = serde_json::to_string(&alt.value).unwrap_or_else(|_| "null".to_string());
            stmts.push((
                "INSERT INTO graph_alternatives(item, field, value_kind, sort_key, num_val, text_val, raw_json, operation) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)".to_string(),
                vec![
                    SqlParam::Text(alt.item.external_id()),
                    SqlParam::Text(encode_field_id(alt.field)),
                    SqlParam::Text(encode_value_kind(value_kind(&alt.value)).to_string()),
                    SqlParam::Text(encode_value_sort_key(&alt.value)),
                    num_param,
                    text_param,
                    SqlParam::Text(raw_json),
                    SqlParam::Text(encode_operation_id(alt.operation)),
                ],
            ));
        }
        for &(edge, target, reason) in &self.unresolved {
            stmts.push((
                "INSERT OR IGNORE INTO graph_unresolved(edge, target, reason) VALUES (?1, ?2, ?3)"
                    .to_string(),
                vec![
                    SqlParam::Text(encode_edge_id(edge)),
                    SqlParam::Text(target.external_id()),
                    SqlParam::Text(encode_unavailable_endpoint(reason).to_string()),
                ],
            ));
        }
        stmts
    }
}

fn value_sql_params(val: &Value) -> (SqlParam, SqlParam) {
    match val {
        Value::Number(n) => {
            let f: f64 = (*n).into();
            (
                SqlParam::Real(if f == 0.0 { 0.0 } else { f }),
                SqlParam::Null,
            )
        }
        _ => (SqlParam::Null, SqlParam::Text(encode_value_text_rep(val))),
    }
}

/// Evaluate a checked legacy or non-recursive advanced query directly against
/// [`ReferenceStore`].
pub fn eval_reference(
    store: &ReferenceStore,
    checked: &CheckedQuery,
    limit: usize,
    offset: usize,
) -> Result<Vec<Vec<Cell>>, SqlCompileError> {
    match checked {
        CheckedQuery::Legacy(legacy) => eval_legacy_reference(store, legacy, limit, offset),
        CheckedQuery::Advanced(adv) => {
            if adv.execution != crate::graph::query::check::ExecutionKind::Simple {
                return Err(SqlCompileError::RequiresRecursiveRunner);
            }
            eval_advanced_reference(store, adv, limit, offset)
        }
    }
}

fn eval_legacy_reference(
    store: &ReferenceStore,
    legacy: &CheckedLegacyQuery,
    limit: usize,
    offset: usize,
) -> Result<Vec<Vec<Cell>>, SqlCompileError> {
    eval_legacy_reference_with_cap_status(store, legacy, limit, offset).map(|(rows, _)| rows)
}

pub(crate) fn eval_legacy_reference_with_cap_status(
    store: &ReferenceStore,
    legacy: &CheckedLegacyQuery,
    limit: usize,
    offset: usize,
) -> Result<(Vec<Vec<Cell>>, bool), SqlCompileError> {
    match &legacy.query {
        SavedQuery::Text(text) => {
            if literal_phrase(text)?.is_none() {
                return Ok((Vec::new(), false));
            }
            let phrase_tokens = tokenize_fts(text);
            if phrase_tokens.is_empty() {
                return Ok((Vec::new(), false));
            }
            // Mirror SQLite legacy search: take the first 128 FTS matches by rowid before ranking.
            const LEGACY_FTS_CANDIDATE_CAP: usize = 128;
            let mut scored: Vec<(usize, usize, usize, NodeId)> = Vec::new();
            let mut candidates = 0usize;
            let mut candidate_cap_hit = false;
            for (rowid, item) in store.items.iter().enumerate() {
                let body_tokens = tokenize_fts(&item.body);
                let hits = count_phrase_matches(&body_tokens, &phrase_tokens);
                if hits > 0 {
                    if candidates >= LEGACY_FTS_CANDIDATE_CAP {
                        candidate_cap_hit = true;
                        break;
                    }
                    candidates += 1;
                    if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled) {
                        // Higher hit count, shorter body, then rowid (mirrors SQLite FTS5 rank + rowid).
                        scored.push((hits, body_tokens.len(), rowid, item.id));
                    }
                }
            }
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let rows = scored
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|(_, _, _, id)| vec![Cell::Item(id)])
                .collect();
            Ok((rows, candidate_cap_hit))
        }
        SavedQuery::Tagged(tag) => {
            let mut items: Vec<NodeId> = store
                .tags
                .iter()
                .filter(|&&(item, t)| t == *tag && store.is_live(item))
                .map(|&(item, _)| item)
                .collect();
            sort_and_dedup_nodes(&mut items);
            Ok((
                items
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|id| vec![Cell::Item(id)])
                    .collect(),
                false,
            ))
        }
        SavedQuery::Field { field, value } => {
            let mut items: Vec<NodeId> = store
                .legacy_fields
                .iter()
                .filter(|(item, f, raw)| f == field && raw == value && store.is_live(*item))
                .map(|(item, _, _)| *item)
                .collect();
            sort_and_dedup_nodes(&mut items);
            Ok((
                items
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|id| vec![Cell::Item(id)])
                    .collect(),
                false,
            ))
        }
        SavedQuery::LinksTo(target) => {
            let mut items: Vec<NodeId> = store
                .edges
                .iter()
                .filter(|e| e.kind == EdgeKind::Plain && e.to == *target && store.is_live(e.from))
                .map(|e| e.from)
                .collect();
            sort_and_dedup_nodes(&mut items);
            Ok((
                items
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|id| vec![Cell::Item(id)])
                    .collect(),
                false,
            ))
        }
        SavedQuery::LinksFrom(node) => {
            let mut items: Vec<NodeId> = store
                .edges
                .iter()
                .filter(|e| e.kind == EdgeKind::Plain && e.from == *node && store.is_live(e.to))
                .map(|e| e.to)
                .collect();
            sort_and_dedup_nodes(&mut items);
            Ok((
                items
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|id| vec![Cell::Item(id)])
                    .collect(),
                false,
            ))
        }
    }
}

fn sort_and_dedup_nodes(nodes: &mut Vec<NodeId>) {
    nodes.sort_by_key(|n| n.external_id());
    nodes.dedup();
}

fn tokenize_fts(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                current.push(lc);
            }
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn count_phrase_matches(haystack: &[String], needle: &[String]) -> usize {
    if needle.is_empty() || needle.len() > haystack.len() {
        return 0;
    }
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

fn eval_advanced_reference(
    store: &ReferenceStore,
    adv: &CheckedAdvancedQuery,
    limit: usize,
    offset: usize,
) -> Result<Vec<Vec<Cell>>, SqlCompileError> {
    let tag_under = store.tag_under_pairs();
    let effective_types = store.effective_type_pairs();
    let mut derived_rules: BTreeMap<String, BTreeSet<Vec<Cell>>> = BTreeMap::new();

    let mut grouped: BTreeMap<&str, Vec<&Rule>> = BTreeMap::new();
    for rule in &adv.query.rules {
        grouped.entry(rule.name.as_str()).or_default().push(rule);
    }

    for stratum in &adv.strata {
        for rule_name in &stratum.rules {
            let mut tuples = BTreeSet::new();
            if let Some(clauses) = grouped.get(rule_name.as_str()) {
                for rule in clauses {
                    let bindings = eval_body(
                        store,
                        &tag_under,
                        &effective_types,
                        &derived_rules,
                        &rule.body,
                    )?;
                    let sig = adv.rule_signatures.get(rule_name.as_str());
                    for env in bindings {
                        let mut row = Vec::with_capacity(rule.parameters.len());
                        for (idx, param) in rule.parameters.iter().enumerate() {
                            let expected = sig.and_then(|sig| sig.get(idx)).copied();
                            if let Some(cell) = env
                                .get(param)
                                .and_then(|cell| coerce_rule_cell(cell, expected))
                            {
                                row.push(cell);
                            }
                        }
                        if row.len() == rule.parameters.len() {
                            tuples.insert(row);
                        }
                    }
                }
            }
            derived_rules.insert(rule_name.clone(), tuples);
        }
    }

    let bindings = eval_body(
        store,
        &tag_under,
        &effective_types,
        &derived_rules,
        &adv.query.body,
    )?;

    let mut results: BTreeSet<Vec<Cell>> = BTreeSet::new();
    for env in bindings {
        let mut row = Vec::with_capacity(adv.query.columns.len());
        for col in &adv.query.columns {
            if let Term::Variable(v) = col
                && let Some(cell) = env.get(v)
            {
                row.push(cell.clone());
            }
        }
        if row.len() == adv.query.columns.len() {
            results.insert(row);
        }
    }

    // Sort with canonical total sort matching SQL `ORDER BY`
    let mut sorted: Vec<Vec<Cell>> = results.into_iter().collect();
    sorted.sort_by(|a, b| {
        let ka: Vec<String> = a.iter().map(canonical_cell_sort_key).collect();
        let kb: Vec<String> = b.iter().map(canonical_cell_sort_key).collect();
        ka.cmp(&kb)
    });

    Ok(sorted.into_iter().skip(offset).take(limit).collect())
}

/// Fit a rule cell to its signature column, as the staged compiler does.
fn coerce_rule_cell(cell: &Cell, expected: Option<ColumnKind>) -> Option<Cell> {
    match (cell, expected) {
        (Cell::Parent(Parent::Item(id)), Some(ColumnKind::Item)) => Some(Cell::Item(*id)),
        (Cell::Parent(Parent::Root), Some(ColumnKind::Item)) => None,
        (Cell::Item(id), Some(ColumnKind::Parent)) => Some(Cell::Parent(Parent::Item(*id))),
        _ => Some(cell.clone()),
    }
}

fn canonical_cell_sort_key(cell: &Cell) -> String {
    match cell {
        Cell::Item(id) => id.external_id(),
        Cell::Parent(p) => encode_parent(*p),
        Cell::Placement(id) => encode_placement_id(*id),
        Cell::Edge(id) => encode_edge_id(*id),
        Cell::EdgeKind(k) => encode_edge_kind(*k),
        Cell::Type(id) => encode_type_id(*id),
        Cell::Field(id) => encode_field_id(*id),
        Cell::Value(v) => encode_value_sort_key(v),
        Cell::Operation(op) => encode_operation_id(*op),
        Cell::Edition(key) => encode_edition_key(*key),
        Cell::Diagnostic(d) => encode_diagnostic_kind(*d).to_string(),
        Cell::Unavailable(u) => encode_unavailable_endpoint(*u).to_string(),
    }
}

fn eval_body(
    store: &ReferenceStore,
    tag_under: &BTreeSet<(NodeId, NodeId)>,
    effective_types: &BTreeSet<(NodeId, TypeId)>,
    derived_rules: &BTreeMap<String, BTreeSet<Vec<Cell>>>,
    body: &[Clause],
) -> Result<Vec<BTreeMap<String, Cell>>, SqlCompileError> {
    let mut envs = vec![BTreeMap::new()];

    for clause in body {
        if let Clause::Positive(atom) = clause {
            let mut next = Vec::new();
            for env in envs {
                for tuple in
                    relation_tuples(store, tag_under, effective_types, derived_rules, atom)?
                {
                    if let Some(extended) = unify_atom(&env, &atom.terms, &tuple) {
                        next.push(extended);
                    }
                }
            }
            envs = next;
        }
    }

    for clause in body {
        if let Clause::Negative(atom) = clause {
            let tuples = relation_tuples(store, tag_under, effective_types, derived_rules, atom)?;
            envs.retain(|env| {
                !tuples
                    .iter()
                    .any(|tuple| unify_atom(env, &atom.terms, tuple).is_some())
            });
        }
    }

    for clause in body {
        if let Clause::Compare {
            left,
            operator,
            right,
        } = clause
        {
            envs.retain(|env| {
                let Some(lv) = resolve_term(left, env) else {
                    return false;
                };
                let Some(rv) = resolve_term(right, env) else {
                    return false;
                };
                eval_cell_comparison(lv, *operator, rv)
            });
        }
    }

    Ok(envs)
}

fn resolve_term<'a>(term: &'a Term, env: &'a BTreeMap<String, Cell>) -> Option<&'a Cell> {
    match term {
        Term::Variable(v) => env.get(v),
        Term::Literal(c) => Some(c),
        Term::Wildcard => None,
    }
}

fn unify_atom(
    env: &BTreeMap<String, Cell>,
    terms: &[Term],
    tuple: &[Cell],
) -> Option<BTreeMap<String, Cell>> {
    if terms.len() != tuple.len() {
        return None;
    }
    let mut out = env.clone();
    for (term, cell) in terms.iter().zip(tuple.iter()) {
        match term {
            Term::Wildcard => {}
            Term::Literal(lit) => {
                if !cells_equal(lit, cell) {
                    return None;
                }
            }
            Term::Variable(var) => {
                if let Some(existing) = out.get(var) {
                    if !cells_equal(existing, cell) {
                        return None;
                    }
                    // Prefer Item over Parent::Item when unifying across `placed` and `item`.
                    if matches!(existing, Cell::Parent(Parent::Item(_)))
                        && matches!(cell, Cell::Item(_))
                    {
                        out.insert(var.clone(), cell.clone());
                    }
                } else {
                    out.insert(var.clone(), cell.clone());
                }
            }
        }
    }
    Some(out)
}

fn cells_equal(a: &Cell, b: &Cell) -> bool {
    if a == b {
        return true;
    }
    matches!(
        (a, b),
        (Cell::Item(x), Cell::Parent(Parent::Item(y)))
            | (Cell::Parent(Parent::Item(x)), Cell::Item(y))
            if x == y
    )
}

fn eval_cell_comparison(left: &Cell, op: Comparison, right: &Cell) -> bool {
    match (left, right) {
        (Cell::Value(lv), Cell::Value(rv)) => {
            if value_kind(lv) != value_kind(rv) {
                return op == Comparison::Ne;
            }
            let ord = compare_values_for_query(lv, rv);
            match op {
                Comparison::Eq => ord.is_eq(),
                Comparison::Ne => ord.is_ne(),
                Comparison::Lt => ord.is_lt(),
                Comparison::Le => ord.is_le(),
                Comparison::Gt => ord.is_gt(),
                Comparison::Ge => ord.is_ge(),
            }
        }
        _ => {
            let lk = canonical_cell_sort_key_for_cmp(left, right);
            let rk = canonical_cell_sort_key_for_cmp(right, left);
            let ord = lk.cmp(&rk);
            match op {
                Comparison::Eq => ord.is_eq(),
                Comparison::Ne => ord.is_ne(),
                Comparison::Lt => ord.is_lt(),
                Comparison::Le => ord.is_le(),
                Comparison::Gt => ord.is_gt(),
                Comparison::Ge => ord.is_ge(),
            }
        }
    }
}

fn canonical_cell_sort_key_for_cmp(cell: &Cell, peer: &Cell) -> String {
    if matches!((cell, peer), (Cell::Item(_), Cell::Parent(_)))
        && let Cell::Item(id) = cell
    {
        return encode_parent(Parent::Item(*id));
    }
    canonical_cell_sort_key(cell)
}

fn relation_tuples(
    store: &ReferenceStore,
    tag_under: &BTreeSet<(NodeId, NodeId)>,
    effective_types: &BTreeSet<(NodeId, TypeId)>,
    derived_rules: &BTreeMap<String, BTreeSet<Vec<Cell>>>,
    atom: &Atom,
) -> Result<Vec<Vec<Cell>>, SqlCompileError> {
    let mut rows = Vec::new();
    match &atom.relation {
        Relation::Item => {
            for item in &store.items {
                if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled) {
                    rows.push(vec![Cell::Item(item.id)]);
                }
            }
        }
        Relation::Text => {
            if let Some(Term::Literal(Cell::Value(Value::Text(phrase)))) = atom.terms.get(1) {
                if literal_phrase(phrase)?.is_none() {
                    return Ok(Vec::new());
                }
                let needle = tokenize_fts(phrase);
                if needle.is_empty() {
                    return Ok(Vec::new());
                }
                for item in &store.items {
                    if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled)
                        && count_phrase_matches(&tokenize_fts(&item.body), &needle) > 0
                    {
                        rows.push(vec![
                            Cell::Item(item.id),
                            Cell::Value(Value::Text(phrase.clone())),
                        ]);
                    }
                }
            } else {
                for item in &store.items {
                    if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled) {
                        rows.push(vec![
                            Cell::Item(item.id),
                            Cell::Value(Value::Text(item.body.clone())),
                        ]);
                    }
                }
            }
        }
        Relation::Tag => {
            for &(item, tag) in &store.tags {
                if store.is_live(item) {
                    rows.push(vec![Cell::Item(item), Cell::Item(tag)]);
                }
            }
        }
        Relation::TagUnder => {
            for &(tag, anc) in tag_under {
                rows.push(vec![Cell::Item(tag), Cell::Item(anc)]);
            }
        }
        Relation::DirectType => {
            for &(item, ty) in &store.direct_types {
                if store.is_live(item) {
                    rows.push(vec![Cell::Item(item), Cell::Type(ty)]);
                }
            }
        }
        Relation::Type => {
            for &(item, ty) in effective_types {
                rows.push(vec![Cell::Item(item), Cell::Type(ty)]);
            }
        }
        Relation::Extends => {
            for &(child, parent) in &store.type_extends {
                rows.push(vec![Cell::Type(child), Cell::Type(parent)]);
            }
        }
        Relation::Value => {
            for (item, field, val) in &store.values {
                if store.is_live(*item) {
                    rows.push(vec![
                        Cell::Item(*item),
                        Cell::Field(*field),
                        Cell::Value(val.clone()),
                    ]);
                }
            }
        }
        Relation::Edge => {
            for e in &store.edges {
                if store.is_live(e.from) && store.is_live(e.to) {
                    rows.push(vec![
                        Cell::Edge(e.id),
                        Cell::Item(e.from),
                        Cell::EdgeKind(e.kind),
                        Cell::Item(e.to),
                    ]);
                }
            }
        }
        Relation::Placed => {
            for pl in &store.placements {
                if store.is_live(pl.child) {
                    rows.push(vec![
                        Cell::Placement(pl.id),
                        Cell::Parent(pl.parent),
                        Cell::Item(pl.child),
                    ]);
                }
            }
        }
        Relation::Source => {
            for &(item, edition) in &store.sources {
                if store.is_live(item) {
                    rows.push(vec![Cell::Item(item), Cell::Edition(edition)]);
                }
            }
        }
        Relation::Incomplete => {
            for &item in &store.incomplete {
                if store.is_live(item) {
                    rows.push(vec![Cell::Item(item)]);
                }
            }
        }
        Relation::Conflict => {
            for &(item, field, kind) in &store.conflicts {
                rows.push(vec![
                    Cell::Item(item),
                    Cell::Field(field),
                    Cell::Diagnostic(kind),
                ]);
            }
        }
        Relation::Alternative => {
            for alt in &store.alternatives {
                rows.push(vec![
                    Cell::Item(alt.item),
                    Cell::Field(alt.field),
                    Cell::Value(alt.value.clone()),
                    Cell::Operation(alt.operation),
                ]);
            }
        }
        Relation::Unresolved => {
            for &(edge, target, reason) in &store.unresolved {
                rows.push(vec![
                    Cell::Edge(edge),
                    Cell::Item(target),
                    Cell::Unavailable(reason),
                ]);
            }
        }
        Relation::Rule(name) => {
            if let Some(tuples) = derived_rules.get(name) {
                rows.extend(tuples.iter().cloned());
            }
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod rc36_r158b_tests {
    use super::*;

    #[test]
    fn rc36_cr250_056() {
        let mut store = ReferenceStore::default();
        for idx in 1..=129u64 {
            let body = if idx == 129 {
                "alpha alpha alpha".to_string()
            } else {
                "alpha".to_string()
            };
            store.items.push(ReferenceItem {
                id: NodeId::Note(crate::graph::OpId {
                    clock: idx,
                    device: 1,
                }),
                body,
                status: ItemStatus::Live,
            });
        }
        let legacy = CheckedLegacyQuery {
            query: SavedQuery::Text("alpha".to_string()),
        };
        let rows = eval_legacy_reference(&store, &legacy, 200, 0).expect("eval");
        assert_eq!(rows.len(), 128, "must cap candidates at 128 before ranking");
        let last_id = NodeId::Note(crate::graph::OpId {
            clock: 129,
            device: 1,
        });
        assert!(
            !rows.iter().any(|r| r.first() == Some(&Cell::Item(last_id))),
            "129th matching rowid must be excluded by legacy cap"
        );
    }

    #[test]
    fn rc36_cr250_053() {
        let clauses_65 = vec!["item(?i)"; 65].join(", ");
        let text_65 = format!("return (?i) where {clauses_65}.");
        let limits = crate::graph::query::Limits::default();
        let saved_65 = crate::graph::query::SavedDefinition {
            version: crate::graph::query::QUERY_VERSION,
            definition: crate::graph::query::QueryDefinition::Advanced(
                crate::graph::query::parse_query(&text_65, limits).expect("parse 65"),
            ),
        };
        let checked_65 = crate::graph::query::check_definition(&saved_65, limits)
            .expect("check 65 passes default 128-clause limit");
        let err = compile_simple(&checked_65, 10, 0)
            .expect_err("65-table conjunction must be rejected before SQLite execution");
        assert!(
            err.to_string().contains("64"),
            "error should mention SQLite's 64-table join limit: {err}"
        );
    }

    #[test]
    fn cr265_4972635455_candidate_cap_marks_incomplete() {
        let make_store = |count: u64| {
            let mut store = ReferenceStore::default();
            for idx in 1..=count {
                store.items.push(ReferenceItem {
                    id: NodeId::Note(crate::graph::OpId {
                        clock: idx,
                        device: 1,
                    }),
                    body: "alpha".to_string(),
                    status: ItemStatus::Live,
                });
            }
            store
        };
        let legacy = CheckedLegacyQuery {
            query: SavedQuery::Text("alpha".to_string()),
        };

        let (rows_128, cap_hit_128) =
            eval_legacy_reference_with_cap_status(&make_store(128), &legacy, 1000, 0)
                .expect("eval 128");
        assert_eq!(rows_128.len(), 128);
        assert!(!cap_hit_128, "exactly 128 matches fits within the cap");

        let (rows_129, cap_hit_129) =
            eval_legacy_reference_with_cap_status(&make_store(129), &legacy, 1000, 0)
                .expect("eval 129");
        assert_eq!(rows_129.len(), 128);
        assert!(cap_hit_129, "129 matches must report candidate cap hit");
    }
}
