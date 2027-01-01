#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDate;
use grimoire_brain::graph::edges::{EdgeId, EdgeKind, UnavailableEndpoint};
use grimoire_brain::graph::fields::{DiagnosticKind, FiniteNumber, Value};
use grimoire_brain::graph::items::{ItemStatus, Parent, PlacementId};
use grimoire_brain::graph::projection::{
    Cursor, IndexStatus, ProjectionError, ReadScope, ReadStamp, Revision,
};
use grimoire_brain::graph::query::check::{CheckedAdvancedQuery, Stratum};
use grimoire_brain::graph::query::rules::{
    CompiledRulePlan, StratumPlan, compile_rules, decode_cell,
};
use grimoire_brain::graph::query::runner::{
    IncompleteReason, QueryCoordinator, RequestId, RunOutcome, RunRequest, RunnerConfig,
    run_reference_query,
};
use grimoire_brain::graph::query::sql::{
    ReferenceEdge, ReferenceItem, ReferencePlacement, SqlParam,
};
use grimoire_brain::graph::query::{
    Atom, CancelHandle, Cell, CheckedQuery, Clause, ColumnKind, ExecutionKind, Limit, Limits,
    NameCatalog, QUERY_VERSION, Query, QueryCompiler, QueryDefinition, QueryError, ReferenceStore,
    Relation, Rule, SavedDefinition, StandardQueryCompiler, Term, parse_and_bind,
};
use grimoire_brain::graph::taxonomy::TypeId;
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, OperationId};
use grimoire_brain::library::EditionKey;
use grimoire_brain::model::{Builtin, FieldId, NodeId, OpId};

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 1 })
}

fn creation(clock: u64, slot: u32) -> Creation {
    Creation {
        operation: GraphOpId { clock, device: 1 },
        slot,
    }
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
}

fn num(v: f64) -> FiniteNumber {
    FiniteNumber::try_from(v).expect("finite number")
}

fn make_stamp(frontier_clock: u64) -> ReadStamp {
    let mut frontier = BTreeSet::new();
    frontier.insert(OperationId::Graph(GraphOpId {
        clock: frontier_clock,
        device: 1,
    }));
    ReadStamp {
        revision: Revision {
            library: LibraryId(7),
            frontier,
            schema: 1,
        },
        status: IndexStatus::Current,
    }
}

fn parse_and_check(
    text: &str,
    catalog: &NameCatalog,
    limits: Limits,
) -> (SavedDefinition, CheckedQuery) {
    let query = parse_and_bind(text, catalog, limits).expect("parse query");
    let saved = SavedDefinition {
        version: QUERY_VERSION,
        definition: QueryDefinition::Advanced(query),
    };
    let checked = StandardQueryCompiler
        .check(&saved, limits)
        .expect("check query");
    (saved, checked)
}

struct GraphFixture {
    store: ReferenceStore,
    catalog: NameCatalog,
    a: NodeId,
    b: NodeId,
    c: NodeId,
    d: NodeId,
    e: NodeId,
    isolated: NodeId,
    deleted: NodeId,
}

fn build_graph_fixture() -> GraphFixture {
    let a = node(1);
    let b = node(2);
    let c = node(3);
    let d = node(4);
    let e = node(5);
    let isolated = node(6);
    let deleted = node(7);

    let kind_supports = EdgeKind::Named(creation(100, 0));
    let kind_cites = EdgeKind::Named(creation(100, 1));
    let field_score = FieldId::Graph(creation(200, 0));
    let field_label = FieldId::Graph(creation(200, 1));
    let type_source = TypeId::Item(node(300));
    let type_interview = TypeId::Item(node(301));
    let type_field_interview = TypeId::Item(node(302));
    let tag_research = node(400);
    let tag_tidal = node(401);

    let mut catalog = NameCatalog::new();
    catalog.insert_item(a, "NodeA");
    catalog.insert_item(b, "NodeB");
    catalog.insert_item(c, "NodeC");
    catalog.insert_item(d, "NodeD");
    catalog.insert_item(e, "NodeE");
    catalog.insert_item(isolated, "Isolated");
    catalog.insert_edge_kind(kind_supports, "supports");
    catalog.insert_edge_kind(kind_cites, "cites");
    catalog.insert_field(field_score, "Score");
    catalog.insert_field(field_label, "Label");
    catalog.insert_type(type_source, "Source");
    catalog.insert_type(type_interview, "Interview");
    catalog.insert_type(type_field_interview, "FieldInterview");
    catalog.insert_tag(tag_research, "Research");
    catalog.insert_tag(tag_tidal, "Tidal");

    // Directed graph with a positive cycle (A -> B -> C -> A), self-loop (A -> A),
    // branch (C -> D -> E), and a deleted node (E -> deleted) that must stay excluded.
    let store = ReferenceStore {
        items: vec![
            ReferenceItem {
                id: a,
                body: "Node A".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: b,
                body: "Node B".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: c,
                body: "Node C".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: d,
                body: "Node D".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: e,
                body: "Node E".into(),
                status: ItemStatus::Unfiled,
            },
            ReferenceItem {
                id: isolated,
                body: "Isolated note".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: deleted,
                body: "Deleted note".into(),
                status: ItemStatus::Deleted,
            },
        ],
        tags: vec![(a, tag_tidal), (d, tag_research)],
        tag_parents: vec![(tag_tidal, tag_research)],
        direct_types: vec![(a, type_field_interview), (b, type_interview)],
        type_extends: vec![
            (type_field_interview, type_interview),
            (type_interview, type_source),
        ],
        values: vec![
            (a, field_score, Value::Number(num(10.0))),
            (b, field_score, Value::Number(num(20.0))),
            (a, field_label, Value::Text("alpha".into())),
            (c, field_label, Value::Text("gamma".into())),
        ],
        edges: vec![
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 0)),
                from: a,
                kind: kind_supports,
                to: b,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 1)),
                from: b,
                kind: kind_supports,
                to: c,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 2)),
                from: c,
                kind: kind_supports,
                to: a,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 3)),
                from: a,
                kind: kind_supports,
                to: a,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 4)),
                from: c,
                kind: kind_supports,
                to: d,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 5)),
                from: d,
                kind: kind_supports,
                to: e,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 6)),
                from: e,
                kind: kind_supports,
                to: deleted,
            },
            // Separate relation for mutual recursion & multi-clause tests
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 7)),
                from: b,
                kind: kind_cites,
                to: d,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(500, 8)),
                from: d,
                kind: kind_cites,
                to: isolated,
            },
        ],
        placements: vec![
            ReferencePlacement {
                id: PlacementId::Created(creation(600, 0)),
                parent: Parent::Root,
                child: a,
            },
            ReferencePlacement {
                id: PlacementId::Created(creation(600, 1)),
                parent: Parent::Item(a),
                child: b,
            },
            ReferencePlacement {
                id: PlacementId::Created(creation(600, 2)),
                parent: Parent::Item(b),
                child: c,
            },
            ReferencePlacement {
                id: PlacementId::Created(creation(600, 3)),
                parent: Parent::Item(c),
                child: d,
            },
        ],
        incomplete: vec![a],
        ..ReferenceStore::default()
    };

    GraphFixture {
        store,
        catalog,
        a,
        b,
        c,
        d,
        e,
        isolated,
        deleted,
    }
}

fn build_dense_graph(node_count: usize) -> (ReferenceStore, NameCatalog, Vec<NodeId>) {
    let kind_supports = EdgeKind::Named(creation(900, 0));
    let mut catalog = NameCatalog::new();
    catalog.insert_edge_kind(kind_supports, "supports");

    let mut nodes = Vec::with_capacity(node_count);
    let mut items = Vec::with_capacity(node_count);
    for i in 0..node_count {
        let id = node(1000 + i as u64);
        nodes.push(id);
        items.push(ReferenceItem {
            id,
            body: format!("Dense node {i}"),
            status: ItemStatus::Live,
        });
    }
    catalog.insert_item(nodes[0], "Start");

    // Dense cyclic graph: every node links to the next 4 nodes modulo N.
    let mut edges = Vec::new();
    let mut slot = 0u32;
    for i in 0..node_count {
        for step in 1..=4 {
            let j = (i + step) % node_count;
            edges.push(ReferenceEdge {
                id: EdgeId::Created(creation(901, slot)),
                from: nodes[i],
                kind: kind_supports,
                to: nodes[j],
            });
            slot += 1;
        }
    }

    (
        ReferenceStore {
            items,
            edges,
            ..ReferenceStore::default()
        },
        catalog,
        nodes,
    )
}

#[test]
fn linear_recursion_and_positive_cycles_terminate_and_compile_to_bounded_cte() {
    let f = build_graph_fixture();
    let limits = Limits::default();
    let (saved, checked) = parse_and_check(
        "rule reaches(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule reaches(?x, ?z) :- reaches(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?to) where reaches(@NodeA, ?to).",
        &f.catalog,
        limits,
    );

    // Must compile to a bounded LinearCte with WITH RECURSIVE ... UNION ... LIMIT ?
    let plan = compile_rules(&checked, 100, 0).expect("compile linear rule");
    match &plan {
        CompiledRulePlan::Staged(staged) => {
            assert_eq!(staged.strata.len(), 1);
            match &staged.strata[0] {
                StratumPlan::LinearCte { step, .. } => {
                    assert!(step.sql.contains("WITH RECURSIVE _rec_cte"));
                    assert!(step.sql.contains(" UNION "));
                    assert!(step.sql.contains("LIMIT ?"));
                }
                other => panic!("expected LinearCte, got {other:?}"),
            }
        }
        other => panic!("expected Staged plan, got {other:?}"),
    }

    let stamp = make_stamp(1);
    let outcome = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run linear recursive query");

    let complete = outcome.authoritative_complete().expect("complete result");
    assert!(complete.is_authoritative_full_set());
    // A -> B -> C -> A (cycle), A -> A (self-loop), C -> D -> E; deleted excluded.
    let mut expected = vec![
        vec![Cell::Item(f.a)],
        vec![Cell::Item(f.b)],
        vec![Cell::Item(f.c)],
        vec![Cell::Item(f.d)],
        vec![Cell::Item(f.e)],
    ];
    expected.sort_by_key(|r| match &r[0] {
        Cell::Item(n) => n.external_id(),
        _ => String::new(),
    });
    assert_eq!(complete.rows(), expected.as_slice());
    assert!(!complete.rows().contains(&vec![Cell::Item(f.deleted)]));
    assert!(!complete.rows().contains(&vec![Cell::Item(f.isolated)]));
}

#[test]
fn mutually_recursive_and_multi_call_rules_agree_with_reference_model() {
    let f = build_graph_fixture();
    let limits = Limits::default();
    let stamp = make_stamp(2);

    // 1. Mutually recursive SCC: alternating `supports` and `cites` hops.
    let (saved_mutual, checked_mutual) = parse_and_check(
        "rule alt_s(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule alt_s(?x, ?z) :- alt_c(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         rule alt_c(?x, ?z) :- alt_s(?x, ?y), edge(_, ?y, @cites, ?z).\n\
         return (?to) where alt_c(@NodeA, ?to).",
        &f.catalog,
        limits,
    );
    let plan_mutual = compile_rules(&checked_mutual, 100, 0).expect("compile mutual");
    match &plan_mutual {
        CompiledRulePlan::Staged(staged) => {
            assert!(
                staged
                    .strata
                    .iter()
                    .any(|s| matches!(s, StratumPlan::FixedPoint { rule_indices, .. } if rule_indices.len() == 2))
            );
        }
        other => panic!("expected Staged FixedPoint plan, got {other:?}"),
    }

    let out_mutual = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved_mutual,
            checked: &checked_mutual,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(2),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run mutual query");
    let complete_mutual = out_mutual
        .authoritative_complete()
        .expect("complete mutual");
    // A -supports-> B -cites-> D (alt_c(A,D)), and D -supports-> E, A -supports-> B -supports-> C ...
    // Also alt_c(A, D) -> alt_s(A, E); alt_s(A, D) -cites-> Isolated => alt_c(A, Isolated)!
    // Wait: does alt_s(A, D) hold?
    // A -supports-> B (alt_s), B -cites-> D (alt_c), D -supports-> E (alt_s).
    // Does alt_s(A, D) hold? No, C -supports-> D needs alt_c(A, C), which doesn't exist.
    // So alt_c(A, ?to) only reaches D!
    assert_eq!(complete_mutual.rows(), &[vec![Cell::Item(f.d)]]);

    // 2. Non-linear multi-call recursive rule: path(a, c) :- path(a, b), path(b, c).
    let (saved_multi, checked_multi) = parse_and_check(
        "rule path(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule path(?x, ?z) :- path(?x, ?y), path(?y, ?z).\n\
         return (?to) where path(@NodeA, ?to).",
        &f.catalog,
        limits,
    );
    let plan_multi = compile_rules(&checked_multi, 100, 0).expect("compile multi-call");
    match &plan_multi {
        CompiledRulePlan::Staged(staged) => {
            match &staged.strata[0] {
                StratumPlan::FixedPoint { delta_steps, .. } => {
                    // Two recursive calls in one clause -> two semi-naive delta queries!
                    assert_eq!(delta_steps.len(), 2);
                }
                other => panic!("expected FixedPoint for multi-call rule, got {other:?}"),
            }
        }
        other => panic!("expected Staged plan, got {other:?}"),
    }
    let out_multi = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved_multi,
            checked: &checked_multi,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(3),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run multi-call query");
    let complete_multi = out_multi.authoritative_complete().expect("complete multi");
    let mut expected = vec![
        vec![Cell::Item(f.a)],
        vec![Cell::Item(f.b)],
        vec![Cell::Item(f.c)],
        vec![Cell::Item(f.d)],
        vec![Cell::Item(f.e)],
    ];
    expected.sort_by_key(|r| match &r[0] {
        Cell::Item(n) => n.external_id(),
        _ => String::new(),
    });
    assert_eq!(complete_multi.rows(), expected.as_slice());

    // 3. Multi-clause recursive rule (2 separate recursive clauses for one rule -> FixedPoint).
    let (saved_two_clauses, checked_two_clauses) = parse_and_check(
        "rule reach_any(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule reach_any(?x, ?z) :- reach_any(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         rule reach_any(?x, ?z) :- reach_any(?x, ?y), edge(_, ?y, @cites, ?z).\n\
         return (?to) where reach_any(@NodeA, ?to).",
        &f.catalog,
        limits,
    );
    let plan_two = compile_rules(&checked_two_clauses, 100, 0).expect("compile two-clause");
    assert!(matches!(
        plan_two,
        CompiledRulePlan::Staged(ref s)
            if matches!(s.strata.first(), Some(StratumPlan::FixedPoint { .. }))
    ));
    let out_two = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved_two_clauses,
            checked: &checked_two_clauses,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(4),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run two-clause query");
    let complete_two = out_two.authoritative_complete().expect("complete two");
    // Now also reaches `isolated` via D -cites-> Isolated!
    assert_eq!(complete_two.rows().len(), 6);
    assert!(complete_two.rows().contains(&vec![Cell::Item(f.isolated)]));
}

#[test]
fn stratified_negation_works_when_complete_and_aborts_when_lower_stratum_is_incomplete() {
    let f = build_graph_fixture();
    let limits = Limits::default();
    let stamp = make_stamp(3);

    // Valid stratified negation: items NOT reachable from NodeA.
    let (saved, checked) = parse_and_check(
        "rule reaches(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule reaches(?x, ?z) :- reaches(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?i) where item(?i), not reaches(@NodeA, ?i).",
        &f.catalog,
        limits,
    );

    // Complete run: only `isolated` is live and not reachable from NodeA.
    let complete_out = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(10),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run stratified negation");
    let complete = complete_out
        .authoritative_complete()
        .expect("complete negation");
    assert_eq!(complete.rows(), &[vec![Cell::Item(f.isolated)]]);

    // Incomplete lower stratum (candidates cap = 2): MUST abort as Incomplete
    // rather than evaluating `not reaches(...)` over partial facts!
    let mut tight_limits = limits;
    tight_limits.candidates = 2;
    let tight_out = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                limits: tight_limits,
                ..RunnerConfig::default()
            },
            request_id: RequestId(11),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run tight negation");
    assert!(!tight_out.is_complete());
    assert!(tight_out.authoritative_complete().is_none());
    match tight_out {
        RunOutcome::Incomplete(inc) => {
            assert_eq!(
                inc.reason,
                IncompleteReason::LimitReached(Limit::StagedCandidates)
            );
            assert!(inc.message().contains("Query limit reached"));
        }
        RunOutcome::Complete(_) => {
            panic!("must not publish authoritative rows on incomplete stratum")
        }
    }
}

#[test]
fn invalid_and_unsafe_negation_are_rejected() {
    let f = build_graph_fixture();
    let limits = Limits::default();

    let bad_queries = [
        // Self-negation
        "rule a(?x) :- item(?x), not a(?x).\nreturn (?x) where a(?x).",
        // Mutual negation cycle
        "rule a(?x) :- item(?x), not b(?x).\nrule b(?x) :- item(?x), not a(?x).\nreturn (?x) where a(?x).",
        // Positive + negative cycle
        "rule a(?x) :- item(?x), b(?x).\nrule b(?x) :- item(?x), not a(?x).\nreturn (?x) where a(?x).",
        // Unbound variable in negated call
        "return (?i) where item(?i), not tag(?i, ?unbound).",
        // Negation-only head
        "return (?i) where not item(?i).",
    ];

    for src in bad_queries {
        let query = parse_and_bind(src, &f.catalog, limits).expect("parses syntactically");
        let saved = SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(query),
        };
        let err = StandardQueryCompiler
            .check(&saved, limits)
            .expect_err("must reject invalid/unsafe negation");
        assert!(
            matches!(err, QueryError::Invalid(_)),
            "expected QueryError::Invalid for `{src}`, got {err:?}"
        );
    }

    // Defensive check in compile_rules if a caller constructs an unstratifiable CheckedAdvancedQuery directly.
    let direct_bad = CheckedQuery::Advanced(CheckedAdvancedQuery {
        query: Query {
            columns: vec![Term::Variable("x".into())],
            body: vec![Clause::Positive(Atom {
                relation: Relation::Rule("bad".into()),
                terms: vec![Term::Variable("x".into())],
            })],
            rules: vec![Rule {
                name: "bad".into(),
                parameters: vec!["x".into()],
                body: vec![
                    Clause::Positive(Atom {
                        relation: Relation::Item,
                        terms: vec![Term::Variable("x".into())],
                    }),
                    Clause::Negative(Atom {
                        relation: Relation::Rule("bad".into()),
                        terms: vec![Term::Variable("x".into())],
                    }),
                ],
            }],
        },
        column_kinds: vec![ColumnKind::Item],
        rule_signatures: BTreeMap::from([("bad".into(), vec![ColumnKind::Item])]),
        strata: vec![Stratum {
            rules: vec!["bad".into()],
            recursive: true,
        }],
        execution: ExecutionKind::GeneralRecursive,
    });
    assert!(compile_rules(&direct_bad, 10, 0).is_err());
}

#[test]
fn value_columns_parent_unification_and_inference_work_in_recursive_rules() {
    let f = build_graph_fixture();
    let limits = Limits::default();
    let stamp = make_stamp(4);

    // 1. Recursive placement ancestry combining Parent and Item + type/incomplete inference.
    let (saved_anc, checked_anc) = parse_and_check(
        "rule anc(?p, ?c) :- placed(_, ?p, ?c).\n\
         rule anc(?a, ?c) :- anc(?a, ?b), placed(_, ?b, ?c).\n\
         return (?desc) where anc(@NodeA, ?desc).",
        &f.catalog,
        limits,
    );
    let out_anc = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved_anc,
            checked: &checked_anc,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(20),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run placement ancestry");
    let complete_anc = out_anc.authoritative_complete().expect("complete anc");
    let mut expected_desc = vec![
        vec![Cell::Item(f.b)],
        vec![Cell::Item(f.c)],
        vec![Cell::Item(f.d)],
    ];
    expected_desc.sort_by_key(|r| match &r[0] {
        Cell::Item(n) => n.external_id(),
        _ => String::new(),
    });
    assert_eq!(complete_anc.rows(), expected_desc.as_slice());

    // 2. Recursive rule carrying ColumnKind::Value (both Number and Text values).
    let (saved_val, checked_val) = parse_and_check(
        "rule tagged_val(?i, ?v) :- value(?i, @Score, ?v).\n\
         rule tagged_val(?i, ?v) :- value(?i, @Label, ?v).\n\
         rule tagged_val(?to, ?v) :- tagged_val(?from, ?v), edge(_, ?from, @supports, ?to).\n\
         return (?v) where tagged_val(@NodeE, ?v).",
        &f.catalog,
        limits,
    );
    let out_val = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved_val,
            checked: &checked_val,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(21),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run value recursive query");
    let complete_val = out_val.authoritative_complete().expect("complete val");
    assert_eq!(complete_val.rows().len(), 4);
    assert!(
        complete_val
            .rows()
            .contains(&vec![Cell::Value(Value::Text("alpha".into()))])
    );
    assert!(
        complete_val
            .rows()
            .contains(&vec![Cell::Value(Value::Number(num(10.0)))])
    );

    // 3. Verify inference with `type` + `incomplete` + `tag_under` inside a recursive rule.
    let (saved_inf, checked_inf) = parse_and_check(
        "rule seed(?i) :- type(?i, @Interview), incomplete(?i), tag(?i, ?t), tag_under(?t, @Research).\n\
         rule downstream(?x) :- seed(?x).\n\
         rule downstream(?y) :- downstream(?x), edge(_, ?x, @supports, ?y).\n\
         return (?i) where downstream(?i).",
        &f.catalog,
        limits,
    );
    let out_inf = run_reference_query(
        &f.store,
        &stamp,
        RunRequest {
            saved: &saved_inf,
            checked: &checked_inf,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(22),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("run inference query");
    let complete_inf = out_inf.authoritative_complete().expect("complete inf");
    assert_eq!(complete_inf.rows().len(), 5);
}

#[test]
fn row_caps_pagination_and_pinned_cursor_validation_are_enforced() {
    let f = build_graph_fixture();
    let stamp_v1 = make_stamp(10);
    let stamp_v2 = make_stamp(11);

    let limits = Limits {
        rows: 3,
        page_rows: 2,
        ..Limits::default()
    };
    let (saved, checked) = parse_and_check(
        "rule reaches(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule reaches(?x, ?z) :- reaches(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?to) where reaches(@NodeA, ?to).",
        &f.catalog,
        limits,
    );
    let config = RunnerConfig {
        limits,
        ..RunnerConfig::default()
    };

    // Page 1: 2 rows, next cursor present, not yet at cap boundary.
    let p1 = run_reference_query(
        &f.store,
        &stamp_v1,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config,
            request_id: RequestId(30),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("page 1");
    let p1 = p1.authoritative_complete().expect("p1 complete");
    assert_eq!(p1.rows().len(), 2);
    assert!(!p1.is_authoritative_full_set());
    let cursor1 = p1.page.page.next.clone().expect("cursor after page 1");

    // Stale revision cursor must be rejected.
    let stale_err = run_reference_query(
        &f.store,
        &stamp_v2,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: Some(&cursor1),
            config,
            request_id: RequestId(31),
            cancel: &CancelHandle::default(),
        },
    )
    .expect_err("stale revision must fail");
    assert_eq!(stale_err, ProjectionError::StaleRevision);

    // Wrong scope cursor must be rejected.
    let bad_cursor = Cursor {
        revision: stamp_v1.revision.clone(),
        scope: ReadScope::Children(Parent::Root),
        position: cursor1.position.clone(),
    };
    let scope_err = run_reference_query(
        &f.store,
        &stamp_v1,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: Some(&bad_cursor),
            config,
            request_id: RequestId(32),
            cancel: &CancelHandle::default(),
        },
    )
    .expect_err("wrong scope must fail");
    assert_eq!(scope_err, ProjectionError::WrongCursor);

    // Page 2: 1 remaining row up to cap (3 total), truncated = true, next = None!
    let p2 = run_reference_query(
        &f.store,
        &stamp_v1,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: Some(&cursor1),
            config,
            request_id: RequestId(33),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("page 2");
    let p2 = p2.authoritative_complete().expect("p2 complete");
    assert_eq!(p2.rows().len(), 1);
    assert!(p2.page.truncated);
    assert!(p2.page.page.next.is_none());
    assert!(!p2.is_authoritative_full_set());
}

#[test]
fn dense_traversal_enforces_candidates_scratch_deadline_and_cancellation() {
    let (store, catalog, _) = build_dense_graph(35);
    let stamp = make_stamp(20);
    let (saved, checked) = parse_and_check(
        "rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?x, ?y) where reach(?x, ?y).",
        &catalog,
        Limits::default(),
    );

    // 1. Staged candidate cap (35*35 = 1225 reachable pairs > 50 cap).
    let cand_out = run_reference_query(
        &store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                limits: Limits {
                    candidates: 50,
                    ..Limits::default()
                },
                ..RunnerConfig::default()
            },
            request_id: RequestId(40),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("candidate cap run");
    assert!(!cand_out.is_complete());
    assert!(cand_out.authoritative_complete().is_none());
    assert_eq!(
        cand_out.into_projection_result(),
        Err(ProjectionError::LimitReached(Limit::StagedCandidates))
    );

    // 2. Temp / scratch space budget (2 KiB budget < staged working set).
    let scratch_out = run_reference_query(
        &store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes: 2048,
                ..RunnerConfig::default()
            },
            request_id: RequestId(41),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("scratch budget run");
    assert!(!scratch_out.is_complete());
    assert_eq!(
        scratch_out.into_projection_result(),
        Err(ProjectionError::LimitReached(Limit::ScratchSpace))
    );

    // 3. Wall-time deadline.
    let time_out = run_reference_query(
        &store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                limits: Limits {
                    wall_time: Duration::from_nanos(1),
                    ..Limits::default()
                },
                ..RunnerConfig::default()
            },
            request_id: RequestId(42),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("deadline run");
    assert!(!time_out.is_complete());
    assert_eq!(
        time_out.into_projection_result(),
        Err(ProjectionError::LimitReached(Limit::WallTime))
    );

    // 4. Cooperative cancellation.
    let cancel = CancelHandle::default();
    cancel.cancel();
    let cancel_out = run_reference_query(
        &store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(43),
            cancel: &cancel,
        },
    )
    .expect("cancelled run");
    assert!(!cancel_out.is_complete());
    assert_eq!(
        cancel_out.into_projection_result(),
        Err(ProjectionError::Cancelled)
    );
}

#[test]
fn coordinator_is_non_blocking_and_discards_late_and_stale_revision_completions() {
    let (dense_store, dense_catalog, _) = build_dense_graph(45);
    let dense_store = Arc::new(dense_store);
    let stamp_v1 = make_stamp(100);
    let stamp_v2 = make_stamp(101);

    let (slow_saved, slow_checked) = parse_and_check(
        "rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
         rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?x, ?y) where reach(?x, ?y).",
        &dense_catalog,
        Limits::default(),
    );
    let (fast_saved, fast_checked) = parse_and_check(
        "return (?i) where item(?i), ?i = @Start.",
        &dense_catalog,
        Limits::default(),
    );

    let mut coord = QueryCoordinator::new();

    // 1. Submitting a dense traversal must return without waiting for the worker.
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let req1 = coord.submit_reference_with_barrier(
        Arc::clone(&dense_store),
        stamp_v1.clone(),
        slow_saved.clone(),
        slow_checked.clone(),
        None,
        RunnerConfig {
            limits: Limits {
                wall_time: Duration::from_secs(2),
                ..Limits::default()
            },
            ..RunnerConfig::default()
        },
        started_tx,
        release_rx,
    );
    assert_eq!(coord.active_request_id(), Some(req1));
    started_rx
        .recv_timeout(Duration::from_secs(60))
        .expect("worker should start while submit already returned");
    assert!(
        coord.poll(&stamp_v1.revision).is_none(),
        "request must not finish while worker is held at the barrier"
    );
    let _ = release_tx.send(());

    // 2. Submitting a new fast search cancels req1 and discards req1's late result.
    let req2 = coord.submit_reference(
        Arc::clone(&dense_store),
        stamp_v1.clone(),
        fast_saved.clone(),
        fast_checked.clone(),
        None,
        RunnerConfig::default(),
    );
    assert_ne!(req1, req2);

    let accepted = coord
        .wait_for_active(&stamp_v1.revision, Duration::from_secs(60))
        .expect("req2 should complete")
        .expect("req2 ok");
    assert_eq!(accepted.request_id(), req2);
    assert_eq!(
        accepted
            .authoritative_complete()
            .expect("req2 complete")
            .rows()
            .len(),
        1
    );

    // 3. Cancel active request (e.g. Esc) and verify late results are discarded.
    let _req3 = coord.submit_reference(
        Arc::clone(&dense_store),
        stamp_v1.clone(),
        slow_saved,
        slow_checked,
        None,
        RunnerConfig::default(),
    );
    coord.cancel_active();
    assert!(coord.active_request_id().is_none());
    // Its late outcome comes, and so does the first request's. Neither is accepted.
    discard_until(&mut coord, &stamp_v1.revision, 2);

    // 4. Stale revision guard: result from stamp_v1 is discarded when view is at stamp_v2.
    let _req4 = coord.submit_reference(
        Arc::clone(&dense_store),
        stamp_v1.clone(),
        fast_saved,
        fast_checked,
        None,
        RunnerConfig::default(),
    );
    discard_until(&mut coord, &stamp_v2.revision, 3);
}

/// Takes in late results until `count` of them have been discarded. None may be accepted.
fn discard_until(coord: &mut QueryCoordinator, revision: &Revision, count: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        assert!(
            coord.poll(revision).is_none(),
            "a cancelled or older result must be discarded"
        );
        if coord.discarded_count() >= count {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "only {} of {count} late results came",
            coord.discarded_count()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn canonical_cell_decoding_round_trips_every_column_kind() {
    let f = build_graph_fixture();
    let sample_values = [
        (ColumnKind::Item, f.a.external_id(), Cell::Item(f.a)),
        (
            ColumnKind::Parent,
            "root".to_string(),
            Cell::Parent(Parent::Root),
        ),
        (
            ColumnKind::Parent,
            format!("item:{}", f.a.external_id()),
            Cell::Parent(Parent::Item(f.a)),
        ),
        (
            ColumnKind::Placement,
            format!("legacy:{}", f.a.external_id()),
            Cell::Placement(PlacementId::Legacy(f.a)),
        ),
        (
            ColumnKind::Edge,
            format!("legacy:{}:{}", f.a.external_id(), f.b.external_id()),
            Cell::Edge(EdgeId::Legacy { from: f.a, to: f.b }),
        ),
        (
            ColumnKind::EdgeKind,
            "plain".to_string(),
            Cell::EdgeKind(EdgeKind::Plain),
        ),
        (
            ColumnKind::Type,
            format!("item:{}", f.a.external_id()),
            Cell::Type(TypeId::Item(f.a)),
        ),
        (
            ColumnKind::Field,
            format!("builtin:{}:0001", Builtin::Book.name()),
            Cell::Field(FieldId::Builtin {
                tag: Builtin::Book,
                slot: 1,
            }),
        ),
        (
            ColumnKind::Value,
            serde_json::to_string(&Value::Date(date(2026, 12, 11))).unwrap(),
            Cell::Value(Value::Date(date(2026, 12, 11))),
        ),
        (
            ColumnKind::Operation,
            "graph:000000000000000a:0000000000000001".to_string(),
            Cell::Operation(OperationId::Graph(GraphOpId {
                clock: 10,
                device: 1,
            })),
        ),
        (
            ColumnKind::Edition,
            format!("{}:0000000000000005:0000000000000001", f.a.external_id()),
            Cell::Edition(EditionKey {
                work: f.a,
                edition: OpId {
                    clock: 5,
                    device: 1,
                },
            }),
        ),
        (
            ColumnKind::Diagnostic,
            "value_conflict".to_string(),
            Cell::Diagnostic(DiagnosticKind::ValueConflict),
        ),
        (
            ColumnKind::Unavailable,
            "deleted".to_string(),
            Cell::Unavailable(UnavailableEndpoint::Deleted),
        ),
    ];

    for (kind, raw, expected) in sample_values {
        assert_eq!(
            decode_cell(&raw, kind).expect("decode cell"),
            expected,
            "round-trip failed for {kind:?}"
        );
    }

    // Injection-shaped literal in a recursive rule stays a bound SqlParam, never SQL text.
    let (_saved, checked) = parse_and_check(
        "rule r(?i) :- value(?i, @Label, \"'; DROP TABLE graph_items; --\").\n\
         rule r(?to) :- r(?from), edge(_, ?from, @supports, ?to).\n\
         return (?i) where r(?i).",
        &f.catalog,
        Limits::default(),
    );
    let plan = compile_rules(&checked, 100, 0).expect("compile injection test");
    let CompiledRulePlan::Staged(staged) = plan else {
        panic!("expected Staged plan");
    };
    let StratumPlan::LinearCte { step, .. } = &staged.strata[0] else {
        panic!("expected LinearCte");
    };
    assert!(!step.sql.contains("DROP TABLE"));
    assert!(
        step.params
            .contains(&SqlParam::Text("'; DROP TABLE graph_items; --".into()))
    );
}

#[cfg(feature = "runtime")]
mod sqlite_runtime_tests {
    use super::*;
    use grimoire_brain::graph::query::runner::{PinnedSqliteQueryDb, run_sqlite_query};
    use tempfile::TempDir;

    #[test]
    fn sqlite_recursive_rules_match_reference_and_enforce_readonly_and_limits() {
        let f = build_graph_fixture();
        let stamp = make_stamp(50);
        let dir = TempDir::new().expect("tempdir");
        let db_path = dir.path().join("query-test.sqlite");
        let db = PinnedSqliteQueryDb::create_from_reference(&db_path, &f.store, stamp.clone())
            .expect("create sqlite query db");
        let mut pinned = db.open_pinned_readonly().expect("open readonly snapshot");

        // Read-only guarantee: main tables cannot be mutated on the pinned connection.
        assert!(
            pinned
                .connection()
                .execute(
                    "INSERT INTO graph_items(item, body, body_json, status) VALUES ('x','y','\"y\"','live')",
                    []
                )
                .is_err(),
            "pinned query connection must be read-only for index tables"
        );

        let queries = [
            // Linear recursive with positive cycle + self-loop
            "rule reaches(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule reaches(?x, ?z) :- reaches(?x, ?y), edge(_, ?y, @supports, ?z).\n\
             return (?to) where reaches(@NodeA, ?to).",
            // Mutually recursive SCC
            "rule alt_s(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule alt_s(?x, ?z) :- alt_c(?x, ?y), edge(_, ?y, @supports, ?z).\n\
             rule alt_c(?x, ?z) :- alt_s(?x, ?y), edge(_, ?y, @cites, ?z).\n\
             return (?to) where alt_c(@NodeA, ?to).",
            // Multi-call non-linear recursion
            "rule path(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule path(?x, ?z) :- path(?x, ?y), path(?y, ?z).\n\
             return (?to) where path(@NodeA, ?to).",
            // Stratified negation over recursive stratum
            "rule reaches(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule reaches(?x, ?z) :- reaches(?x, ?y), edge(_, ?y, @supports, ?z).\n\
             return (?i) where item(?i), not reaches(@NodeA, ?i).",
            // Value columns + Parent/Item unification
            "rule anc(?p, ?c) :- placed(_, ?p, ?c).\n\
             rule anc(?a, ?c) :- anc(?a, ?b), placed(_, ?b, ?c).\n\
             return (?desc) where anc(@NodeA, ?desc).",
            "rule tagged_val(?i, ?v) :- value(?i, @Score, ?v).\n\
             rule tagged_val(?i, ?v) :- value(?i, @Label, ?v).\n\
             rule tagged_val(?to, ?v) :- tagged_val(?from, ?v), edge(_, ?from, @supports, ?to).\n\
             return (?v) where tagged_val(@NodeE, ?v).",
        ];

        for (idx, src) in queries.iter().enumerate() {
            let (saved, checked) = parse_and_check(src, &f.catalog, Limits::default());
            let ref_out = run_reference_query(
                &f.store,
                &stamp,
                RunRequest {
                    saved: &saved,
                    checked: &checked,
                    cursor: None,
                    config: RunnerConfig::default(),
                    request_id: RequestId(idx as u64 + 1),
                    cancel: &CancelHandle::default(),
                },
            )
            .expect("ref run");
            let sql_out = run_sqlite_query(
                pinned.connection_mut(),
                &stamp,
                RunRequest {
                    saved: &saved,
                    checked: &checked,
                    cursor: None,
                    config: RunnerConfig::default(),
                    request_id: RequestId(idx as u64 + 1),
                    cancel: &CancelHandle::default(),
                },
            )
            .expect("sqlite run");
            assert_eq!(
                sql_out
                    .authoritative_complete()
                    .expect("sql complete")
                    .rows(),
                ref_out
                    .authoritative_complete()
                    .expect("ref complete")
                    .rows(),
                "SQLite and reference disagreed on query {idx}: {src}"
            );
        }

        // Dense graph limits in SQLite: candidates cap, scratch budget, and coordinator cancel.
        let (dense_store, dense_catalog, _) = build_dense_graph(35);
        let dense_path = dir.path().join("dense.sqlite");
        let dense_db =
            PinnedSqliteQueryDb::create_from_reference(&dense_path, &dense_store, stamp.clone())
                .expect("create dense db");
        let mut dense_pinned = dense_db.open_pinned_readonly().expect("open dense");
        let (dense_saved, dense_checked) = parse_and_check(
            "rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
             return (?x, ?y) where reach(?x, ?y).",
            &dense_catalog,
            Limits::default(),
        );

        let cand_out = run_sqlite_query(
            dense_pinned.connection_mut(),
            &stamp,
            RunRequest {
                saved: &dense_saved,
                checked: &dense_checked,
                cursor: None,
                config: RunnerConfig {
                    limits: Limits {
                        candidates: 25,
                        ..Limits::default()
                    },
                    ..RunnerConfig::default()
                },
                request_id: RequestId(90),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite candidate cap");
        assert_eq!(
            cand_out.into_projection_result(),
            Err(ProjectionError::LimitReached(Limit::StagedCandidates))
        );

        let scratch_out = run_sqlite_query(
            dense_pinned.connection_mut(),
            &stamp,
            RunRequest {
                saved: &dense_saved,
                checked: &dense_checked,
                cursor: None,
                config: RunnerConfig {
                    scratch_budget_bytes: 4096,
                    ..RunnerConfig::default()
                },
                request_id: RequestId(91),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite scratch cap");
        assert_eq!(
            scratch_out.into_projection_result(),
            Err(ProjectionError::LimitReached(Limit::ScratchSpace))
        );
    }
}
