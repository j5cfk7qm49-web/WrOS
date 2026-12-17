//! Static validation, type checking, range-restriction safety, and
//! stratification analysis for Brain queries.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::fields::{Value, ValueKind};
use crate::graph::query::parser::{builtin_relation, relation_name};
use crate::graph::query::{
    Atom, Cell, Clause, Comparison, Limits, QUERY_VERSION, Query, QueryDefinition, QueryError,
    QueryProblem, Relation, Rule, SavedDefinition, Term,
};
use crate::schema::SavedQuery;

/// Maximum trimmed byte length for text search queries (matches legacy `search::literal_phrase`).
pub const MAX_TEXT_QUERY_BYTES: usize = 1024;

/// Static domain type of a query variable or projected column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColumnKind {
    Item,
    Parent,
    Placement,
    Edge,
    EdgeKind,
    Type,
    Field,
    Value,
    Operation,
    Edition,
    Diagnostic,
    Unavailable,
}

impl ColumnKind {
    pub fn of_cell(cell: &Cell) -> Self {
        match cell {
            Cell::Item(_) => Self::Item,
            Cell::Parent(_) => Self::Parent,
            Cell::Placement(_) => Self::Placement,
            Cell::Edge(_) => Self::Edge,
            Cell::EdgeKind(_) => Self::EdgeKind,
            Cell::Type(_) => Self::Type,
            Cell::Field(_) => Self::Field,
            Cell::Value(_) => Self::Value,
            Cell::Operation(_) => Self::Operation,
            Cell::Edition(_) => Self::Edition,
            Cell::Diagnostic(_) => Self::Diagnostic,
            Cell::Unavailable(_) => Self::Unavailable,
        }
    }

    pub fn compatible(self, other: Self) -> bool {
        self == other
            || matches!(
                (self, other),
                (Self::Item, Self::Parent) | (Self::Parent, Self::Item)
            )
    }

    fn unify(self, other: Self) -> Option<Self> {
        if self == other {
            Some(self)
        } else if matches!(
            (self, other),
            (Self::Item, Self::Parent) | (Self::Parent, Self::Item)
        ) {
            Some(Self::Item)
        } else {
            None
        }
    }
}

/// Execution strategy determined by stratification and recursion analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionKind {
    /// Non-recursive query (including acyclic union rules); compiles directly
    /// to simple parameterized SQL in Session 8.
    Simple,
    /// Contains at least one linear self-recursive rule stratum.
    LinearRecursive,
    /// Contains mutually recursive or multi-call recursive rule strata;
    /// requires Session 9's fixed-point runner.
    GeneralRecursive,
}

/// One strongly connected component in the rule dependency graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stratum {
    pub rules: Vec<String>,
    pub recursive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedLegacyQuery {
    pub query: SavedQuery,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedAdvancedQuery {
    pub query: Query,
    pub column_kinds: Vec<ColumnKind>,
    pub rule_signatures: BTreeMap<String, Vec<ColumnKind>>,
    pub strata: Vec<Stratum>,
    pub execution: ExecutionKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckedQuery {
    Legacy(CheckedLegacyQuery),
    Advanced(CheckedAdvancedQuery),
}

impl CheckedQuery {
    pub fn is_recursive(&self) -> bool {
        matches!(
            self,
            Self::Advanced(adv) if adv.execution != ExecutionKind::Simple
        )
    }

    pub fn column_kinds(&self) -> Vec<ColumnKind> {
        match self {
            Self::Legacy(_) => vec![ColumnKind::Item],
            Self::Advanced(adv) => adv.column_kinds.clone(),
        }
    }
}

/// Validate a versioned [`SavedDefinition`] against `limits`.
pub fn check_definition(
    saved: &SavedDefinition,
    limits: Limits,
) -> Result<CheckedQuery, QueryError> {
    if saved.version != QUERY_VERSION {
        return Err(QueryError::UnsupportedVersion(saved.version));
    }

    match &saved.definition {
        QueryDefinition::Legacy(legacy) => check_legacy(legacy),
        QueryDefinition::Advanced(query) => check_advanced(query, limits),
    }
}

fn check_legacy(query: &SavedQuery) -> Result<CheckedQuery, QueryError> {
    if let SavedQuery::Text(text) = query
        && text.trim().len() > MAX_TEXT_QUERY_BYTES
    {
        return Err(QueryError::Invalid(vec![QueryProblem {
            message: format!(
                "Search text is {} bytes, exceeding the {MAX_TEXT_QUERY_BYTES} byte limit",
                text.trim().len()
            ),
            span: None,
        }]));
    }
    Ok(CheckedQuery::Legacy(CheckedLegacyQuery {
        query: query.clone(),
    }))
}

fn check_advanced(query: &Query, limits: Limits) -> Result<CheckedQuery, QueryError> {
    let mut problems = Vec::new();

    // 1. Structural budgets
    if query.rules.len() > limits.rules {
        problems.push(QueryProblem {
            message: format!(
                "Query defines {} rules, exceeding the {} rule limit",
                query.rules.len(),
                limits.rules
            ),
            span: None,
        });
    }
    let total_clauses: usize =
        query.body.len() + query.rules.iter().map(|r| r.body.len()).sum::<usize>();
    if total_clauses > limits.clauses {
        problems.push(QueryProblem {
            message: format!(
                "Query has {total_clauses} clauses, exceeding the {} clause limit",
                limits.clauses
            ),
            span: None,
        });
    }

    if query.columns.is_empty() {
        problems.push(QueryProblem {
            message: "Query must return at least one variable".to_string(),
            span: None,
        });
    }
    for col in &query.columns {
        if !matches!(col, Term::Variable(_)) {
            problems.push(QueryProblem {
                message: "Query `return (...)` columns must be variables".to_string(),
                span: None,
            });
        }
    }
    if query.body.is_empty() {
        problems.push(QueryProblem {
            message: "Query `where` body must contain at least one clause".to_string(),
            span: None,
        });
    }

    // 2. Collect rule arities and validate rule heads
    let mut rule_arities: BTreeMap<String, usize> = BTreeMap::new();
    let mut grouped_rules: BTreeMap<String, Vec<&Rule>> = BTreeMap::new();
    for rule in &query.rules {
        if rule.name.is_empty() {
            problems.push(QueryProblem {
                message: "Rule name cannot be empty".to_string(),
                span: None,
            });
            continue;
        }
        if builtin_relation(&rule.name).is_some() {
            problems.push(QueryProblem {
                message: format!("Rule `{}` cannot shadow a built-in relation", rule.name),
                span: None,
            });
            continue;
        }
        if rule.parameters.is_empty() {
            problems.push(QueryProblem {
                message: format!("Rule `{}` must take at least one parameter", rule.name),
                span: None,
            });
        }
        if rule.body.is_empty() {
            problems.push(QueryProblem {
                message: format!(
                    "Rule `{}` must have at least one clause in its body",
                    rule.name
                ),
                span: None,
            });
        }
        if let Some(&existing) = rule_arities.get(&rule.name) {
            if existing != rule.parameters.len() {
                problems.push(QueryProblem {
                    message: format!(
                        "Rule `{}` has inconsistent arity: expected {existing}, found {}",
                        rule.name,
                        rule.parameters.len()
                    ),
                    span: None,
                });
            }
        } else {
            rule_arities.insert(rule.name.clone(), rule.parameters.len());
        }
        grouped_rules
            .entry(rule.name.clone())
            .or_default()
            .push(rule);
    }

    // 3. Validate arities, text limits, and safety for all rule bodies and main query body
    for rule in &query.rules {
        check_scope_safety(
            &format!("rule `{}`", rule.name),
            &rule.parameters,
            &rule.body,
            &rule_arities,
            &mut problems,
        );
    }
    let query_cols: Vec<String> = query
        .columns
        .iter()
        .filter_map(|t| match t {
            Term::Variable(v) => Some(v.clone()),
            _ => None,
        })
        .collect();
    check_scope_safety(
        "query",
        &query_cols,
        &query.body,
        &rule_arities,
        &mut problems,
    );

    if !problems.is_empty() {
        return Err(QueryError::Invalid(problems));
    }

    // 4. Stratification & recursion check
    let (strata, execution) = stratify_rules(&grouped_rules, &mut problems);
    if !problems.is_empty() {
        return Err(QueryError::Invalid(problems));
    }

    // 5. Type inference across strata and main query
    let mut rule_signatures: BTreeMap<String, Vec<Option<ColumnKind>>> = rule_arities
        .iter()
        .map(|(name, &arity)| (name.clone(), vec![None; arity]))
        .collect();

    // Fixed-point type propagation for rule signatures (converges in <= total rule params + 1 rounds).
    let max_rounds = rule_arities.values().sum::<usize>().saturating_add(2);
    for _ in 0..max_rounds {
        let mut changed = false;
        for rule in &query.rules {
            let mut env: BTreeMap<String, ColumnKind> = BTreeMap::new();
            if let Some(sig) = rule_signatures.get(&rule.name) {
                for (param, kind) in rule.parameters.iter().zip(sig.iter()) {
                    if let Some(k) = kind {
                        env.insert(param.clone(), *k);
                    }
                }
            }
            infer_body_types(
                &format!("rule `{}`", rule.name),
                &rule.body,
                &rule_signatures,
                &mut env,
                &mut problems,
            );
            if let Some(sig) = rule_signatures.get_mut(&rule.name) {
                for (idx, param) in rule.parameters.iter().enumerate() {
                    if let Some(&inferred) = env.get(param) {
                        match sig[idx] {
                            None => {
                                sig[idx] = Some(inferred);
                                changed = true;
                            }
                            Some(prev) => {
                                if let Some(unified) = prev.unify(inferred) {
                                    if unified != prev {
                                        sig[idx] = Some(unified);
                                        changed = true;
                                    }
                                } else {
                                    problems.push(QueryProblem {
                                        message: format!(
                                            "Rule `{}` parameter {} (`?{param}`) has conflicting types {:?} and {:?}",
                                            rule.name,
                                            idx + 1,
                                            prev,
                                            inferred
                                        ),
                                        span: None,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        if !problems.is_empty() || !changed {
            break;
        }
    }

    let mut finalized_signatures = BTreeMap::new();
    for (name, sig) in &rule_signatures {
        let mut resolved = Vec::with_capacity(sig.len());
        for (idx, slot) in sig.iter().enumerate() {
            match slot {
                Some(kind) => resolved.push(*kind),
                None => {
                    problems.push(QueryProblem {
                        message: format!(
                            "Could not determine type for parameter {} of rule `{name}`",
                            idx + 1
                        ),
                        span: None,
                    });
                }
            }
        }
        finalized_signatures.insert(name.clone(), resolved);
    }

    let mut query_env: BTreeMap<String, ColumnKind> = BTreeMap::new();
    infer_body_types(
        "query",
        &query.body,
        &rule_signatures,
        &mut query_env,
        &mut problems,
    );

    let mut column_kinds = Vec::with_capacity(query.columns.len());
    for col in &query.columns {
        if let Term::Variable(name) = col {
            if let Some(&kind) = query_env.get(name) {
                column_kinds.push(kind);
            } else {
                problems.push(QueryProblem {
                    message: format!("Could not determine type of returned variable `?{name}`"),
                    span: None,
                });
            }
        }
    }

    if !problems.is_empty() {
        return Err(QueryError::Invalid(problems));
    }

    Ok(CheckedQuery::Advanced(CheckedAdvancedQuery {
        query: query.clone(),
        column_kinds,
        rule_signatures: finalized_signatures,
        strata,
        execution,
    }))
}

fn check_scope_safety(
    scope: &str,
    head_vars: &[String],
    body: &[Clause],
    rule_arities: &BTreeMap<String, usize>,
    problems: &mut Vec<QueryProblem>,
) {
    let mut bound_vars = BTreeSet::new();

    for clause in body {
        match clause {
            Clause::Positive(atom) => {
                check_atom_arity(scope, atom, rule_arities, problems);
                check_text_atom(scope, atom, problems);
                for term in &atom.terms {
                    if let Term::Variable(v) = term {
                        bound_vars.insert(v.clone());
                    }
                }
            }
            Clause::Negative(atom) => {
                check_atom_arity(scope, atom, rule_arities, problems);
                check_text_atom(scope, atom, problems);
            }
            Clause::Compare {
                left,
                operator,
                right,
            } => {
                if matches!(left, Term::Wildcard) || matches!(right, Term::Wildcard) {
                    problems.push(QueryProblem {
                        message: format!("Wildcard `_` is not allowed in comparisons in {scope}"),
                        span: None,
                    });
                }
                check_literal_comparison(scope, left, *operator, right, problems);
            }
        }
    }

    for var in head_vars {
        if !bound_vars.contains(var) {
            problems.push(QueryProblem {
                message: format!(
                    "Variable `?{var}` in {scope} head must be bound by a positive call"
                ),
                span: None,
            });
        }
    }

    for clause in body {
        match clause {
            Clause::Negative(atom) => {
                for term in &atom.terms {
                    if let Term::Variable(v) = term
                        && !bound_vars.contains(v)
                    {
                        problems.push(QueryProblem {
                            message: format!(
                                "Variable `?{v}` in negated call `{}` in {scope} must be bound by a positive call",
                                relation_name(&atom.relation)
                            ),
                            span: None,
                        });
                    }
                }
            }
            Clause::Compare { left, right, .. } => {
                for term in [left, right] {
                    if let Term::Variable(v) = term
                        && !bound_vars.contains(v)
                    {
                        problems.push(QueryProblem {
                            message: format!(
                                "Variable `?{v}` in comparison in {scope} must be bound by a positive call"
                            ),
                            span: None,
                        });
                    }
                }
            }
            Clause::Positive(_) => {}
        }
    }
}

fn check_atom_arity(
    scope: &str,
    atom: &Atom,
    rule_arities: &BTreeMap<String, usize>,
    problems: &mut Vec<QueryProblem>,
) {
    match &atom.relation {
        Relation::Rule(name) => match rule_arities.get(name) {
            Some(&expected) => {
                if atom.terms.len() != expected {
                    problems.push(QueryProblem {
                        message: format!(
                            "Rule `{name}` in {scope} expects {expected} arguments, got {}",
                            atom.terms.len()
                        ),
                        span: None,
                    });
                }
            }
            None => {
                problems.push(QueryProblem {
                    message: format!("Unknown relation or rule `{name}` in {scope}"),
                    span: None,
                });
            }
        },
        builtin => {
            let expected = builtin_signature(builtin).len();
            if atom.terms.len() != expected {
                problems.push(QueryProblem {
                    message: format!(
                        "Relation `{}` in {scope} expects {expected} arguments, got {}",
                        relation_name(builtin),
                        atom.terms.len()
                    ),
                    span: None,
                });
            }
        }
    }
}

fn check_text_atom(scope: &str, atom: &Atom, problems: &mut Vec<QueryProblem>) {
    if atom.relation == Relation::Text
        && let Some(Term::Literal(cell)) = atom.terms.get(1)
    {
        match cell {
            Cell::Value(Value::Text(s)) => {
                if s.trim().len() > MAX_TEXT_QUERY_BYTES {
                    problems.push(QueryProblem {
                        message: format!(
                            "Text search string in {scope} exceeds {MAX_TEXT_QUERY_BYTES} bytes"
                        ),
                        span: None,
                    });
                }
            }
            _ => {
                problems.push(QueryProblem {
                    message: format!("Second argument of `text` in {scope} must be a text string"),
                    span: None,
                });
            }
        }
    }
}

fn check_literal_comparison(
    scope: &str,
    left: &Term,
    operator: Comparison,
    right: &Term,
    problems: &mut Vec<QueryProblem>,
) {
    let (Term::Literal(l), Term::Literal(r)) = (left, right) else {
        return;
    };
    let lk = ColumnKind::of_cell(l);
    let rk = ColumnKind::of_cell(r);
    if !lk.compatible(rk) {
        problems.push(QueryProblem {
            message: format!("Cannot compare incompatible types {lk:?} and {rk:?} in {scope}"),
            span: None,
        });
        return;
    }
    if matches!(
        operator,
        Comparison::Lt | Comparison::Le | Comparison::Gt | Comparison::Ge
    ) && let (Cell::Value(lv), Cell::Value(rv)) = (l, r)
        && value_kind(lv) != value_kind(rv)
    {
        problems.push(QueryProblem {
            message: format!(
                "Cannot order values of different kinds ({:?} vs {:?}) in {scope}",
                value_kind(lv),
                value_kind(rv)
            ),
            span: None,
        });
    }
}

pub(crate) fn value_kind(v: &Value) -> ValueKind {
    match v {
        Value::Text(_) => ValueKind::Text,
        Value::Number(_) => ValueKind::Number,
        Value::Date(_) => ValueKind::Date,
        Value::Url(_) => ValueKind::Url,
        Value::Choice(_) => ValueKind::Choice,
        Value::Link(_) => ValueKind::Link,
        Value::FileHash(_) => ValueKind::FileHash,
    }
}

pub(crate) fn builtin_signature(relation: &Relation) -> &'static [ColumnKind] {
    use ColumnKind::*;
    match relation {
        Relation::Item | Relation::Incomplete => &[Item],
        Relation::Text => &[Item, Value],
        Relation::Tag | Relation::TagUnder => &[Item, Item],
        Relation::DirectType | Relation::Type => &[Item, Type],
        Relation::Extends => &[Type, Type],
        Relation::Value => &[Item, Field, Value],
        Relation::Edge => &[Edge, Item, EdgeKind, Item],
        Relation::Placed => &[Placement, Parent, Item],
        Relation::Source => &[Item, Edition],
        Relation::Conflict => &[Item, Field, Diagnostic],
        Relation::Alternative => &[Item, Field, Value, Operation],
        Relation::Unresolved => &[Edge, Item, Unavailable],
        Relation::Rule(_) => &[],
    }
}

fn infer_body_types(
    scope: &str,
    body: &[Clause],
    rule_signatures: &BTreeMap<String, Vec<Option<ColumnKind>>>,
    env: &mut BTreeMap<String, ColumnKind>,
    problems: &mut Vec<QueryProblem>,
) {
    for clause in body {
        if let Clause::Positive(atom) = clause {
            infer_atom_types(scope, atom, rule_signatures, env, problems);
        }
    }
    for clause in body {
        match clause {
            Clause::Positive(_) => {}
            Clause::Negative(atom) => {
                // Negation checks compatibility without binding or narrowing positive variables.
                let mut neg_env = env.clone();
                infer_atom_types(scope, atom, rule_signatures, &mut neg_env, problems);
            }
            Clause::Compare { left, right, .. } => {
                let lk = term_kind(left, env);
                let rk = term_kind(right, env);
                match (lk, rk) {
                    (Some(l), Some(r)) => {
                        if !l.compatible(r) {
                            problems.push(QueryProblem {
                                message: format!(
                                    "Incompatible comparison types {l:?} and {r:?} in {scope}"
                                ),
                                span: None,
                            });
                        }
                    }
                    (Some(k), None) => {
                        if let Term::Variable(v) = right {
                            env.insert(v.clone(), k);
                        }
                    }
                    (None, Some(k)) => {
                        if let Term::Variable(v) = left {
                            env.insert(v.clone(), k);
                        }
                    }
                    (None, None) => {}
                }
            }
        }
    }
}

fn term_kind(term: &Term, env: &BTreeMap<String, ColumnKind>) -> Option<ColumnKind> {
    match term {
        Term::Variable(v) => env.get(v).copied(),
        Term::Literal(c) => Some(ColumnKind::of_cell(c)),
        Term::Wildcard => None,
    }
}

fn infer_atom_types(
    scope: &str,
    atom: &Atom,
    rule_signatures: &BTreeMap<String, Vec<Option<ColumnKind>>>,
    env: &mut BTreeMap<String, ColumnKind>,
    problems: &mut Vec<QueryProblem>,
) {
    let expected: Vec<Option<ColumnKind>> = match &atom.relation {
        Relation::Rule(name) => rule_signatures.get(name).cloned().unwrap_or_default(),
        builtin => builtin_signature(builtin)
            .iter()
            .copied()
            .map(Some)
            .collect(),
    };

    for (idx, (term, expected_kind)) in atom.terms.iter().zip(expected.iter()).enumerate() {
        let Some(exp) = expected_kind else {
            continue;
        };
        match term {
            Term::Wildcard => {}
            Term::Literal(cell) => {
                let actual = ColumnKind::of_cell(cell);
                if !actual.compatible(*exp) {
                    problems.push(QueryProblem {
                        message: format!(
                            "Argument {} of `{}` in {scope} expects {exp:?}, got {actual:?}",
                            idx + 1,
                            relation_name(&atom.relation)
                        ),
                        span: None,
                    });
                }
            }
            Term::Variable(var) => {
                if let Some(&prev) = env.get(var) {
                    if let Some(unified) = prev.unify(*exp) {
                        env.insert(var.clone(), unified);
                    } else {
                        problems.push(QueryProblem {
                            message: format!(
                                "Variable `?{var}` in {scope} is used as both {prev:?} and {exp:?}"
                            ),
                            span: None,
                        });
                    }
                } else {
                    env.insert(var.clone(), *exp);
                }
            }
        }
    }
}

/// Tarjan's SCC over rule dependencies to detect unstratifiable negation and
/// classify recursion.
fn stratify_rules(
    grouped: &BTreeMap<String, Vec<&Rule>>,
    problems: &mut Vec<QueryProblem>,
) -> (Vec<Stratum>, ExecutionKind) {
    let names: Vec<String> = grouped.keys().cloned().collect();
    let name_to_idx: BTreeMap<&str, usize> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();

    // edges[u] = Vec<(v, is_negative)> meaning rule u depends on rule v
    let mut edges: Vec<Vec<(usize, bool)>> = vec![Vec::new(); names.len()];
    for (u, name) in names.iter().enumerate() {
        if let Some(clauses) = grouped.get(name) {
            for rule in clauses {
                for clause in &rule.body {
                    match clause {
                        Clause::Positive(Atom {
                            relation: Relation::Rule(dep),
                            ..
                        }) => {
                            if let Some(&v) = name_to_idx.get(dep.as_str()) {
                                edges[u].push((v, false));
                            }
                        }
                        Clause::Negative(Atom {
                            relation: Relation::Rule(dep),
                            ..
                        }) => {
                            if let Some(&v) = name_to_idx.get(dep.as_str()) {
                                edges[u].push((v, true));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // Tarjan's SCC produces components in reverse topological order (dependencies first!).
    let sccs = tarjan_scc(names.len(), &edges);
    let mut strata = Vec::with_capacity(sccs.len());
    let mut has_linear = false;
    let mut has_general = false;

    for scc in sccs {
        let members: BTreeSet<usize> = scc.iter().copied().collect();
        let mut recursive = scc.len() > 1;
        let mut has_negative_cycle = false;

        for &u in &scc {
            for &(v, is_neg) in &edges[u] {
                if members.contains(&v) {
                    recursive = true;
                    if is_neg {
                        has_negative_cycle = true;
                    }
                }
            }
        }

        let rule_names: Vec<String> = scc.iter().map(|&idx| names[idx].clone()).collect();
        if has_negative_cycle {
            problems.push(QueryProblem {
                message: format!(
                    "Unstratifiable negation across recursive rule group: {}",
                    rule_names.join(", ")
                ),
                span: None,
            });
        } else if recursive {
            if scc.len() > 1 {
                has_general = true;
            } else {
                // Single-rule recursion: check if any clause has >1 recursive call
                let rule_name = &rule_names[0];
                let multi_call = grouped.get(rule_name).is_some_and(|clauses| {
                    clauses.iter().any(|r| {
                        r.body
                            .iter()
                            .filter(|c| {
                                matches!(
                                    c,
                                    Clause::Positive(Atom {
                                        relation: Relation::Rule(dep),
                                        ..
                                    }) if dep == rule_name
                                )
                            })
                            .count()
                            > 1
                    })
                });
                if multi_call {
                    has_general = true;
                } else {
                    has_linear = true;
                }
            }
        }

        strata.push(Stratum {
            rules: rule_names,
            recursive,
        });
    }

    let execution = if has_general {
        ExecutionKind::GeneralRecursive
    } else if has_linear {
        ExecutionKind::LinearRecursive
    } else {
        ExecutionKind::Simple
    };

    (strata, execution)
}

fn tarjan_scc(n: usize, edges: &[Vec<(usize, bool)>]) -> Vec<Vec<usize>> {
    struct State<'a> {
        edges: &'a [Vec<(usize, bool)>],
        index: usize,
        indices: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        sccs: Vec<Vec<usize>>,
    }

    fn strongconnect(v: usize, st: &mut State<'_>) {
        st.indices[v] = Some(st.index);
        st.lowlink[v] = st.index;
        st.index += 1;
        st.stack.push(v);
        st.on_stack[v] = true;

        for &(w, _) in &st.edges[v] {
            if st.indices[w].is_none() {
                strongconnect(w, st);
                st.lowlink[v] = st.lowlink[v].min(st.lowlink[w]);
            } else if st.on_stack[w]
                && let Some(w_idx) = st.indices[w]
            {
                st.lowlink[v] = st.lowlink[v].min(w_idx);
            }
        }

        if st.indices[v] == Some(st.lowlink[v]) {
            let mut scc = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack[w] = false;
                scc.push(w);
                if w == v {
                    break;
                }
            }
            scc.sort_unstable();
            st.sccs.push(scc);
        }
    }

    let mut st = State {
        edges,
        index: 0,
        indices: vec![None; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        sccs: Vec::new(),
    };
    for v in 0..n {
        if st.indices[v].is_none() {
            strongconnect(v, &mut st);
        }
    }
    st.sccs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::query::parser::parse_query;

    #[test]
    fn rc36_cr250_041() {
        let query = parse_query(
            "return (?p) where placed(_, ?p, _), not item(?p).",
            Limits::default(),
        )
        .expect("parse");
        let checked = match check_advanced(&query, Limits::default()).expect("validate") {
            CheckedQuery::Advanced(q) => q,
            CheckedQuery::Legacy(_) => panic!("expected advanced query"),
        };
        assert_eq!(checked.column_kinds, vec![ColumnKind::Parent]);

        let pos = parse_query(
            "return (?p) where placed(_, ?p, _), item(?p).",
            Limits::default(),
        )
        .expect("parse positive");
        let pos_checked = match check_advanced(&pos, Limits::default()).expect("validate positive")
        {
            CheckedQuery::Advanced(q) => q,
            CheckedQuery::Legacy(_) => panic!("expected advanced query"),
        };
        assert_eq!(pos_checked.column_kinds, vec![ColumnKind::Item]);
    }

    #[test]
    fn rc36_cr250_042() {
        let query = parse_query(
            "return (?i) where ?i = ?v, item(?i), text(_, ?v).",
            Limits::default(),
        )
        .expect("parse");
        let err = check_advanced(&query, Limits::default())
            .expect_err("comparison between Item and Value must fail regardless of clause order");
        match err {
            QueryError::Invalid(problems) => {
                assert!(
                    problems
                        .iter()
                        .any(|p| p.message.contains("Incompatible comparison types")),
                    "unexpected problems: {problems:?}"
                );
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
    }
}
