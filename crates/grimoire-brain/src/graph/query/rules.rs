//! Recursive rule compilation and in-memory fixed-point reference evaluation
//! for Brain queries (Session 9).
//!
//! Takes the checked AST from Session 8 (`query/check.rs`) and compiles
//! stratified recursive rules into either:
//! - a bounded `WITH RECURSIVE ... UNION ... LIMIT ?` CTE (for single-clause
//!   linear self-recursive strata), or
//! - semi-naive fixed-point delta rounds over indexed private `temp` tables
//!   (for mutually recursive SCCs, multi-call recursive rules, or rules with
//!   multiple recursive clauses).
//!
//! All SQLite identifiers are generated strictly from internal integer indices;
//! user literals are always bound as [`SqlParam`] parameters.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::time::Instant;

use crate::graph::edges::{EdgeId, EdgeKind, UnavailableEndpoint};
use crate::graph::fields::{ChoiceId, DiagnosticKind, Value};
use crate::graph::items::{ItemStatus, Parent, PlacementId};
use crate::graph::query::check::{
    CheckedAdvancedQuery, CheckedQuery, ColumnKind, ExecutionKind, value_kind,
};
use crate::graph::query::parser::{
    decode_creation, encode_diagnostic_kind, encode_edge_id, encode_edge_kind, encode_edition_key,
    encode_field_id, encode_operation_id, encode_parent, encode_placement_id, encode_type_id,
    encode_unavailable_endpoint,
};
use crate::graph::query::sql::{
    ColumnSpec, CompiledSql, ReferenceStore, SqlCompileError, SqlParam, compare_values_for_query,
    compile_simple, encode_value_kind, encode_value_sort_key, encode_value_text_rep,
    eval_reference, literal_phrase,
};
use crate::graph::query::{
    Atom, CancelHandle, Cell, Clause, Comparison, Limit, Limits, Relation, Rule, Term,
};
use crate::graph::taxonomy::TypeId;
use crate::graph::{GraphOpId, OperationId};
use crate::library::EditionKey;
use crate::model::{Builtin, FieldId, NodeId, OpId};

/// Complete compiled execution plan for a checked Brain query.
#[derive(Clone, Debug, PartialEq)]
pub enum CompiledRulePlan {
    /// Non-recursive or legacy query compiled by Session 8's [`compile_simple`].
    Simple(CompiledSql),
    /// Stratified recursive query plan targeting private `temp` tables.
    Staged(StagedRulePlan),
}

/// Stratified execution plan using private SQLite `temp` tables.
#[derive(Clone, Debug, PartialEq)]
pub struct StagedRulePlan {
    pub needs_tag_under: bool,
    pub needs_effective_type: bool,
    pub rule_tables: Vec<RuleTableSpec>,
    pub strata: Vec<StratumPlan>,
    pub final_query: CompiledSql,
    pub columns: Vec<ColumnSpec>,
}

/// Schema and DDL for one rule's private `temp` tables (`_r_N`, `_d_N`, `_n_N`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleTableSpec {
    pub rule_name: String,
    pub table_name: String,
    pub delta_table_name: String,
    pub next_table_name: String,
    pub needs_delta_tables: bool,
    pub column_count: usize,
    pub create_ddl: Vec<String>,
    pub drop_ddl: Vec<String>,
}

/// Execution strategy for one strongly connected component (stratum).
#[derive(Clone, Debug, PartialEq)]
pub enum StratumPlan {
    /// Non-recursive single-rule stratum populated in one bounded INSERT.
    NonRecursive {
        rule_idx: usize,
        step: BoundedSqlStep,
    },
    /// Single-rule linear self-recursive stratum compiled to a bounded
    /// `WITH RECURSIVE ... UNION ... LIMIT ?` CTE.
    LinearCte {
        rule_idx: usize,
        step: BoundedSqlStep,
    },
    /// General recursive stratum (mutually recursive SCC, multi-call recursive
    /// rule, or rule with multiple recursive clauses) evaluated by semi-naive
    /// fixed-point rounds.
    FixedPoint {
        rule_indices: Vec<usize>,
        seed_steps: Vec<DeltaStep>,
        delta_steps: Vec<DeltaStep>,
    },
}

/// One parameterized SQL `INSERT` statement whose trailing `LIMIT` parameter is
/// filled in at runtime with `(remaining_candidates + 1)` so bound exhaustion is
/// detected before the result is ever consumed.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundedSqlStep {
    pub sql: String,
    pub params: Vec<SqlParam>,
    /// 0-based index into `params` where the runtime `LIMIT` value is written.
    pub limit_param_idx: usize,
}

/// One seed or semi-naive delta step targeting a specific rule in an SCC.
#[derive(Clone, Debug, PartialEq)]
pub struct DeltaStep {
    pub target_rule_idx: usize,
    pub step: BoundedSqlStep,
}

/// Compile any [`CheckedQuery`] into a [`CompiledRulePlan`].
///
/// Non-recursive and legacy queries delegate directly to Session 8's
/// [`compile_simple`]. Recursive queries are compiled stratum by stratum in
/// topological dependency order.
pub fn compile_rules(
    checked: &CheckedQuery,
    limit: usize,
    offset: usize,
) -> Result<CompiledRulePlan, SqlCompileError> {
    match checked {
        CheckedQuery::Legacy(_) => Ok(CompiledRulePlan::Simple(compile_simple(
            checked, limit, offset,
        )?)),
        CheckedQuery::Advanced(adv) => {
            if adv.execution == ExecutionKind::Simple {
                return Ok(CompiledRulePlan::Simple(compile_simple(
                    checked, limit, offset,
                )?));
            }
            compile_staged_plan(adv, limit, offset).map(CompiledRulePlan::Staged)
        }
    }
}

fn compile_staged_plan(
    adv: &CheckedAdvancedQuery,
    limit: usize,
    offset: usize,
) -> Result<StagedRulePlan, SqlCompileError> {
    let mut grouped: BTreeMap<&str, Vec<&Rule>> = BTreeMap::new();
    for rule in &adv.query.rules {
        grouped.entry(rule.name.as_str()).or_default().push(rule);
    }

    // Defensive check: reject any negative dependency inside a recursive stratum
    // even if a caller bypassed `check_definition`.
    for stratum in &adv.strata {
        let members: BTreeSet<&str> = stratum.rules.iter().map(String::as_str).collect();
        for name in &stratum.rules {
            if let Some(clauses) = grouped.get(name.as_str()) {
                for rule in clauses {
                    for clause in &rule.body {
                        if let Clause::Negative(Atom {
                            relation: Relation::Rule(dep),
                            ..
                        }) = clause
                            && members.contains(dep.as_str())
                        {
                            return Err(SqlCompileError::Internal(format!(
                                "Unstratifiable negation across recursive rule group: {}",
                                stratum.rules.join(", ")
                            )));
                        }
                    }
                }
            }
        }
    }

    // Assign deterministic table indices and build table specs.
    let mut rule_index_map: BTreeMap<String, usize> = BTreeMap::new();
    let mut rule_table_names: BTreeMap<String, String> = BTreeMap::new();
    let mut rule_tables: Vec<RuleTableSpec> = Vec::new();

    for stratum in &adv.strata {
        let strategy = classify_stratum(stratum, &grouped);
        let needs_delta = matches!(strategy, StratumStrategy::FixedPoint);
        for rule_name in &stratum.rules {
            let idx = rule_tables.len();
            rule_index_map.insert(rule_name.clone(), idx);
            let table_name = format!("temp._r_{idx}");
            rule_table_names.insert(rule_name.clone(), table_name.clone());
            let sig = adv.rule_signatures.get(rule_name).ok_or_else(|| {
                SqlCompileError::Internal(format!("Missing signature for rule `{rule_name}`"))
            })?;
            rule_tables.push(build_rule_table_spec(idx, rule_name, sig, needs_delta));
        }
    }

    let mut needs_tag_under = false;
    let mut needs_effective_type = false;
    let mut strata_plans = Vec::with_capacity(adv.strata.len());

    for stratum in &adv.strata {
        let strategy = classify_stratum(stratum, &grouped);
        match strategy {
            StratumStrategy::NonRecursive => {
                let rule_name = &stratum.rules[0];
                let rule_idx = rule_index_map[rule_name];
                let sig = &adv.rule_signatures[rule_name];
                let clauses = grouped.get(rule_name.as_str()).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Missing clauses for rule `{rule_name}`"))
                })?;

                let mut builder = RuleSqlBuilder::new(&adv.rule_signatures, &rule_table_names);
                let mut union_parts = Vec::with_capacity(clauses.len());
                for rule in clauses {
                    let proj = rule_projection(rule, sig);
                    let sql =
                        builder.compile_conjunction(&rule.body, &proj, None, None, false, None)?;
                    union_parts.push(sql);
                }
                let limit_param_idx = builder.params.len();
                let limit_ph = builder.bind_param(SqlParam::Integer(0));
                let target_table = &rule_tables[rule_idx].table_name;
                // DISTINCT before LIMIT so duplicate rows cannot use up the bound.
                let sql = format!(
                    "INSERT OR IGNORE INTO {target_table} SELECT DISTINCT * FROM ({}) LIMIT {limit_ph}",
                    union_parts.join(" UNION ")
                );
                needs_tag_under |= builder.needs_tag_under;
                needs_effective_type |= builder.needs_effective_type;
                strata_plans.push(StratumPlan::NonRecursive {
                    rule_idx,
                    step: BoundedSqlStep {
                        sql,
                        params: builder.params,
                        limit_param_idx,
                    },
                });
            }
            StratumStrategy::LinearCte => {
                let rule_name = &stratum.rules[0];
                let rule_idx = rule_index_map[rule_name];
                let sig = &adv.rule_signatures[rule_name];
                let clauses = grouped.get(rule_name.as_str()).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Missing clauses for rule `{rule_name}`"))
                })?;

                let mut base_rules = Vec::new();
                let mut rec_rules = Vec::new();
                for rule in clauses {
                    if count_scc_calls(&rule.body, &BTreeSet::from([rule_name.as_str()])) == 0 {
                        base_rules.push(*rule);
                    } else {
                        rec_rules.push(*rule);
                    }
                }

                // If there are no base rules, the least fixed point is empty.
                if base_rules.is_empty() {
                    let mut builder = RuleSqlBuilder::new(&adv.rule_signatures, &rule_table_names);
                    let limit_param_idx = builder.params.len();
                    let limit_ph = builder.bind_param(SqlParam::Integer(0));
                    let target_table = &rule_tables[rule_idx].table_name;
                    let col_count = rule_tables[rule_idx].column_count;
                    let nulls = vec!["NULL"; col_count].join(", ");
                    let sql = format!(
                        "INSERT OR IGNORE INTO {target_table} SELECT {nulls} WHERE 0 LIMIT {limit_ph}"
                    );
                    strata_plans.push(StratumPlan::LinearCte {
                        rule_idx,
                        step: BoundedSqlStep {
                            sql,
                            params: builder.params,
                            limit_param_idx,
                        },
                    });
                    continue;
                }

                let cte_name = "_rec_cte";
                let col_names: Vec<String> = (0..rule_tables[rule_idx].column_count)
                    .map(|i| format!("c{i}"))
                    .collect();

                let mut builder = RuleSqlBuilder::new(&adv.rule_signatures, &rule_table_names);
                let mut base_parts = Vec::with_capacity(base_rules.len());
                for rule in &base_rules {
                    let proj = rule_projection(rule, sig);
                    base_parts.push(
                        builder.compile_conjunction(&rule.body, &proj, None, None, false, None)?,
                    );
                }

                let mut overrides = BTreeMap::new();
                overrides.insert(rule_name.clone(), cte_name.to_string());
                let rec_rule = rec_rules[0];
                let rec_proj = rule_projection(rec_rule, sig);
                let rec_part = builder.compile_conjunction(
                    &rec_rule.body,
                    &rec_proj,
                    Some(&overrides),
                    None,
                    false,
                    None,
                )?;

                let limit_param_idx = builder.params.len();
                let limit_ph = builder.bind_param(SqlParam::Integer(0));
                let target_table = &rule_tables[rule_idx].table_name;

                let sql = format!(
                    "WITH RECURSIVE {cte_name}({}) AS ({} UNION {rec_part}) \
                     INSERT OR IGNORE INTO {target_table} SELECT * FROM {cte_name} LIMIT {limit_ph}",
                    col_names.join(", "),
                    base_parts.join(" UNION ")
                );
                needs_tag_under |= builder.needs_tag_under;
                needs_effective_type |= builder.needs_effective_type;
                strata_plans.push(StratumPlan::LinearCte {
                    rule_idx,
                    step: BoundedSqlStep {
                        sql,
                        params: builder.params,
                        limit_param_idx,
                    },
                });
            }
            StratumStrategy::FixedPoint => {
                let scc_names: BTreeSet<&str> = stratum.rules.iter().map(String::as_str).collect();
                let rule_indices: Vec<usize> =
                    stratum.rules.iter().map(|n| rule_index_map[n]).collect();

                let mut seed_steps = Vec::new();
                let mut delta_steps = Vec::new();

                for rule_name in &stratum.rules {
                    let target_rule_idx = rule_index_map[rule_name];
                    let sig = &adv.rule_signatures[rule_name];
                    let clauses = grouped.get(rule_name.as_str()).ok_or_else(|| {
                        SqlCompileError::Internal(format!("Missing clauses for rule `{rule_name}`"))
                    })?;
                    let next_table = &rule_tables[target_rule_idx].next_table_name;
                    let full_table = &rule_tables[target_rule_idx].table_name;

                    for rule in clauses {
                        let scc_call_positions = find_scc_call_positions(&rule.body, &scc_names);
                        let proj = rule_projection(rule, sig);

                        if scc_call_positions.is_empty() {
                            // Seed clause (Round 0)
                            let mut builder =
                                RuleSqlBuilder::new(&adv.rule_signatures, &rule_table_names);
                            let select_sql = builder
                                .compile_conjunction(&rule.body, &proj, None, None, false, None)?;
                            let limit_param_idx = builder.params.len();
                            let limit_ph = builder.bind_param(SqlParam::Integer(0));
                            // Dedupe before LIMIT: duplicate rows, or rows an
                            // earlier seed clause already staged, must not use
                            // up the bound and hide a distinct row.
                            let sql = format!(
                                "INSERT OR IGNORE INTO {next_table} \
                                 SELECT * FROM ({select_sql} EXCEPT SELECT * FROM {next_table}) \
                                 LIMIT {limit_ph}"
                            );
                            needs_tag_under |= builder.needs_tag_under;
                            needs_effective_type |= builder.needs_effective_type;
                            seed_steps.push(DeltaStep {
                                target_rule_idx,
                                step: BoundedSqlStep {
                                    sql,
                                    params: builder.params,
                                    limit_param_idx,
                                },
                            });
                        } else {
                            // Semi-naive delta expansion: one query per recursive call position.
                            for &delta_clause_idx in &scc_call_positions {
                                let mut builder =
                                    RuleSqlBuilder::new(&adv.rule_signatures, &rule_table_names);
                                let delta_target = match &rule.body[delta_clause_idx] {
                                    Clause::Positive(Atom {
                                        relation: Relation::Rule(dep),
                                        ..
                                    }) => {
                                        let dep_idx = rule_index_map[dep];
                                        (
                                            delta_clause_idx,
                                            rule_tables[dep_idx].delta_table_name.clone(),
                                        )
                                    }
                                    _ => {
                                        return Err(SqlCompileError::Internal(
                                            "Expected positive recursive call".to_string(),
                                        ));
                                    }
                                };
                                let select_sql = builder.compile_conjunction(
                                    &rule.body,
                                    &proj,
                                    None,
                                    Some(&delta_target),
                                    false,
                                    None,
                                )?;
                                let limit_param_idx = builder.params.len();
                                let limit_ph = builder.bind_param(SqlParam::Integer(0));
                                let sql = format!(
                                    "INSERT OR IGNORE INTO {next_table} \
                                     SELECT * FROM ({select_sql} EXCEPT SELECT * FROM {full_table} \
                                     EXCEPT SELECT * FROM {next_table}) \
                                     LIMIT {limit_ph}"
                                );
                                needs_tag_under |= builder.needs_tag_under;
                                needs_effective_type |= builder.needs_effective_type;
                                delta_steps.push(DeltaStep {
                                    target_rule_idx,
                                    step: BoundedSqlStep {
                                        sql,
                                        params: builder.params,
                                        limit_param_idx,
                                    },
                                });
                            }
                        }
                    }
                }

                strata_plans.push(StratumPlan::FixedPoint {
                    rule_indices,
                    seed_steps,
                    delta_steps,
                });
            }
        }
    }

    // Final query projection reading from materialized `temp._r_*` tables.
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

    let mut final_builder = RuleSqlBuilder::new(&adv.rule_signatures, &rule_table_names);
    let final_sql = final_builder.compile_conjunction(
        &adv.query.body,
        &proj_vars,
        None,
        None,
        true,
        Some((limit, offset)),
    )?;
    needs_tag_under |= final_builder.needs_tag_under;
    needs_effective_type |= final_builder.needs_effective_type;

    let columns: Vec<ColumnSpec> = proj_vars
        .into_iter()
        .map(|(name, kind)| ColumnSpec { name, kind })
        .collect();

    Ok(StagedRulePlan {
        needs_tag_under,
        needs_effective_type,
        rule_tables,
        strata: strata_plans,
        final_query: CompiledSql {
            sql: final_sql,
            params: final_builder.params,
            columns: columns.clone(),
            preserves_legacy_order: false,
        },
        columns,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StratumStrategy {
    NonRecursive,
    LinearCte,
    FixedPoint,
}

fn classify_stratum(
    stratum: &crate::graph::query::check::Stratum,
    grouped: &BTreeMap<&str, Vec<&Rule>>,
) -> StratumStrategy {
    if !stratum.recursive {
        return StratumStrategy::NonRecursive;
    }
    if stratum.rules.len() > 1 {
        return StratumStrategy::FixedPoint;
    }
    let name = stratum.rules[0].as_str();
    let scc = BTreeSet::from([name]);
    let Some(clauses) = grouped.get(name) else {
        return StratumStrategy::FixedPoint;
    };

    let mut recursive_clause_count = 0usize;
    for rule in clauses {
        let calls = count_scc_calls(&rule.body, &scc);
        if calls > 1 {
            return StratumStrategy::FixedPoint;
        }
        if calls == 1 {
            recursive_clause_count += 1;
        }
    }

    // SQLite's `WITH RECURSIVE` supports exactly one recursive SELECT term.
    // Multiple recursive clauses for the same rule use the semi-naive runner.
    if recursive_clause_count == 1 {
        StratumStrategy::LinearCte
    } else {
        StratumStrategy::FixedPoint
    }
}

fn count_scc_calls(body: &[Clause], scc: &BTreeSet<&str>) -> usize {
    body.iter()
        .filter(|clause| {
            matches!(
                clause,
                Clause::Positive(Atom {
                    relation: Relation::Rule(dep),
                    ..
                }) if scc.contains(dep.as_str())
            )
        })
        .count()
}

fn find_scc_call_positions(body: &[Clause], scc: &BTreeSet<&str>) -> Vec<usize> {
    body.iter()
        .enumerate()
        .filter_map(|(idx, clause)| match clause {
            Clause::Positive(Atom {
                relation: Relation::Rule(dep),
                ..
            }) if scc.contains(dep.as_str()) => Some(idx),
            _ => None,
        })
        .collect()
}

fn rule_projection(rule: &Rule, sig: &[ColumnKind]) -> Vec<(String, ColumnKind)> {
    rule.parameters
        .iter()
        .cloned()
        .zip(sig.iter().copied())
        .collect()
}

fn build_rule_table_spec(
    idx: usize,
    rule_name: &str,
    sig: &[ColumnKind],
    needs_delta_tables: bool,
) -> RuleTableSpec {
    let table_name = format!("temp._r_{idx}");
    let delta_table_name = format!("temp._d_{idx}");
    let next_table_name = format!("temp._n_{idx}");

    let mut col_defs = Vec::new();
    let mut key_cols = Vec::new();
    let mut index_cols = Vec::new();
    let mut col_idx = 0usize;

    for &kind in sig {
        if kind == ColumnKind::Value {
            col_defs.push(format!("c{col_idx} TEXT NOT NULL"));
            col_defs.push(format!("c{} TEXT NOT NULL", col_idx + 1));
            col_defs.push(format!("c{} REAL", col_idx + 2));
            col_defs.push(format!("c{} TEXT", col_idx + 3));
            col_defs.push(format!("c{} TEXT NOT NULL", col_idx + 4));
            // `sort_key` + `raw_json` are NOT NULL and uniquely identify a Value.
            key_cols.push(format!("c{}", col_idx + 1));
            key_cols.push(format!("c{}", col_idx + 4));
            col_idx += 5;
        } else {
            let col = format!("c{col_idx}");
            col_defs.push(format!("{col} TEXT NOT NULL"));
            key_cols.push(col.clone());
            index_cols.push(col);
            col_idx += 1;
        }
    }

    let schema_body = format!("{}, UNIQUE ({})", col_defs.join(", "), key_cols.join(", "));

    let mut create_ddl = Vec::new();
    let mut drop_ddl = Vec::new();

    create_ddl.push(format!("CREATE TEMP TABLE _r_{idx} ({schema_body})"));
    for (i, col) in index_cols.iter().enumerate() {
        create_ddl.push(format!(
            "CREATE INDEX temp.idx_r_{idx}_{i} ON _r_{idx}({col})"
        ));
    }
    drop_ddl.push(format!("DROP TABLE IF EXISTS temp._r_{idx}"));

    if needs_delta_tables {
        create_ddl.push(format!("CREATE TEMP TABLE _d_{idx} ({schema_body})"));
        for (i, col) in index_cols.iter().enumerate() {
            create_ddl.push(format!(
                "CREATE INDEX temp.idx_d_{idx}_{i} ON _d_{idx}({col})"
            ));
        }
        create_ddl.push(format!("CREATE TEMP TABLE _n_{idx} ({schema_body})"));
        drop_ddl.push(format!("DROP TABLE IF EXISTS temp._d_{idx}"));
        drop_ddl.push(format!("DROP TABLE IF EXISTS temp._n_{idx}"));
    }

    RuleTableSpec {
        rule_name: rule_name.to_string(),
        table_name,
        delta_table_name,
        next_table_name,
        needs_delta_tables,
        column_count: col_idx,
        create_ddl,
        drop_ddl,
    }
}

/// SQL DDL for materializing `_tag_under` and `_effective_type` helper temp
/// tables once per query run so recursive rules can join against them cleanly.
pub const TAG_UNDER_TEMP_DDL: &str = "
CREATE TEMP TABLE _tag_under (
    tag TEXT NOT NULL,
    ancestor TEXT NOT NULL,
    PRIMARY KEY (tag, ancestor)
) WITHOUT ROWID;
CREATE INDEX temp.idx_tag_under_ancestor ON _tag_under(ancestor, tag);
";

pub const TAG_UNDER_POPULATE_SQL: &str = "
WITH RECURSIVE _tu(tag, ancestor) AS (
    SELECT tag, tag FROM graph_tags
    UNION SELECT child, child FROM graph_tag_parents
    UNION SELECT parent, parent FROM graph_tag_parents
    UNION SELECT child, parent FROM graph_tag_parents
    UNION SELECT u.tag, p.parent FROM _tu AS u JOIN graph_tag_parents AS p ON u.ancestor = p.child
)
INSERT OR IGNORE INTO temp._tag_under(tag, ancestor) SELECT tag, ancestor FROM _tu
";

pub const EFFECTIVE_TYPE_TEMP_DDL: &str = "
CREATE TEMP TABLE _effective_type (
    item TEXT NOT NULL,
    type_id TEXT NOT NULL,
    PRIMARY KEY (item, type_id)
) WITHOUT ROWID;
CREATE INDEX temp.idx_effective_type_type ON _effective_type(type_id, item);
";

pub const EFFECTIVE_TYPE_POPULATE_SQL: &str = "
WITH RECURSIVE _et(item, type_id) AS (
    SELECT dt.item, dt.type_id
    FROM graph_direct_types AS dt
    JOIN graph_items AS gi ON gi.item = dt.item
    WHERE gi.status IN ('live', 'unfiled')
    UNION SELECT et.item, te.parent
    FROM _et AS et
    JOIN graph_type_extends AS te ON et.type_id = te.child
)
INSERT OR IGNORE INTO temp._effective_type(item, type_id) SELECT item, type_id FROM _et
";

// ---------------------------------------------------------------------------
// Parameterized SQL builder for recursive strata & final projection
// ---------------------------------------------------------------------------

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

struct RuleSqlBuilder<'a> {
    params: Vec<SqlParam>,
    alias_counter: usize,
    needs_tag_under: bool,
    needs_effective_type: bool,
    rule_signatures: &'a BTreeMap<String, Vec<ColumnKind>>,
    rule_tables: &'a BTreeMap<String, String>,
}

impl<'a> RuleSqlBuilder<'a> {
    fn new(
        rule_signatures: &'a BTreeMap<String, Vec<ColumnKind>>,
        rule_tables: &'a BTreeMap<String, String>,
    ) -> Self {
        Self {
            params: Vec::new(),
            alias_counter: 0,
            needs_tag_under: false,
            needs_effective_type: false,
            rule_signatures,
            rule_tables,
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
        rule_name_overrides: Option<&BTreeMap<String, String>>,
        clause_table_override: Option<&(usize, String)>,
        distinct_and_ordered: bool,
        limit_offset: Option<(usize, usize)>,
    ) -> Result<String, SqlCompileError> {
        let mut from_parts: Vec<String> = Vec::new();
        let mut where_parts: Vec<String> = Vec::new();
        let mut env: BTreeMap<String, VarExpr> = BTreeMap::new();

        for (clause_idx, clause) in clauses.iter().enumerate() {
            if let Clause::Positive(atom) = clause {
                let table_override = clause_table_override
                    .filter(|(idx, _)| *idx == clause_idx)
                    .map(|(_, tbl)| tbl.as_str());
                self.compile_positive_atom(
                    atom,
                    rule_name_overrides,
                    table_override,
                    &mut from_parts,
                    &mut where_parts,
                    &mut env,
                )?;
            }
        }

        for clause in clauses {
            if let Clause::Negative(atom) = clause {
                let expr = self.compile_negative_atom(atom, rule_name_overrides, &env)?;
                where_parts.push(expr);
            }
        }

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
        if from_parts.len() > crate::graph::query::sql::MAX_SQLITE_JOIN_TABLES {
            return Err(SqlCompileError::Internal(format!(
                "Query conjunction joins {} tables, exceeding SQLite's {}-table limit",
                from_parts.len(),
                crate::graph::query::sql::MAX_SQLITE_JOIN_TABLES
            )));
        }

        let from_sql = from_parts.join(" CROSS JOIN ");

        if distinct_and_ordered {
            let where_sql = if where_parts.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", where_parts.join(" AND "))
            };
            let mut inner_cols = Vec::new();
            let mut outer_cols = Vec::new();
            let mut order_cols = Vec::new();
            for (idx, (var, expected_kind)) in project_vars.iter().enumerate() {
                let binding = env.get(var).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Unbound projected variable `?{var}`"))
                })?;
                match binding {
                    VarExpr::Scalar { col, kind } => {
                        let projected = project_scalar_expr(col, *kind, *expected_kind);
                        inner_cols.push(format!("{projected} AS c{idx}"));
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
            let mut select_cols = Vec::new();
            for (var, expected_kind) in project_vars {
                let binding = env.get(var).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Unbound rule variable `?{var}`"))
                })?;
                match (binding, expected_kind) {
                    (VarExpr::Scalar { col, kind }, exp) => {
                        if *kind == ColumnKind::Parent && *exp == ColumnKind::Item {
                            where_parts.push(format!("{col} LIKE 'item:%'"));
                            select_cols.push(format!("substr({col}, 6)"));
                        } else {
                            select_cols.push(project_scalar_expr(col, *kind, *exp));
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
            let where_sql = if where_parts.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", where_parts.join(" AND "))
            };
            Ok(format!(
                "SELECT {} FROM {from_sql}{where_sql}",
                select_cols.join(", ")
            ))
        }
    }

    fn compile_positive_atom(
        &mut self,
        atom: &Atom,
        rule_name_overrides: Option<&BTreeMap<String, String>>,
        table_override: Option<&str>,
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
                from_parts.push(format!("temp._tag_under AS {alias}"));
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
                from_parts.push(format!("temp._effective_type AS {alias}"));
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
                let table = if let Some(tbl) = table_override {
                    tbl.to_string()
                } else if let Some(ov) = rule_name_overrides.and_then(|m| m.get(name)) {
                    ov.clone()
                } else {
                    self.rule_tables.get(name).cloned().ok_or_else(|| {
                        SqlCompileError::Internal(format!("Missing table for rule `{name}`"))
                    })?
                };
                let sig = self.rule_signatures.get(name).ok_or_else(|| {
                    SqlCompileError::Internal(format!("Missing signature for rule `{name}`"))
                })?;
                from_parts.push(format!("{table} AS {alias}"));
                let mut col_idx = 0usize;
                for (term, &kind) in atom.terms.iter().zip(sig.iter()) {
                    if kind == ColumnKind::Value {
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
                            kind,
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
        rule_name_overrides: Option<&BTreeMap<String, String>>,
        outer_env: &BTreeMap<String, VarExpr>,
    ) -> Result<String, SqlCompileError> {
        if atom.relation == Relation::Text
            && let Some(Term::Literal(Cell::Value(Value::Text(phrase)))) = atom.terms.get(1)
            && literal_phrase(phrase)?.is_none()
        {
            return Ok("1 = 1".to_string());
        }

        let mut inner_from = Vec::new();
        let mut inner_where = Vec::new();
        let mut inner_env = outer_env.clone();
        self.compile_positive_atom(
            atom,
            rule_name_overrides,
            None,
            &mut inner_from,
            &mut inner_where,
            &mut inner_env,
        )?;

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

fn project_scalar_expr(col: &str, actual: ColumnKind, expected: ColumnKind) -> String {
    if actual == ColumnKind::Item && expected == ColumnKind::Parent {
        format!("('item:' || {col})")
    } else {
        col.to_string()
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

// ---------------------------------------------------------------------------
// Canonical Cell decoding (exact inverse of Session 8's SQL column encoding)
// ---------------------------------------------------------------------------

/// Decode one SQLite result column string into a domain [`Cell`].
pub fn decode_cell(raw: &str, kind: ColumnKind) -> Result<Cell, SqlCompileError> {
    let err =
        || SqlCompileError::Internal(format!("Failed to decode `{raw}` as query column {kind:?}"));
    match kind {
        ColumnKind::Item => NodeId::from_str(raw).map(Cell::Item).map_err(|_| err()),
        ColumnKind::Parent => decode_parent(raw).map(Cell::Parent).ok_or_else(err),
        ColumnKind::Placement => decode_placement_id(raw)
            .map(Cell::Placement)
            .ok_or_else(err),
        ColumnKind::Edge => decode_edge_id(raw).map(Cell::Edge).ok_or_else(err),
        ColumnKind::EdgeKind => decode_edge_kind(raw).map(Cell::EdgeKind).ok_or_else(err),
        ColumnKind::Type => decode_type_id(raw).map(Cell::Type).ok_or_else(err),
        ColumnKind::Field => decode_field_id(raw).map(Cell::Field).ok_or_else(err),
        ColumnKind::Value => serde_json::from_str::<Value>(raw)
            .map(Cell::Value)
            .map_err(|_| err()),
        ColumnKind::Operation => decode_operation_id(raw)
            .map(Cell::Operation)
            .ok_or_else(err),
        ColumnKind::Edition => decode_edition_key(raw).map(Cell::Edition).ok_or_else(err),
        ColumnKind::Diagnostic => decode_diagnostic_kind(raw)
            .map(Cell::Diagnostic)
            .ok_or_else(err),
        ColumnKind::Unavailable => decode_unavailable_endpoint(raw)
            .map(Cell::Unavailable)
            .ok_or_else(err),
    }
}

fn decode_parent(raw: &str) -> Option<Parent> {
    if raw == "root" {
        return Some(Parent::Root);
    }
    let rest = raw.strip_prefix("item:")?;
    NodeId::from_str(rest).ok().map(Parent::Item)
}

fn decode_placement_id(raw: &str) -> Option<PlacementId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "legacy" => NodeId::from_str(rest).ok().map(PlacementId::Legacy),
        "created" => decode_creation(rest).map(PlacementId::Created),
        _ => None,
    }
}

fn decode_edge_id(raw: &str) -> Option<EdgeId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "legacy" => {
            let (from, to) = rest.split_once(':')?;
            Some(EdgeId::Legacy {
                from: NodeId::from_str(from).ok()?,
                to: NodeId::from_str(to).ok()?,
            })
        }
        "created" => decode_creation(rest).map(EdgeId::Created),
        _ => None,
    }
}

fn decode_edge_kind(raw: &str) -> Option<EdgeKind> {
    if raw == "plain" {
        return Some(EdgeKind::Plain);
    }
    let rest = raw.strip_prefix("named:")?;
    decode_creation(rest).map(EdgeKind::Named)
}

fn decode_type_id(raw: &str) -> Option<TypeId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "item" => NodeId::from_str(rest).ok().map(TypeId::Item),
        "legacy" => NodeId::from_str(rest).ok().map(TypeId::LegacyCompanion),
        _ => None,
    }
}

fn decode_field_id(raw: &str) -> Option<FieldId> {
    let (kind, rest) = raw.split_once(':')?;
    match kind {
        "custom" => {
            let (clock, device) = rest.split_once(':')?;
            Some(FieldId::Custom(OpId {
                clock: u64::from_str_radix(clock, 16).ok()?,
                device: u64::from_str_radix(device, 16).ok()?,
            }))
        }
        "builtin" => {
            let (tag_name, slot) = rest.split_once(':')?;
            let tag = Builtin::ALL.into_iter().find(|b| b.name() == tag_name)?;
            let slot = u16::from_str_radix(slot, 16).ok()?;
            Some(FieldId::Builtin { tag, slot })
        }
        "graph" => decode_creation(rest).map(FieldId::Graph),
        _ => None,
    }
}

fn decode_operation_id(raw: &str) -> Option<OperationId> {
    let (kind, rest) = raw.split_once(':')?;
    let (clock, device) = rest.split_once(':')?;
    let clock = u64::from_str_radix(clock, 16).ok()?;
    let device = u64::from_str_radix(device, 16).ok()?;
    match kind {
        "legacy" => Some(OperationId::Legacy(OpId { clock, device })),
        "graph" => Some(OperationId::Graph(GraphOpId { clock, device })),
        _ => None,
    }
}

fn decode_edition_key(raw: &str) -> Option<EditionKey> {
    let mut parts = raw.split(':');
    let work = NodeId::from_str(parts.next()?).ok()?;
    let clock = u64::from_str_radix(parts.next()?, 16).ok()?;
    let device = u64::from_str_radix(parts.next()?, 16).ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(EditionKey {
        work,
        edition: OpId { clock, device },
    })
}

fn decode_diagnostic_kind(raw: &str) -> Option<DiagnosticKind> {
    match raw {
        "missing_essential" => Some(DiagnosticKind::MissingEssential),
        "unparseable" => Some(DiagnosticKind::Unparseable),
        "disallowed_value" => Some(DiagnosticKind::DisallowedValue),
        "invalid_target" => Some(DiagnosticKind::InvalidTarget),
        "excess_values" => Some(DiagnosticKind::ExcessValues),
        "value_conflict" => Some(DiagnosticKind::ValueConflict),
        "schema_conflict" => Some(DiagnosticKind::SchemaConflict),
        _ => None,
    }
}

fn decode_unavailable_endpoint(raw: &str) -> Option<UnavailableEndpoint> {
    match raw {
        "deleted" => Some(UnavailableEndpoint::Deleted),
        "pending" => Some(UnavailableEndpoint::Pending),
        "missing" => Some(UnavailableEndpoint::Missing),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Reference Fixed-Point Evaluator (domain oracle for recursive & simple rules)
// ---------------------------------------------------------------------------

/// Reason a reference fixed-point evaluation stopped before completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceAbort {
    Cancelled,
    LimitReached(Limit),
}

/// Outcome of evaluating a checked query against [`ReferenceStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceEvalOutcome {
    Complete {
        rows: Vec<Vec<Cell>>,
        has_more_in_cap: bool,
        truncated: bool,
        rounds: usize,
        staged_candidates: usize,
        scratch_bytes: usize,
    },
    Incomplete {
        reason: ReferenceAbort,
        rounds: usize,
        staged_candidates: usize,
        scratch_bytes: usize,
    },
}

/// Evaluate any [`CheckedQuery`] (legacy, simple, linear recursive, or general
/// recursive) against [`ReferenceStore`] with cooperative limits, scratch-space
/// budget, and cancellation.
pub fn eval_reference_rules(
    store: &ReferenceStore,
    checked: &CheckedQuery,
    limits: Limits,
    scratch_budget_bytes: usize,
    offset: usize,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Result<ReferenceEvalOutcome, SqlCompileError> {
    if let Some(abort) = check_budget(cancel, deadline) {
        return Ok(ReferenceEvalOutcome::Incomplete {
            reason: abort,
            rounds: 0,
            staged_candidates: 0,
            scratch_bytes: 0,
        });
    }

    match checked {
        CheckedQuery::Legacy(legacy) => {
            let cap_plus_one = limits.rows.saturating_add(1);
            let (all, candidate_cap_hit) =
                crate::graph::query::sql::eval_legacy_reference_with_cap_status(
                    store,
                    legacy,
                    cap_plus_one,
                    0,
                )?;
            if let Some(abort) = check_budget(cancel, deadline) {
                return Ok(ReferenceEvalOutcome::Incomplete {
                    reason: abort,
                    rounds: 0,
                    staged_candidates: 0,
                    scratch_bytes: 0,
                });
            }
            let mut outcome = slice_reference_rows(all, limits, offset, 0, 0, 0);
            if candidate_cap_hit
                && let ReferenceEvalOutcome::Complete { truncated, .. } = &mut outcome
            {
                *truncated = true;
            }
            Ok(outcome)
        }
        CheckedQuery::Advanced(adv) => {
            // Simple advanced queries go through the bounded evaluator too, so
            // their intermediate join bindings obey the scratch budget, the
            // cancel handle and the deadline.
            eval_recursive_reference(
                store,
                adv,
                limits,
                scratch_budget_bytes,
                offset,
                cancel,
                deadline,
            )
        }
    }
}

fn slice_reference_rows(
    all: Vec<Vec<Cell>>,
    limits: Limits,
    offset: usize,
    rounds: usize,
    staged_candidates: usize,
    scratch_bytes: usize,
) -> ReferenceEvalOutcome {
    let truncated = all.len() > limits.rows;
    let capped_len = all.len().min(limits.rows);
    let page_size = limits.page_rows.max(1);
    let start = offset.min(capped_len);
    let end = start.saturating_add(page_size).min(capped_len);
    let has_more_in_cap = end < capped_len;
    let rows = all[start..end].to_vec();
    ReferenceEvalOutcome::Complete {
        rows,
        has_more_in_cap,
        truncated,
        rounds,
        staged_candidates,
        scratch_bytes,
    }
}

/// Variable-size heap payload carried by one [`Cell`], computed directly
/// without building a sort key.
fn estimate_cell_payload_bytes(cell: &Cell) -> usize {
    match cell {
        Cell::Value(value) => estimate_value_payload_bytes(value),
        Cell::Item(_)
        | Cell::Parent(_)
        | Cell::Placement(_)
        | Cell::Edge(_)
        | Cell::EdgeKind(_)
        | Cell::Type(_)
        | Cell::Field(_)
        | Cell::Operation(_)
        | Cell::Edition(_)
        | Cell::Diagnostic(_)
        | Cell::Unavailable(_) => 0,
    }
}

/// Variable-size payload of one value, worked out without copying it.
fn estimate_value_payload_bytes(value: &Value) -> usize {
    match value {
        Value::Text(text) | Value::Url(text) => text.len(),
        Value::Choice(ChoiceId::Legacy { label, .. }) => label.len(),
        Value::FileHash(bytes) => bytes.len(),
        Value::Choice(ChoiceId::Created(_))
        | Value::Number(_)
        | Value::Date(_)
        | Value::Link(_) => 0,
    }
}

/// Rough size of one intermediate binding: map overhead, plus per entry a
/// fixed charge, the variable name and the cell's variable-size payload.
fn estimate_binding_bytes(env: &BTreeMap<String, Cell>) -> usize {
    env.iter().fold(64usize, |total, (name, cell)| {
        total
            .saturating_add(48)
            .saturating_add(name.len())
            .saturating_add(estimate_cell_payload_bytes(cell))
    })
}

/// Estimated B-tree entry size for one `(NodeId, NodeId)` pair in `tag_under`.
const TAG_CLOSURE_PAIR_BYTES: usize = std::mem::size_of::<(NodeId, NodeId)>() + 16;

/// Estimated B-tree entry size for one `(NodeId, TypeId)` pair in
/// `effective_types`.
const TYPE_CLOSURE_PAIR_BYTES: usize = std::mem::size_of::<(NodeId, TypeId)>() + 16;

/// How many closure steps run between cancel and deadline checks.
const CLOSURE_CHECK_EVERY: usize = 512;

/// Count one closure step, checking cancel and the deadline every
/// [`CLOSURE_CHECK_EVERY`] steps.
fn closure_step(
    steps: &mut usize,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Result<(), ReferenceAbort> {
    let check = steps.is_multiple_of(CLOSURE_CHECK_EVERY);
    *steps += 1;
    match check.then(|| check_budget(cancel, deadline)).flatten() {
        Some(abort) => Err(abort),
        None => Ok(()),
    }
}

/// Charge one closure pair against the run's scratch budget.
fn charge_closure_pair(
    scratch_bytes: &mut usize,
    pair_bytes: usize,
    scratch_budget_bytes: usize,
) -> Result<(), ReferenceAbort> {
    *scratch_bytes = scratch_bytes.saturating_add(pair_bytes);
    if *scratch_bytes > scratch_budget_bytes {
        Err(ReferenceAbort::LimitReached(Limit::ScratchSpace))
    } else {
        Ok(())
    }
}

fn estimate_row_bytes(row: &[Cell]) -> usize {
    // Conservative B-tree/tuple overhead plus serialized cell payload length.
    let payload: usize = row
        .iter()
        .map(|c| canonical_cell_sort_key(c).len() + 24)
        .sum();
    64usize.saturating_add(payload)
}

fn eval_recursive_reference(
    store: &ReferenceStore,
    adv: &CheckedAdvancedQuery,
    limits: Limits,
    scratch_budget_bytes: usize,
    offset: usize,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Result<ReferenceEvalOutcome, SqlCompileError> {
    let mut total_rounds = 0usize;
    let mut staged_candidates = 0usize;
    // The closures count against the same budget as every later stage.
    let mut scratch_bytes = 0usize;
    let closures = compute_tag_under(
        store,
        &mut scratch_bytes,
        scratch_budget_bytes,
        cancel,
        deadline,
    )
    .and_then(|tag_under| {
        compute_effective_types(
            store,
            &mut scratch_bytes,
            scratch_budget_bytes,
            cancel,
            deadline,
        )
        .map(|effective_types| (tag_under, effective_types))
    });
    let (tag_under, effective_types) = match closures {
        Ok(closures) => closures,
        Err(reason) => {
            return Ok(ReferenceEvalOutcome::Incomplete {
                reason,
                rounds: total_rounds,
                staged_candidates,
                scratch_bytes,
            });
        }
    };

    let mut grouped: BTreeMap<&str, Vec<&Rule>> = BTreeMap::new();
    for rule in &adv.query.rules {
        grouped.entry(rule.name.as_str()).or_default().push(rule);
    }

    let mut derived_rules: BTreeMap<String, BTreeSet<Vec<Cell>>> = BTreeMap::new();

    for stratum in &adv.strata {
        if let Some(abort) = check_budget(cancel, deadline) {
            return Ok(ReferenceEvalOutcome::Incomplete {
                reason: abort,
                rounds: total_rounds,
                staged_candidates,
                scratch_bytes,
            });
        }

        // Initialize empty relations for every rule in this stratum.
        for name in &stratum.rules {
            derived_rules.entry(name.clone()).or_default();
        }

        if !stratum.recursive {
            let rule_name = &stratum.rules[0];
            let sig = &adv.rule_signatures[rule_name];
            let mut tuples = BTreeSet::new();
            if let Some(clauses) = grouped.get(rule_name.as_str()) {
                for rule in clauses {
                    let bindings = match eval_body_bounded(
                        store,
                        &tag_under,
                        &effective_types,
                        &derived_rules,
                        &rule.body,
                        EvalBudget {
                            scratch_bytes: scratch_budget_bytes.saturating_sub(scratch_bytes),
                            cancel,
                            deadline,
                        },
                    )? {
                        Ok(b) => b,
                        Err(abort) => {
                            return Ok(ReferenceEvalOutcome::Incomplete {
                                reason: abort,
                                rounds: total_rounds,
                                staged_candidates,
                                scratch_bytes,
                            });
                        }
                    };
                    for env in bindings {
                        if let Some(row) = project_rule_row(rule, sig, &env) {
                            let row_bytes = estimate_row_bytes(&row);
                            if tuples.insert(row) {
                                staged_candidates += 1;
                                scratch_bytes = scratch_bytes.saturating_add(row_bytes);
                                if staged_candidates > limits.candidates {
                                    return Ok(ReferenceEvalOutcome::Incomplete {
                                        reason: ReferenceAbort::LimitReached(
                                            Limit::StagedCandidates,
                                        ),
                                        rounds: total_rounds,
                                        staged_candidates,
                                        scratch_bytes,
                                    });
                                }
                                if scratch_bytes > scratch_budget_bytes {
                                    return Ok(ReferenceEvalOutcome::Incomplete {
                                        reason: ReferenceAbort::LimitReached(Limit::ScratchSpace),
                                        rounds: total_rounds,
                                        staged_candidates,
                                        scratch_bytes,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            derived_rules.insert(rule_name.clone(), tuples);
            continue;
        }

        // Fixed-point loop for recursive stratum (handles linear, cyclic, mutual, multi-call).
        loop {
            total_rounds += 1;
            if let Some(abort) = check_budget(cancel, deadline) {
                return Ok(ReferenceEvalOutcome::Incomplete {
                    reason: abort,
                    rounds: total_rounds,
                    staged_candidates,
                    scratch_bytes,
                });
            }

            let mut round_additions: BTreeMap<String, BTreeSet<Vec<Cell>>> = BTreeMap::new();
            let mut new_in_round = 0usize;

            for rule_name in &stratum.rules {
                let sig = &adv.rule_signatures[rule_name];
                let existing = &derived_rules[rule_name];
                let mut added = BTreeSet::new();
                if let Some(clauses) = grouped.get(rule_name.as_str()) {
                    for rule in clauses {
                        let bindings = match eval_body_bounded(
                            store,
                            &tag_under,
                            &effective_types,
                            &derived_rules,
                            &rule.body,
                            EvalBudget {
                                scratch_bytes: scratch_budget_bytes.saturating_sub(scratch_bytes),
                                cancel,
                                deadline,
                            },
                        )? {
                            Ok(b) => b,
                            Err(abort) => {
                                return Ok(ReferenceEvalOutcome::Incomplete {
                                    reason: abort,
                                    rounds: total_rounds,
                                    staged_candidates,
                                    scratch_bytes,
                                });
                            }
                        };
                        for env in bindings {
                            if let Some(row) = project_rule_row(rule, sig, &env)
                                && !existing.contains(&row)
                            {
                                let row_bytes = estimate_row_bytes(&row);
                                if added.insert(row) {
                                    new_in_round += 1;
                                    staged_candidates += 1;
                                    scratch_bytes = scratch_bytes.saturating_add(row_bytes);
                                    if staged_candidates > limits.candidates {
                                        return Ok(ReferenceEvalOutcome::Incomplete {
                                            reason: ReferenceAbort::LimitReached(
                                                Limit::StagedCandidates,
                                            ),
                                            rounds: total_rounds,
                                            staged_candidates,
                                            scratch_bytes,
                                        });
                                    }
                                    if scratch_bytes > scratch_budget_bytes {
                                        return Ok(ReferenceEvalOutcome::Incomplete {
                                            reason: ReferenceAbort::LimitReached(
                                                Limit::ScratchSpace,
                                            ),
                                            rounds: total_rounds,
                                            staged_candidates,
                                            scratch_bytes,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                if !added.is_empty() {
                    round_additions.insert(rule_name.clone(), added);
                }
            }

            if new_in_round == 0 {
                break;
            }
            for (name, added) in round_additions {
                if let Some(target) = derived_rules.get_mut(&name) {
                    target.extend(added);
                }
            }
        }
    }

    // Evaluate final query body against completed strata.
    let bindings = match eval_body_bounded(
        store,
        &tag_under,
        &effective_types,
        &derived_rules,
        &adv.query.body,
        EvalBudget {
            scratch_bytes: scratch_budget_bytes.saturating_sub(scratch_bytes),
            cancel,
            deadline,
        },
    )? {
        Ok(b) => b,
        Err(abort) => {
            return Ok(ReferenceEvalOutcome::Incomplete {
                reason: abort,
                rounds: total_rounds,
                staged_candidates,
                scratch_bytes,
            });
        }
    };

    let sorted = match project_and_sort(
        &adv.query.columns,
        &adv.column_kinds,
        bindings,
        cancel,
        deadline,
    ) {
        Ok(sorted) => sorted,
        Err(reason) => {
            return Ok(ReferenceEvalOutcome::Incomplete {
                reason,
                rounds: total_rounds,
                staged_candidates,
                scratch_bytes,
            });
        }
    };

    // Projection and sorting can also outlive the deadline; check once more
    // before reporting Complete.
    if let Some(reason) = check_budget(cancel, deadline) {
        return Ok(ReferenceEvalOutcome::Incomplete {
            reason,
            rounds: total_rounds,
            staged_candidates,
            scratch_bytes,
        });
    }

    Ok(slice_reference_rows(
        sorted,
        limits,
        offset,
        total_rounds,
        staged_candidates,
        scratch_bytes,
    ))
}

/// Projects the final bindings onto the query's columns and sorts the rows.
fn project_and_sort(
    columns: &[Term],
    kinds: &[ColumnKind],
    bindings: Vec<BTreeMap<String, Cell>>,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Result<Vec<Vec<Cell>>, ReferenceAbort> {
    const CHECK_EVERY: usize = 512;
    let mut results: BTreeSet<Vec<Cell>> = BTreeSet::new();
    for (index, env) in bindings.into_iter().enumerate() {
        if index % CHECK_EVERY == 0
            && let Some(reason) = check_budget(cancel, deadline)
        {
            return Err(reason);
        }
        let mut row = Vec::with_capacity(columns.len());
        for (col, &expected_kind) in columns.iter().zip(kinds.iter()) {
            if let Term::Variable(v) = col
                && let Some(cell) = env.get(v)
                && let Some(coerced) = coerce_cell(cell, expected_kind)
            {
                row.push(coerced);
            }
        }
        if row.len() == columns.len() {
            results.insert(row);
        }
    }

    // Work out each row's sort key once, checking the budget as we go, so the
    // sort itself only compares keys that are already built.
    let mut keyed: Vec<(Vec<String>, Vec<Cell>)> = Vec::with_capacity(results.len());
    for (index, row) in results.into_iter().enumerate() {
        if index % CHECK_EVERY == 0
            && let Some(reason) = check_budget(cancel, deadline)
        {
            return Err(reason);
        }
        let key: Vec<String> = row.iter().map(canonical_cell_sort_key).collect();
        keyed.push((key, row));
    }
    let keyed = sort_keyed_rows(keyed, &mut || check_budget(cancel, deadline))?;
    let sorted: Vec<Vec<Cell>> = keyed.into_iter().map(|(_, row)| row).collect();
    Ok(sorted)
}

type KeyedRow = (Vec<String>, Vec<Cell>);

/// Rows sorted in one piece before the sort checks the budget again.
const SORT_CHUNK_ROWS: usize = 1024;

/// Rows moved during a merge between budget checks.
const SORT_CHECK_EVERY: usize = 512;

/// Sorts rows by key with a stable merge sort that calls `check` between
/// chunks and while merging, so a cancel or a passed deadline stops a long
/// sort instead of waiting for it to finish.
fn sort_keyed_rows(
    keyed: Vec<KeyedRow>,
    check: &mut dyn FnMut() -> Option<ReferenceAbort>,
) -> Result<Vec<KeyedRow>, ReferenceAbort> {
    if let Some(reason) = check() {
        return Err(reason);
    }
    let mut runs: Vec<Vec<KeyedRow>> = Vec::new();
    let mut rows = keyed.into_iter();
    loop {
        let mut run: Vec<KeyedRow> = rows.by_ref().take(SORT_CHUNK_ROWS).collect();
        if run.is_empty() {
            break;
        }
        run.sort_by(|a, b| a.0.cmp(&b.0));
        runs.push(run);
        if let Some(reason) = check() {
            return Err(reason);
        }
    }
    while runs.len() > 1 {
        let mut merged = Vec::with_capacity(runs.len().div_ceil(2));
        let mut pairs = runs.into_iter();
        while let Some(left) = pairs.next() {
            match pairs.next() {
                Some(right) => merged.push(merge_keyed_runs(left, right, check)?),
                None => merged.push(left),
            }
        }
        runs = merged;
    }
    if let Some(reason) = check() {
        return Err(reason);
    }
    Ok(runs.pop().unwrap_or_default())
}

/// Merges two sorted runs, taking from `left` on equal keys so the sort stays
/// stable.
fn merge_keyed_runs(
    left: Vec<KeyedRow>,
    right: Vec<KeyedRow>,
    check: &mut dyn FnMut() -> Option<ReferenceAbort>,
) -> Result<Vec<KeyedRow>, ReferenceAbort> {
    let mut out = Vec::with_capacity(left.len() + right.len());
    let mut left = left.into_iter().peekable();
    let mut right = right.into_iter().peekable();
    loop {
        let take_left = match (left.peek(), right.peek()) {
            (Some(l), Some(r)) => l.0 <= r.0,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        out.extend(if take_left { left.next() } else { right.next() });
        if out.len().is_multiple_of(SORT_CHECK_EVERY)
            && let Some(reason) = check()
        {
            return Err(reason);
        }
    }
    Ok(out)
}

fn check_budget(cancel: &CancelHandle, deadline: Instant) -> Option<ReferenceAbort> {
    if cancel.is_cancelled() {
        return Some(ReferenceAbort::Cancelled);
    }
    if Instant::now() >= deadline {
        return Some(ReferenceAbort::LimitReached(Limit::WallTime));
    }
    None
}

fn project_rule_row(
    rule: &Rule,
    sig: &[ColumnKind],
    env: &BTreeMap<String, Cell>,
) -> Option<Vec<Cell>> {
    let mut row = Vec::with_capacity(rule.parameters.len());
    for (param, &expected) in rule.parameters.iter().zip(sig.iter()) {
        let cell = env.get(param)?;
        row.push(coerce_cell(cell, expected)?);
    }
    Some(row)
}

fn coerce_cell(cell: &Cell, expected: ColumnKind) -> Option<Cell> {
    match (cell, expected) {
        (Cell::Parent(Parent::Item(id)), ColumnKind::Item) => Some(Cell::Item(*id)),
        (Cell::Parent(Parent::Root), ColumnKind::Item) => None,
        (Cell::Item(id), ColumnKind::Parent) => Some(Cell::Parent(Parent::Item(*id))),
        _ => Some(cell.clone()),
    }
}

fn is_live(store: &ReferenceStore, id: NodeId) -> bool {
    store
        .items
        .iter()
        .any(|i| i.id == id && matches!(i.status, ItemStatus::Live | ItemStatus::Unfiled))
}

fn compute_tag_under(
    store: &ReferenceStore,
    scratch_bytes: &mut usize,
    scratch_budget_bytes: usize,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Result<BTreeSet<(NodeId, NodeId)>, ReferenceAbort> {
    let mut steps = 0usize;
    let mut all_tags = BTreeSet::new();
    for &(_, t) in &store.tags {
        closure_step(&mut steps, cancel, deadline)?;
        all_tags.insert(t);
    }
    let mut adj: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for &(child, parent) in &store.tag_parents {
        closure_step(&mut steps, cancel, deadline)?;
        all_tags.insert(child);
        all_tags.insert(parent);
        adj.entry(child).or_default().push(parent);
    }

    let mut pairs = BTreeSet::new();
    for start in all_tags {
        let mut visited = BTreeSet::new();
        let mut queue = std::collections::VecDeque::new();
        visited.insert(start);
        queue.push_back(start);
        while let Some(curr) = queue.pop_front() {
            closure_step(&mut steps, cancel, deadline)?;
            if pairs.insert((start, curr)) {
                charge_closure_pair(scratch_bytes, TAG_CLOSURE_PAIR_BYTES, scratch_budget_bytes)?;
            }
            if let Some(parents) = adj.get(&curr) {
                for &p in parents {
                    closure_step(&mut steps, cancel, deadline)?;
                    if visited.insert(p) {
                        queue.push_back(p);
                    }
                }
            }
        }
    }
    Ok(pairs)
}

fn compute_effective_types(
    store: &ReferenceStore,
    scratch_bytes: &mut usize,
    scratch_budget_bytes: usize,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Result<BTreeSet<(NodeId, TypeId)>, ReferenceAbort> {
    let mut steps = 0usize;
    let mut adj: BTreeMap<TypeId, Vec<TypeId>> = BTreeMap::new();
    for &(child, parent) in &store.type_extends {
        closure_step(&mut steps, cancel, deadline)?;
        adj.entry(child).or_default().push(parent);
    }

    let mut pairs = BTreeSet::new();
    for &(item, ty) in &store.direct_types {
        closure_step(&mut steps, cancel, deadline)?;
        if !is_live(store, item) {
            continue;
        }
        let mut visited = BTreeSet::new();
        let mut queue = std::collections::VecDeque::new();
        visited.insert(ty);
        queue.push_back(ty);
        while let Some(curr) = queue.pop_front() {
            closure_step(&mut steps, cancel, deadline)?;
            if pairs.insert((item, curr)) {
                charge_closure_pair(scratch_bytes, TYPE_CLOSURE_PAIR_BYTES, scratch_budget_bytes)?;
            }
            if let Some(parents) = adj.get(&curr) {
                for &p in parents {
                    closure_step(&mut steps, cancel, deadline)?;
                    if visited.insert(p) {
                        queue.push_back(p);
                    }
                }
            }
        }
    }
    Ok(pairs)
}

struct EvalBudget<'a> {
    scratch_bytes: usize,
    cancel: &'a CancelHandle,
    deadline: Instant,
}

fn eval_body_bounded(
    store: &ReferenceStore,
    tag_under: &BTreeSet<(NodeId, NodeId)>,
    effective_types: &BTreeSet<(NodeId, TypeId)>,
    derived_rules: &BTreeMap<String, BTreeSet<Vec<Cell>>>,
    body: &[Clause],
    budget: EvalBudget<'_>,
) -> Result<Result<Vec<BTreeMap<String, Cell>>, ReferenceAbort>, SqlCompileError> {
    let EvalBudget {
        scratch_bytes: scratch_budget_bytes,
        cancel,
        deadline,
    } = budget;
    let mut envs = vec![BTreeMap::new()];
    let mut ops = 0usize;

    for clause in body {
        if let Clause::Positive(atom) = clause {
            // The source tuples are charged before the join keeps them, and
            // every binding the join retains is charged on top, so neither a
            // large relation nor a cross join can grow without bound before
            // the projected rows are charged.
            let (tuples, tuple_bytes) = match bounded_relation_tuples(
                store,
                tag_under,
                effective_types,
                derived_rules,
                atom,
                EvalBudget {
                    scratch_bytes: scratch_budget_bytes,
                    cancel,
                    deadline,
                },
            )? {
                Ok(found) => found,
                Err(abort) => return Ok(Err(abort)),
            };
            let mut next = Vec::new();
            let mut held_bytes = tuple_bytes;
            for env in envs {
                for tuple in &tuples {
                    ops += 1;
                    if ops.is_multiple_of(512)
                        && let Some(abort) = check_budget(cancel, deadline)
                    {
                        return Ok(Err(abort));
                    }
                    if let Some(extended) = unify_atom(&env, &atom.terms, tuple) {
                        held_bytes = held_bytes.saturating_add(estimate_binding_bytes(&extended));
                        if held_bytes > scratch_budget_bytes {
                            return Ok(Err(ReferenceAbort::LimitReached(Limit::ScratchSpace)));
                        }
                        next.push(extended);
                    }
                }
            }
            envs = next;
        }
    }

    for clause in body {
        if let Clause::Negative(atom) = clause {
            if let Some(abort) = check_budget(cancel, deadline) {
                return Ok(Err(abort));
            }
            let (tuples, _) = match bounded_relation_tuples(
                store,
                tag_under,
                effective_types,
                derived_rules,
                atom,
                EvalBudget {
                    scratch_bytes: scratch_budget_bytes,
                    cancel,
                    deadline,
                },
            )? {
                Ok(found) => found,
                Err(abort) => return Ok(Err(abort)),
            };
            // Check the budget inside the scan too: one anti-join can run
            // well past the deadline on its own.
            let mut kept = Vec::with_capacity(envs.len());
            for env in envs {
                let mut matched = false;
                for tuple in &tuples {
                    ops += 1;
                    if ops.is_multiple_of(512)
                        && let Some(abort) = check_budget(cancel, deadline)
                    {
                        return Ok(Err(abort));
                    }
                    if unify_atom(&env, &atom.terms, tuple).is_some() {
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    kept.push(env);
                }
            }
            envs = kept;
        }
    }

    for clause in body {
        if let Clause::Compare {
            left,
            operator,
            right,
        } = clause
        {
            let mut kept = Vec::with_capacity(envs.len());
            for env in envs {
                ops += 1;
                if ops.is_multiple_of(512)
                    && let Some(abort) = check_budget(cancel, deadline)
                {
                    return Ok(Err(abort));
                }
                let keep = match (resolve_term(left, &env), resolve_term(right, &env)) {
                    (Some(lv), Some(rv)) => eval_cell_comparison(lv, *operator, rv),
                    _ => false,
                };
                if keep {
                    kept.push(env);
                }
            }
            envs = kept;
        }
    }

    if let Some(abort) = check_budget(cancel, deadline) {
        return Ok(Err(abort));
    }
    Ok(Ok(envs))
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

/// Why building a source relation stopped.
enum TupleError {
    Compile(SqlCompileError),
    Abort(ReferenceAbort),
}

impl From<SqlCompileError> for TupleError {
    fn from(error: SqlCompileError) -> Self {
        TupleError::Compile(error)
    }
}

/// Rough size of one source tuple: the vector, a fixed charge per cell and
/// each cell's variable-size payload.
fn estimate_tuple_bytes(tuple: &[Cell]) -> usize {
    let payload = tuple.iter().fold(0usize, |total, cell| {
        total.saturating_add(estimate_cell_payload_bytes(cell))
    });
    tuple_bytes(tuple.len(), payload)
}

/// The charge [`estimate_tuple_bytes`] gives a tuple of `cells` cells whose
/// variable-size payloads add up to `payload` bytes.
fn tuple_bytes(cells: usize, payload: usize) -> usize {
    24usize
        .saturating_add(cells.saturating_mul(48))
        .saturating_add(payload)
}

/// Collects a source relation for one atom, charging each tuple against the
/// scratch budget before keeping it and checking cancel and the deadline as
/// it scans.
struct TupleSink<'a> {
    rows: Vec<Vec<Cell>>,
    bytes: usize,
    budget: usize,
    steps: usize,
    cancel: &'a CancelHandle,
    deadline: Instant,
}

impl<'a> TupleSink<'a> {
    fn new(budget: usize, cancel: &'a CancelHandle, deadline: Instant) -> Self {
        TupleSink {
            rows: Vec::new(),
            bytes: 0,
            budget,
            steps: 0,
            cancel,
            deadline,
        }
    }

    fn tick(&mut self) -> Result<(), TupleError> {
        self.steps += 1;
        if self.steps.is_multiple_of(CLOSURE_CHECK_EVERY)
            && let Some(abort) = check_budget(self.cancel, self.deadline)
        {
            return Err(TupleError::Abort(abort));
        }
        Ok(())
    }

    fn push(&mut self, tuple: Vec<Cell>) -> Result<(), TupleError> {
        let bytes = estimate_tuple_bytes(&tuple);
        self.push_sized(bytes, || tuple)
    }

    /// Charges `bytes` for a tuple and builds it only once the charge fits
    /// the budget, so a cell larger than the budget is never copied.
    fn push_sized(
        &mut self,
        bytes: usize,
        build: impl FnOnce() -> Vec<Cell>,
    ) -> Result<(), TupleError> {
        self.tick()?;
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > self.budget {
            return Err(TupleError::Abort(ReferenceAbort::LimitReached(
                Limit::ScratchSpace,
            )));
        }
        self.rows.push(build());
        Ok(())
    }
}

/// Builds the source relation for `atom` within `budget` scratch bytes.
/// Returns the tuples and the bytes charged for them.
#[allow(clippy::type_complexity)]
fn bounded_relation_tuples(
    store: &ReferenceStore,
    tag_under: &BTreeSet<(NodeId, NodeId)>,
    effective_types: &BTreeSet<(NodeId, TypeId)>,
    derived_rules: &BTreeMap<String, BTreeSet<Vec<Cell>>>,
    atom: &Atom,
    budget: EvalBudget<'_>,
) -> Result<Result<(Vec<Vec<Cell>>, usize), ReferenceAbort>, SqlCompileError> {
    let mut sink = TupleSink::new(budget.scratch_bytes, budget.cancel, budget.deadline);
    match relation_tuples(
        store,
        tag_under,
        effective_types,
        derived_rules,
        atom,
        &mut sink,
    ) {
        Ok(()) => Ok(Ok((sink.rows, sink.bytes))),
        Err(TupleError::Abort(abort)) => Ok(Err(abort)),
        Err(TupleError::Compile(error)) => Err(error),
    }
}

fn relation_tuples(
    store: &ReferenceStore,
    tag_under: &BTreeSet<(NodeId, NodeId)>,
    effective_types: &BTreeSet<(NodeId, TypeId)>,
    derived_rules: &BTreeMap<String, BTreeSet<Vec<Cell>>>,
    atom: &Atom,
    rows: &mut TupleSink<'_>,
) -> Result<(), TupleError> {
    match &atom.relation {
        Relation::Item => {
            for item in &store.items {
                if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled) {
                    rows.push(vec![Cell::Item(item.id)])?;
                }
            }
        }
        Relation::Text => {
            if let Some(Term::Literal(Cell::Value(Value::Text(phrase)))) = atom.terms.get(1) {
                if literal_phrase(phrase)?.is_none() {
                    return Ok(());
                }
                let needle = tokenize_fts(phrase);
                if needle.is_empty() {
                    return Ok(());
                }
                for item in &store.items {
                    rows.tick()?;
                    if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled)
                        && count_phrase_matches(&tokenize_fts(&item.body), &needle) > 0
                    {
                        rows.push_sized(tuple_bytes(2, phrase.len()), || {
                            vec![
                                Cell::Item(item.id),
                                Cell::Value(Value::Text(phrase.clone())),
                            ]
                        })?;
                    }
                }
            } else {
                for item in &store.items {
                    if matches!(item.status, ItemStatus::Live | ItemStatus::Unfiled) {
                        rows.push_sized(tuple_bytes(2, item.body.len()), || {
                            vec![
                                Cell::Item(item.id),
                                Cell::Value(Value::Text(item.body.clone())),
                            ]
                        })?;
                    }
                }
            }
        }
        Relation::Tag => {
            for &(item, tag) in &store.tags {
                if is_live(store, item) {
                    rows.push(vec![Cell::Item(item), Cell::Item(tag)])?;
                }
            }
        }
        Relation::TagUnder => {
            for &(tag, anc) in tag_under {
                rows.push(vec![Cell::Item(tag), Cell::Item(anc)])?;
            }
        }
        Relation::DirectType => {
            for &(item, ty) in &store.direct_types {
                if is_live(store, item) {
                    rows.push(vec![Cell::Item(item), Cell::Type(ty)])?;
                }
            }
        }
        Relation::Type => {
            for &(item, ty) in effective_types {
                rows.push(vec![Cell::Item(item), Cell::Type(ty)])?;
            }
        }
        Relation::Extends => {
            for &(child, parent) in &store.type_extends {
                rows.push(vec![Cell::Type(child), Cell::Type(parent)])?;
            }
        }
        Relation::Value => {
            for (item, field, val) in &store.values {
                if is_live(store, *item) {
                    rows.push_sized(tuple_bytes(3, estimate_value_payload_bytes(val)), || {
                        vec![
                            Cell::Item(*item),
                            Cell::Field(*field),
                            Cell::Value(val.clone()),
                        ]
                    })?;
                }
            }
        }
        Relation::Edge => {
            for e in &store.edges {
                if is_live(store, e.from) && is_live(store, e.to) {
                    rows.push(vec![
                        Cell::Edge(e.id),
                        Cell::Item(e.from),
                        Cell::EdgeKind(e.kind),
                        Cell::Item(e.to),
                    ])?;
                }
            }
        }
        Relation::Placed => {
            for pl in &store.placements {
                if is_live(store, pl.child) {
                    rows.push(vec![
                        Cell::Placement(pl.id),
                        Cell::Parent(pl.parent),
                        Cell::Item(pl.child),
                    ])?;
                }
            }
        }
        Relation::Source => {
            for &(item, edition) in &store.sources {
                if is_live(store, item) {
                    rows.push(vec![Cell::Item(item), Cell::Edition(edition)])?;
                }
            }
        }
        Relation::Incomplete => {
            for &item in &store.incomplete {
                if is_live(store, item) {
                    rows.push(vec![Cell::Item(item)])?;
                }
            }
        }
        Relation::Conflict => {
            for &(item, field, kind) in &store.conflicts {
                rows.push(vec![
                    Cell::Item(item),
                    Cell::Field(field),
                    Cell::Diagnostic(kind),
                ])?;
            }
        }
        Relation::Alternative => {
            for alt in &store.alternatives {
                rows.push_sized(
                    tuple_bytes(4, estimate_value_payload_bytes(&alt.value)),
                    || {
                        vec![
                            Cell::Item(alt.item),
                            Cell::Field(alt.field),
                            Cell::Value(alt.value.clone()),
                            Cell::Operation(alt.operation),
                        ]
                    },
                )?;
            }
        }
        Relation::Unresolved => {
            for &(edge, target, reason) in &store.unresolved {
                rows.push(vec![
                    Cell::Edge(edge),
                    Cell::Item(target),
                    Cell::Unavailable(reason),
                ])?;
            }
        }
        Relation::Rule(name) => {
            if let Some(tuples) = derived_rules.get(name) {
                for tuple in tuples {
                    rows.push_sized(estimate_tuple_bytes(tuple), || tuple.clone())?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod projection_budget_tests {
    use super::*;

    fn bindings(count: u64) -> Vec<BTreeMap<String, Cell>> {
        (0..count)
            .map(|clock| {
                BTreeMap::from([(
                    "x".to_string(),
                    Cell::Item(NodeId::Note(OpId { clock, device: 1 })),
                )])
            })
            .collect()
    }

    /// 4906663267: projection and sorting of the final bindings ran with no
    /// deadline or cancel check, so a large result held a cancelled or
    /// timed-out run until both had finished. They now stop on their own.
    #[test]
    fn projection_and_sorting_stop_when_the_run_is_cancelled() {
        let cancel = CancelHandle::default();
        cancel.cancel();
        let far = Instant::now() + std::time::Duration::from_secs(3600);
        let outcome = project_and_sort(
            &[Term::Variable("x".into())],
            &[ColumnKind::Item],
            bindings(5_000),
            &cancel,
            far,
        );
        assert_eq!(outcome, Err(ReferenceAbort::Cancelled));
    }

    #[test]
    fn projection_and_sorting_stop_when_the_deadline_has_passed() {
        let outcome = project_and_sort(
            &[Term::Variable("x".into())],
            &[ColumnKind::Item],
            bindings(5_000),
            &CancelHandle::default(),
            Instant::now(),
        );
        assert_eq!(outcome, Err(ReferenceAbort::LimitReached(Limit::WallTime)));
    }

    fn keyed_rows(count: usize) -> Vec<KeyedRow> {
        // Keys in reverse order, so the sort has real work to do.
        (0..count)
            .rev()
            .map(|n| {
                (
                    vec![format!("{n:08}")],
                    vec![Cell::Item(NodeId::Note(OpId {
                        clock: n as u64,
                        device: 1,
                    }))],
                )
            })
            .collect()
    }

    /// 4906663267: the final sort checked cancel and the deadline only before
    /// and after sorting, so a cancel during a long sort waited for it to end.
    /// A cancel that arrives after the sort has started must stop it.
    #[test]
    fn a_cancel_during_the_final_sort_stops_it() {
        let mut calls = 0usize;
        let outcome = sort_keyed_rows(keyed_rows(50_000), &mut || {
            calls += 1;
            // The first check runs before sorting starts. A sort that only
            // checks again once it has finished never makes a third check.
            (calls >= 3).then_some(ReferenceAbort::Cancelled)
        });
        assert_eq!(
            outcome.err(),
            Some(ReferenceAbort::Cancelled),
            "the sort never checked for a cancel while it ran"
        );
    }

    /// The sort checks the budget many times while it runs, not only at the
    /// ends, and still returns every row in key order.
    #[test]
    fn the_final_sort_checks_the_budget_while_it_runs() {
        let mut calls = 0usize;
        let sorted = sort_keyed_rows(keyed_rows(50_000), &mut || {
            calls += 1;
            None
        })
        .expect("not cancelled");
        assert!(
            calls > 4,
            "only {calls} budget checks during a 50,000-row sort"
        );
        assert_eq!(sorted.len(), 50_000);
        assert!(sorted.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    }

    #[test]
    fn projection_and_sorting_keep_rows_in_sort_key_order() {
        let far = Instant::now() + std::time::Duration::from_secs(3600);
        let rows = project_and_sort(
            &[Term::Variable("x".into())],
            &[ColumnKind::Item],
            bindings(2_000),
            &CancelHandle::default(),
            far,
        )
        .expect("not cancelled");
        assert_eq!(rows.len(), 2_000);
        let keys: Vec<Vec<String>> = rows
            .iter()
            .map(|row| row.iter().map(canonical_cell_sort_key).collect())
            .collect();
        assert!(keys.windows(2).all(|pair| pair[0] <= pair[1]));
    }
}
