#![cfg(test)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use grimoire_brain::graph::edges::{EdgeId, EdgeKind, UnavailableEndpoint};
use grimoire_brain::graph::fields::{DiagnosticKind, Value};
use grimoire_brain::graph::items::{ItemStatus, Parent, PlacementId};
use grimoire_brain::graph::projection::{Cursor, ProjectionError, ReadScope};
use grimoire_brain::graph::query::rules::{
    ReferenceAbort, ReferenceEvalOutcome, eval_reference_rules,
};
use grimoire_brain::graph::query::runner::{
    IncompleteReason, QueryCoordinator, RequestId, RunOutcome, RunRequest, RunnerConfig,
    run_reference_query,
};
use grimoire_brain::graph::query::sql::{
    ReferenceAlternative, ReferenceEdge, ReferenceItem, ReferencePlacement, encode_value_sort_key,
};
use grimoire_brain::graph::query::{
    CancelHandle, Cell, CheckedQuery, ColumnKind, ExecutionKind, Limit, Limits, NameCatalog,
    QUERY_VERSION, QueryCompiler, QueryDefinition, QueryError, ReferenceStore, SavedDefinition,
    SqlCompileError, SqlParam, StandardQueryCompiler, check_definition, compile_simple,
    eval_reference, literal_phrase, parse_and_bind, parse_query, render_query, render_stable_query,
};
use grimoire_brain::graph::taxonomy::TypeId;
use grimoire_brain::graph::{GraphOpId, OperationId};
use grimoire_brain::library::EditionKey;
use grimoire_brain::model::{Builtin, FieldId, NodeId, OpId};
use grimoire_brain::schema::SavedQuery;

use crate::common::{creation, date, node, num, stamp};

struct Fixture {
    store: ReferenceStore,
    catalog: NameCatalog,
    interview_1: NodeId,
    interview_2: NodeId,
    interview_unfiled: NodeId,
    deleted_item: NodeId,
    estuary_claim: NodeId,
    person_bayview: NodeId,
    essay_draft: NodeId,
    tag_research: NodeId,
    field_interview_date: FieldId,
    field_town: FieldId,
    field_score: FieldId,
    kind_supports: EdgeKind,
    placement_1: PlacementId,
    placement_2: PlacementId,
    edge_dangling: EdgeId,
    edition_1: EditionKey,
}

fn build_fixture() -> Fixture {
    let interview_1 = node(10);
    let interview_2 = node(11);
    let interview_unfiled = node(12);
    let deleted_item = node(13);
    let estuary_claim = node(20);
    let person_bayview = node(30);
    let person_other = node(31);
    let essay_draft = node(40);

    let tag_research = node(100);
    let tag_hydrology = node(101);
    let tag_tidal = node(102);
    let tag_to_call = node(103);
    let tag_closed = node(104);

    let type_source = TypeId::Item(node(199));
    let type_interview = TypeId::Item(node(200));
    let type_field_interview = TypeId::Item(node(201));

    let field_interview_date = FieldId::Graph(creation(300, 1, 0));
    let field_town = FieldId::Graph(creation(300, 1, 1));
    let field_score = FieldId::Builtin {
        tag: Builtin::Book,
        slot: 1,
    };

    let kind_supports = EdgeKind::Named(creation(400, 1, 0));
    let kind_interviewed = EdgeKind::Named(creation(400, 1, 1));

    let placement_1 = PlacementId::Created(creation(500, 1, 0));
    let placement_2 = PlacementId::Created(creation(500, 1, 1));
    let edge_dangling = EdgeId::Created(creation(600, 1, 9));
    let edition_1 = EditionKey {
        work: node(700),
        edition: OpId {
            clock: 701,
            device: 1,
        },
    };

    let mut catalog = NameCatalog::new();
    catalog.insert_item(interview_1, "InterviewOne");
    catalog.insert_item(interview_2, "InterviewTwo");
    catalog.insert_item(estuary_claim, "EstuaryClaim");
    catalog.insert_item(person_bayview, "PersonBayview");
    catalog.insert_item(essay_draft, "EssayDraft");
    catalog.insert_tag(tag_research, "Research");
    catalog.insert_tag(tag_hydrology, "Hydrology");
    catalog.insert_tag(tag_tidal, "Tidal");
    catalog.insert_tag(tag_to_call, "ToCall");
    catalog.insert_tag(tag_closed, "Closed");
    catalog.insert_type(type_source, "Source");
    catalog.insert_type(type_interview, "Interview");
    catalog.insert_type(type_field_interview, "FieldInterview");
    catalog.insert_field(field_interview_date, "InterviewDate");
    catalog.insert_field(field_town, "Town");
    catalog.insert_field(field_score, "Score");
    catalog.insert_edge_kind(kind_supports, "supports");
    catalog.insert_edge_kind(kind_interviewed, "interviewed");

    let store = ReferenceStore {
        items: vec![
            ReferenceItem {
                id: interview_1,
                body: "Notes on the tidal marsh restoration and tidal marsh bird counts".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: interview_2,
                body: "Brief tidal marsh survey".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: interview_unfiled,
                body: "Unfiled tidal marsh fragment".into(),
                status: ItemStatus::Unfiled,
            },
            ReferenceItem {
                id: deleted_item,
                body: "Deleted tidal marsh note".into(),
                status: ItemStatus::Deleted,
            },
            ReferenceItem {
                id: estuary_claim,
                body: "Estuary salinity is rising".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: person_bayview,
                body: "Dr. Chen, biologist".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: person_other,
                body: "Sam Rivera, archivist".into(),
                status: ItemStatus::Live,
            },
            ReferenceItem {
                id: essay_draft,
                body: "Draft essay on coastal wetlands".into(),
                status: ItemStatus::Live,
            },
        ],
        tags: vec![
            (interview_1, tag_tidal),
            (interview_2, tag_to_call),
            (interview_2, tag_closed),
            (interview_unfiled, tag_research),
            (deleted_item, tag_research),
        ],
        // Tidal -> Hydrology -> Research (plus a cycle Hydrology -> Tidal to prove cycle safety)
        tag_parents: vec![
            (tag_tidal, tag_hydrology),
            (tag_hydrology, tag_research),
            (tag_hydrology, tag_tidal),
        ],
        direct_types: vec![
            (interview_1, type_field_interview),
            (interview_2, type_interview),
            (deleted_item, type_interview),
        ],
        // Diamond/chain: FieldInterview -> Interview -> Source, FieldInterview -> Source
        type_extends: vec![
            (type_field_interview, type_interview),
            (type_interview, type_source),
            (type_field_interview, type_source),
        ],
        values: vec![
            (
                interview_1,
                field_interview_date,
                Value::Date(date(2026, 3, 15)),
            ),
            (
                interview_2,
                field_interview_date,
                Value::Date(date(2025, 11, 20)),
            ),
            (person_bayview, field_town, Value::Text("Bayview".into())),
            (person_other, field_town, Value::Text("Harbor".into())),
            (interview_1, field_score, Value::Number(num(-2.5))),
            (interview_2, field_score, Value::Number(num(10.0))),
            (interview_unfiled, field_score, Value::Number(num(-10.0))),
        ],
        legacy_fields: vec![
            (interview_1, field_score, "01".into()),
            (interview_2, field_score, "1".into()),
            (interview_unfiled, field_interview_date, "2026-1-1".into()),
            (deleted_item, field_score, "01".into()),
        ],
        edges: vec![
            ReferenceEdge {
                id: EdgeId::Legacy {
                    from: interview_1,
                    to: estuary_claim,
                },
                from: interview_1,
                kind: EdgeKind::Plain,
                to: estuary_claim,
            },
            ReferenceEdge {
                id: EdgeId::Legacy {
                    from: deleted_item,
                    to: estuary_claim,
                },
                from: deleted_item,
                kind: EdgeKind::Plain,
                to: estuary_claim,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(600, 1, 0)),
                from: interview_1,
                kind: kind_supports,
                to: estuary_claim,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(600, 1, 1)),
                from: interview_1,
                kind: kind_interviewed,
                to: person_bayview,
            },
            ReferenceEdge {
                id: EdgeId::Created(creation(600, 1, 2)),
                from: interview_2,
                kind: kind_interviewed,
                to: person_other,
            },
        ],
        placements: vec![
            ReferencePlacement {
                id: placement_1,
                parent: Parent::Item(essay_draft),
                child: interview_1,
            },
            ReferencePlacement {
                id: placement_2,
                parent: Parent::Root,
                child: essay_draft,
            },
        ],
        sources: vec![(interview_1, edition_1)],
        incomplete: vec![interview_1, deleted_item],
        conflicts: vec![
            (interview_2, field_town, DiagnosticKind::ValueConflict),
            (
                interview_unfiled,
                field_interview_date,
                DiagnosticKind::Unparseable,
            ),
        ],
        alternatives: vec![
            ReferenceAlternative {
                item: interview_2,
                field: field_town,
                value: Value::Text("Bayview".into()),
                operation: OperationId::Graph(GraphOpId {
                    clock: 800,
                    device: 1,
                }),
            },
            ReferenceAlternative {
                item: interview_2,
                field: field_town,
                value: Value::Text("North Bayview".into()),
                operation: OperationId::Graph(GraphOpId {
                    clock: 800,
                    device: 2,
                }),
            },
        ],
        unresolved: vec![(edge_dangling, deleted_item, UnavailableEndpoint::Deleted)],
    };

    Fixture {
        store,
        catalog,
        interview_1,
        interview_2,
        interview_unfiled,
        deleted_item,
        estuary_claim,
        person_bayview,
        essay_draft,
        tag_research,
        field_interview_date,
        field_town,
        field_score,
        kind_supports,
        placement_1,
        placement_2,
        edge_dangling,
        edition_1,
    }
}

fn check(text: &str, catalog: &NameCatalog, limits: Limits) -> (SavedDefinition, CheckedQuery) {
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

fn live_items(clocks: impl IntoIterator<Item = u64>) -> Vec<ReferenceItem> {
    clocks
        .into_iter()
        .map(|clock| ReferenceItem {
            id: node(clock),
            body: format!("Note {clock}"),
            status: ItemStatus::Live,
        })
        .collect()
}

fn notes(count: u64, body: impl Fn(u64) -> String) -> Vec<ReferenceItem> {
    (1..=count)
        .map(|clock| ReferenceItem {
            id: node(clock),
            body: body(clock),
            status: ItemStatus::Live,
        })
        .collect()
}

fn run(
    store: &ReferenceStore,
    clock: u64,
    saved: &SavedDefinition,
    checked: &CheckedQuery,
    scratch_budget_bytes: usize,
) -> RunOutcome {
    run_reference_query(
        store,
        &stamp(clock),
        RunRequest {
            saved,
            checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run")
}

fn assert_scratch_limit(outcome: RunOutcome, message: &str) {
    match outcome {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => panic!("{message}"),
    }
}

const TEXT_JOIN_QUERY: &str = "return (?a) where item(?a), text(?a, ?ta), item(?b), text(?b, ?tb).";

#[test]
fn legacy_queries_preserve_fts_ranking_and_raw_field_equality() {
    let f = build_fixture();
    let compiler = StandardQueryCompiler;
    let limits = Limits::default();

    // 1. Legacy Text: preserves FTS ranking (interview_1 has 2 hits, interview_2 & unfiled have 1)
    let text_def = SavedDefinition::from(SavedQuery::Text("tidal marsh".into()));
    let checked = compiler
        .check(&text_def, limits)
        .expect("valid legacy text");
    let compiled = compile_simple(&checked, 50, 0).expect("compile legacy text");
    assert!(compiled.preserves_legacy_order);
    assert!(compiled.sql.contains("graph_fts MATCH ?1"));
    assert!(
        compiled
            .sql
            .contains("ORDER BY candidates.rank, candidates.rowid")
    );
    assert_eq!(compiled.params[0], SqlParam::Text("\"tidal marsh\"".into()));

    let rows = eval_reference(&f.store, &checked, 50, 0).expect("eval legacy text");
    assert_eq!(
        rows,
        vec![
            vec![Cell::Item(f.interview_1)],
            vec![Cell::Item(f.interview_2)],
            vec![Cell::Item(f.interview_unfiled)],
        ]
    );

    // Pagination over legacy results
    let page = eval_reference(&f.store, &checked, 1, 1).expect("eval paged legacy text");
    assert_eq!(page, vec![vec![Cell::Item(f.interview_2)]]);

    // Blank text matches nothing
    let empty_def = SavedDefinition::from(SavedQuery::Text("   ".into()));
    let checked_empty = compiler
        .check(&empty_def, limits)
        .expect("valid empty text");
    let compiled_empty = compile_simple(&checked_empty, 50, 0).expect("compile empty text");
    assert!(compiled_empty.sql.contains("WHERE 0"));
    assert!(
        eval_reference(&f.store, &checked_empty, 50, 0)
            .expect("eval empty")
            .is_empty()
    );

    // 2. Legacy Tagged: direct tag only (does NOT expand subtags, excludes deleted)
    let tagged_def = SavedDefinition::from(SavedQuery::Tagged(f.tag_research));
    let checked_tag = compiler
        .check(&tagged_def, limits)
        .expect("valid legacy tag");
    let rows_tag = eval_reference(&f.store, &checked_tag, 50, 0).expect("eval legacy tag");
    assert_eq!(rows_tag, vec![vec![Cell::Item(f.interview_unfiled)]]);

    // 3. Legacy Field: exact raw string equality ("01" != "1", unparseable "2026-1-1" still matches)
    let field_01 = SavedDefinition::from(SavedQuery::Field {
        field: f.field_score,
        value: "01".into(),
    });
    let checked_f01 = compiler
        .check(&field_01, limits)
        .expect("valid legacy field");
    let compiled_f01 = compile_simple(&checked_f01, 50, 0).expect("compile legacy field");
    assert!(compiled_f01.sql.contains("graph_legacy_fields"));
    assert_eq!(compiled_f01.params[1], SqlParam::Text("01".into()));
    assert_eq!(
        eval_reference(&f.store, &checked_f01, 50, 0).expect("eval field 01"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    let field_raw_date = SavedDefinition::from(SavedQuery::Field {
        field: f.field_interview_date,
        value: "2026-1-1".into(),
    });
    let checked_raw_date = compiler
        .check(&field_raw_date, limits)
        .expect("valid raw date");
    assert_eq!(
        eval_reference(&f.store, &checked_raw_date, 50, 0).expect("eval raw date"),
        vec![vec![Cell::Item(f.interview_unfiled)]]
    );

    // 4. Legacy LinksTo: plain links only, live sources only
    let links_to = SavedDefinition::from(SavedQuery::LinksTo(f.estuary_claim));
    let checked_to = compiler.check(&links_to, limits).expect("valid links_to");
    assert_eq!(
        eval_reference(&f.store, &checked_to, 50, 0).expect("eval links_to"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    // 5. Legacy LinksFrom: plain links only, live targets only
    let links_from = SavedDefinition::from(SavedQuery::LinksFrom(f.interview_1));
    let checked_from = compiler
        .check(&links_from, limits)
        .expect("valid links_from");
    assert_eq!(
        eval_reference(&f.store, &checked_from, 50, 0).expect("eval links_from"),
        vec![vec![Cell::Item(f.estuary_claim)]]
    );
}

#[test]
fn compound_filters_joins_rules_subtags_and_negation_match_reference() {
    let f = build_fixture();
    let limits = Limits::default();

    // Spec example 1: text + field + date comparison + comment
    let q1 = parse_and_bind(
        "# Filter by text and field.\nreturn (?i) where text(?i, \"tidal marsh\"), value(?i, @InterviewDate, ?d), ?d >= 2026-01-01.",
        &f.catalog,
        limits,
    )
    .expect("parse q1");
    let c1 = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q1),
        },
        limits,
    )
    .expect("check q1");
    let sql1 = compile_simple(&c1, 100, 0).expect("compile q1");
    assert!(sql1.sql.contains("graph_fts MATCH"));
    assert!(sql1.params.contains(&SqlParam::Text("2026-01-01".into())));
    assert_eq!(
        eval_reference(&f.store, &c1, 100, 0).expect("eval q1"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    // Spec example 2: named outgoing edge
    let q2 = parse_and_bind(
        "return (?i) where edge(?e, ?i, @supports, @EstuaryClaim).",
        &f.catalog,
        limits,
    )
    .expect("parse q2");
    let c2 = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q2),
        },
        limits,
    )
    .expect("check q2");
    assert_eq!(
        eval_reference(&f.store, &c2, 100, 0).expect("eval q2"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    // Spec example 3: join across connection and another item's field
    let q3 = parse_and_bind(
        "return (?i, ?p) where edge(?e, ?i, @interviewed, ?p), value(?p, @Town, \"Bayview\").",
        &f.catalog,
        limits,
    )
    .expect("parse q3");
    let c3 = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q3),
        },
        limits,
    )
    .expect("check q3");
    let sql3 = compile_simple(&c3, 100, 0).expect("compile q3");
    assert_eq!(sql3.columns.len(), 2);
    assert_eq!(
        eval_reference(&f.store, &c3, 100, 0).expect("eval q3"),
        vec![vec![
            Cell::Item(f.interview_1),
            Cell::Item(f.person_bayview)
        ]]
    );

    // Spec example 5: inferred type inheritance (FieldInterview -> Interview -> Source, diamond)
    let q5 = parse_and_bind(
        "return (?i) where type(?i, @Interview), incomplete(?i).",
        &f.catalog,
        limits,
    )
    .expect("parse q5");
    let c5 = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q5),
        },
        limits,
    )
    .expect("check q5");
    let sql5 = compile_simple(&c5, 100, 0).expect("compile q5");
    assert!(sql5.sql.contains("WITH RECURSIVE _effective_type"));
    assert_eq!(
        eval_reference(&f.store, &c5, 100, 0).expect("eval q5"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    // direct_type does NOT inherit ancestors
    let q_direct = parse_and_bind(
        "return (?i) where direct_type(?i, @Interview).",
        &f.catalog,
        limits,
    )
    .expect("parse direct_type");
    let c_direct = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_direct),
        },
        limits,
    )
    .expect("check direct_type");
    assert_eq!(
        eval_reference(&f.store, &c_direct, 100, 0).expect("eval direct_type"),
        vec![vec![Cell::Item(f.interview_2)]]
    );

    // Diamond inheritance deduplicates under set semantics
    let q_source = parse_and_bind("return (?i) where type(?i, @Source).", &f.catalog, limits)
        .expect("parse diamond type");
    let c_source = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_source),
        },
        limits,
    )
    .expect("check diamond type");
    assert_eq!(
        eval_reference(&f.store, &c_source, 100, 0).expect("eval diamond type"),
        vec![
            vec![Cell::Item(f.interview_1)],
            vec![Cell::Item(f.interview_2)],
        ]
    );

    // Spec example 6: multi-clause non-recursive union rule + safe negation
    let q6 = parse_and_bind(
        "rule followup(?i) :- type(?i, @Interview), incomplete(?i).\n\
         rule followup(?i) :- type(?i, @Interview), tag(?i, @ToCall).\n\
         return (?i) where followup(?i), not tag(?i, @Closed).",
        &f.catalog,
        limits,
    )
    .expect("parse q6");
    let c6 = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q6),
        },
        limits,
    )
    .expect("check q6");
    let sql6 = compile_simple(&c6, 100, 0).expect("compile q6");
    assert!(sql6.sql.contains("UNION"));
    assert!(sql6.sql.contains("NOT EXISTS"));
    assert!(!sql6.sql.contains("followup"));
    assert_eq!(
        eval_reference(&f.store, &c6, 100, 0).expect("eval q6"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    // Spec example 7: subtag filter (cyclic tag parentage!) + placement join
    let q7 = parse_and_bind(
        "return (?i, ?p) where tag(?i, ?t), tag_under(?t, @Research), placed(?p, @EssayDraft, ?i).",
        &f.catalog,
        limits,
    )
    .expect("parse q7");
    let c7 = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q7),
        },
        limits,
    )
    .expect("check q7");
    let sql7 = compile_simple(&c7, 100, 0).expect("compile q7");
    assert!(sql7.sql.contains("WITH RECURSIVE _tag_under"));
    assert_eq!(
        eval_reference(&f.store, &c7, 100, 0).expect("eval q7"),
        vec![vec![
            Cell::Item(f.interview_1),
            Cell::Placement(f.placement_1)
        ]]
    );

    // Root placement query and Item-Parent join
    let q_root = parse_and_bind(
        "return (?p, ?i) where placed(?p, @root, ?i).",
        &f.catalog,
        limits,
    )
    .expect("parse root placement");
    let c_root = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_root),
        },
        limits,
    )
    .expect("check root placement");
    assert_eq!(
        eval_reference(&f.store, &c_root, 100, 0).expect("eval root placement"),
        vec![vec![
            Cell::Placement(f.placement_2),
            Cell::Item(f.essay_draft)
        ]]
    );

    let q_parent_join = parse_and_bind(
        "return (?parent, ?child) where placed(?p, ?parent, ?child), text(?parent, \"coastal wetlands\").",
        &f.catalog,
        limits,
    )
    .expect("parse parent-item join");
    let c_parent_join = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_parent_join),
        },
        limits,
    )
    .expect("check parent-item join");
    let _ = compile_simple(&c_parent_join, 100, 0).expect("compile parent-item join");
    assert_eq!(
        eval_reference(&f.store, &c_parent_join, 100, 0).expect("eval parent-item join"),
        vec![vec![Cell::Item(f.essay_draft), Cell::Item(f.interview_1)]]
    );
}

#[test]
fn picker_bound_ids_survive_label_renames_and_detect_ambiguity() {
    let mut f = build_fixture();
    let limits = Limits::default();

    let saved_ast = parse_and_bind(
        "return (?i) where edge(?e, ?i, @supports, @EstuaryClaim), value(?i, @InterviewDate, ?d), ?d >= 2026-01-01.",
        &f.catalog,
        limits,
    )
    .expect("bind initial labels");

    // Versioned SavedDefinition round-trips cleanly through serde_json
    let saved_def = SavedDefinition {
        version: QUERY_VERSION,
        definition: QueryDefinition::Advanced(saved_ast.clone()),
    };
    let json = serde_json::to_string(&saved_def).expect("serialize SavedDefinition");
    let decoded: SavedDefinition =
        serde_json::from_str(&json).expect("deserialize SavedDefinition");
    assert_eq!(decoded, saved_def);

    // Rename all three referenced labels in the catalog
    f.catalog.insert_edge_kind(f.kind_supports, "corroborates");
    f.catalog.insert_item(f.estuary_claim, "MarshHypothesis");
    f.catalog
        .insert_field(f.field_interview_date, "SessionDate");

    // Saved query still evaluates to the exact same row after renames
    let checked = check_definition(&decoded, limits).expect("check saved after rename");
    assert_eq!(
        eval_reference(&f.store, &checked, 100, 0).expect("eval after rename"),
        vec![vec![Cell::Item(f.interview_1)]]
    );

    // Rendering shows the updated names
    let rendered = render_query(&saved_ast, &f.catalog);
    assert!(rendered.contains("@corroborates"));
    assert!(rendered.contains("@MarshHypothesis"));
    assert!(rendered.contains("@SessionDate"));

    // Removing a definition renders it as missing
    f.catalog.remove_field(f.field_interview_date);
    let rendered_missing = render_query(&saved_ast, &f.catalog);
    assert!(rendered_missing.contains("@<missing:field:"));

    // Stable rendering round-trips through StandardQueryCompiler::parse without any catalog
    let stable = render_stable_query(&saved_ast);
    let compiler = StandardQueryCompiler;
    let reparsed = compiler
        .parse(&stable, limits)
        .expect("round-trip stable query");
    assert_eq!(reparsed, saved_ast);

    // Ambiguous label detection: two distinct fields both named "Date"
    let other_date_field = FieldId::Graph(creation(999, 1, 0));
    f.catalog.insert_field(f.field_interview_date, "Date");
    f.catalog.insert_field(other_date_field, "Date");
    let err = parse_and_bind(
        "return (?i) where value(?i, @Date, ?d).",
        &f.catalog,
        limits,
    )
    .expect_err("ambiguous @Date must fail");
    match err {
        QueryError::Invalid(problems) => {
            assert!(
                problems[0].message.contains("Ambiguous reference `@Date`"),
                "unexpected message: {}",
                problems[0].message
            );
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn typed_comparisons_and_sort_keys_match_domain_ordering() {
    let f = build_fixture();
    let limits = Limits::default();

    // Numeric ordering including negative floats: -10.0 < -2.5 < 10.0
    let q = parse_and_bind(
        "return (?i, ?s) where value(?i, @Score, ?s), ?s < 0.",
        &f.catalog,
        limits,
    )
    .expect("parse numeric comparison");
    let c = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q),
        },
        limits,
    )
    .expect("check numeric comparison");
    let rows = eval_reference(&f.store, &c, 100, 0).expect("eval numeric comparison");
    assert_eq!(
        rows,
        vec![
            vec![
                Cell::Item(f.interview_1),
                Cell::Value(Value::Number(num(-2.5)))
            ],
            vec![
                Cell::Item(f.interview_unfiled),
                Cell::Value(Value::Number(num(-10.0)))
            ],
        ]
    );

    // Verify encode_value_sort_key preserves exact FiniteNumber order across negative/zero/positive
    let vals = [
        Value::Number(num(-100.5)),
        Value::Number(num(-10.0)),
        Value::Number(num(-2.5)),
        Value::Number(num(-0.0)),
        Value::Number(num(0.0)),
        Value::Number(num(0.5)),
        Value::Number(num(10.0)),
    ];
    for w in vals.windows(2) {
        let ord_val = w[0].cmp(&w[1]);
        let ord_key = encode_value_sort_key(&w[0]).cmp(&encode_value_sort_key(&w[1]));
        assert_eq!(
            ord_val, ord_key,
            "sort key mismatch for {:?} vs {:?}",
            w[0], w[1]
        );
    }

    // Cross-kind comparison: Score (Number) compared against a Date literal does not match `<`
    let q_cross = parse_and_bind(
        "return (?i) where value(?i, @Score, ?s), ?s < 2026-01-01.",
        &f.catalog,
        limits,
    )
    .expect("parse cross-kind");
    let c_cross = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_cross),
        },
        limits,
    )
    .expect("check cross-kind");
    assert!(
        eval_reference(&f.store, &c_cross, 100, 0)
            .expect("eval cross-kind")
            .is_empty()
    );
}

#[test]
fn conflict_alternative_unresolved_and_source_diagnostics_work() {
    let f = build_fixture();
    let limits = Limits::default();

    // conflict(?i, ?field, @diag:value_conflict)
    let q_conf = parse_and_bind(
        "return (?i, ?f) where conflict(?i, ?f, @diag:value_conflict).",
        &f.catalog,
        limits,
    )
    .expect("parse conflict");
    let c_conf = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_conf),
        },
        limits,
    )
    .expect("check conflict");
    assert_eq!(
        eval_reference(&f.store, &c_conf, 100, 0).expect("eval conflict"),
        vec![vec![Cell::Item(f.interview_2), Cell::Field(f.field_town)]]
    );

    // alternative(?item, ?field, ?value, ?edit) exposes conflicting values with provenance
    let q_alt = parse_and_bind(
        "return (?i, ?v, ?op) where alternative(?i, @Town, ?v, ?op).",
        &f.catalog,
        limits,
    )
    .expect("parse alternative");
    let c_alt = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_alt),
        },
        limits,
    )
    .expect("check alternative");
    let alt_rows = eval_reference(&f.store, &c_alt, 100, 0).expect("eval alternative");
    assert_eq!(alt_rows.len(), 2);
    assert_eq!(alt_rows[0][1], Cell::Value(Value::Text("Bayview".into())));
    assert_eq!(
        alt_rows[1][1],
        Cell::Value(Value::Text("North Bayview".into()))
    );

    // Disputed values stay out of ordinary `value(...)`
    let q_ord = parse_and_bind(
        "return (?i) where value(?i, @Town, \"North Bayview\").",
        &f.catalog,
        limits,
    )
    .expect("parse ordinary value");
    let c_ord = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_ord),
        },
        limits,
    )
    .expect("check ordinary value");
    assert!(
        eval_reference(&f.store, &c_ord, 100, 0)
            .expect("eval ordinary value")
            .is_empty()
    );

    // unresolved(?edge, ?target, ?reason)
    let q_unres =
        parse_query("return (?e, ?t, ?r) where unresolved(?e, ?t, ?r).", limits).expect("parse");
    let c_unres = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_unres),
        },
        limits,
    )
    .expect("check unresolved");
    assert_eq!(
        eval_reference(&f.store, &c_unres, 100, 0).expect("eval unresolved"),
        vec![vec![
            Cell::Edge(f.edge_dangling),
            Cell::Item(f.deleted_item),
            Cell::Unavailable(UnavailableEndpoint::Deleted),
        ]]
    );

    // source(?i, ?ed)
    let q_src = parse_query("return (?i, ?ed) where source(?i, ?ed).", limits).expect("parse");
    let c_src = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(q_src),
        },
        limits,
    )
    .expect("check source");
    assert_eq!(
        eval_reference(&f.store, &c_src, 100, 0).expect("eval source"),
        vec![vec![Cell::Item(f.interview_1), Cell::Edition(f.edition_1)]]
    );
}

#[test]
fn syntax_safety_stratification_recursion_and_version_errors() {
    let f = build_fixture();
    let limits = Limits::default();

    // Version error
    let future_def = SavedDefinition {
        version: QUERY_VERSION + 1,
        definition: QueryDefinition::Legacy(SavedQuery::Text("hi".into())),
    };
    assert!(matches!(
        check_definition(&future_def, limits),
        Err(QueryError::UnsupportedVersion(2))
    ));

    // Syntax errors: missing dot, invalid date, unterminated string, literal in return
    for bad in [
        "return (?i) where item(?i)",
        "return (?i) where value(?i, @InterviewDate, 2026-02-30).",
        "return (?i) where text(?i, \"unterminated).",
        "return (\"lit\") where item(?i).",
        "rule item(?i) :- incomplete(?i). return (?i) where item(?i).",
        "return (?i) where item(?i). trailing",
    ] {
        let err = parse_and_bind(bad, &f.catalog, limits)
            .expect_err(&format!("expected syntax error for `{bad}`"));
        assert!(matches!(err, QueryError::Invalid(p) if !p.is_empty()));
    }

    // Unsafe negation: ?t is not bound by any positive call
    let unsafe_neg = parse_and_bind(
        "return (?i) where item(?i), not tag(?i, ?t).",
        &f.catalog,
        limits,
    )
    .expect("parses syntactically");
    assert!(matches!(
        check_definition(
            &SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(unsafe_neg),
            },
            limits,
        ),
        Err(QueryError::Invalid(_))
    ));

    // Wildcard in negated call IS allowed (existential)
    let safe_wild = parse_and_bind(
        "return (?i) where item(?i), not tag(?i, _).",
        &f.catalog,
        limits,
    )
    .expect("parse safe wildcard negation");
    let checked_wild = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(safe_wild),
        },
        limits,
    )
    .expect("wildcard in negation is safe");
    let _ = compile_simple(&checked_wild, 100, 0).expect("compile wildcard negation");

    // Type mismatch: comparing Item to Number
    let bad_cmp = parse_query("return (?i) where item(?i), ?i < 5.", limits).expect("parse");
    assert!(matches!(
        check_definition(
            &SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(bad_cmp),
            },
            limits,
        ),
        Err(QueryError::Invalid(_))
    ));

    // Unstratifiable negative cycle
    let unstrat = parse_query(
        "rule bad(?i) :- item(?i), not bad(?i). return (?i) where bad(?i).",
        limits,
    )
    .expect("parse unstratified");
    assert!(matches!(
        check_definition(
            &SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(unstrat),
            },
            limits,
        ),
        Err(QueryError::Invalid(p)) if p.iter().any(|prob| prob.message.contains("Unstratifiable"))
    ));

    // Linear recursive positive rule (spec example 4) validates cleanly and reports RequiresRecursiveRunner
    let rec = parse_and_bind(
        "rule reaches(?a, ?b) :- edge(?e, ?a, @supports, ?b).\n\
         rule reaches(?a, ?c) :- reaches(?a, ?b), edge(?e, ?b, @supports, ?c).\n\
         return (?i) where reaches(?i, @EstuaryClaim).",
        &f.catalog,
        limits,
    )
    .expect("parse recursive rule");
    let checked_rec = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(rec),
        },
        limits,
    )
    .expect("recursive rule checks cleanly");
    assert!(checked_rec.is_recursive());
    assert!(matches!(
        checked_rec,
        CheckedQuery::Advanced(ref a) if a.execution == ExecutionKind::LinearRecursive
    ));
    assert_eq!(
        compile_simple(&checked_rec, 100, 0),
        Err(SqlCompileError::RequiresRecursiveRunner)
    );

    // Multi-call non-linear recursion is classified as GeneralRecursive
    let gen_rec = parse_and_bind(
        "rule path(?a, ?b) :- edge(?e, ?a, @supports, ?b).\n\
         rule path(?a, ?c) :- path(?a, ?b), path(?b, ?c).\n\
         return (?i) where path(?i, @EstuaryClaim).",
        &f.catalog,
        limits,
    )
    .expect("parse multi-call recursive rule");
    let checked_gen = check_definition(
        &SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(gen_rec),
        },
        limits,
    )
    .expect("multi-call recursive rule checks cleanly");
    assert!(matches!(
        checked_gen,
        CheckedQuery::Advanced(ref a) if a.execution == ExecutionKind::GeneralRecursive
    ));
    assert_eq!(
        compile_simple(&checked_gen, 100, 0),
        Err(SqlCompileError::RequiresRecursiveRunner)
    );

    // Budget enforcement (text_bytes, rules, clauses)
    let tight_text = Limits {
        text_bytes: 16,
        ..Limits::default()
    };
    assert!(matches!(
        parse_query("return (?i) where item(?i).", tight_text),
        Err(QueryError::Invalid(_))
    ));

    let tight_clauses = Limits {
        clauses: 1,
        ..Limits::default()
    };
    let two_clauses = parse_query("return (?i) where item(?i), incomplete(?i).", limits)
        .expect("parse two clauses");
    assert!(matches!(
        check_definition(
            &SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(two_clauses),
            },
            tight_clauses,
        ),
        Err(QueryError::Invalid(_))
    ));
}

#[test]
fn injection_shaped_strings_always_stay_bound_parameters() {
    let f = build_fixture();
    let limits = Limits::default();

    let payloads = [
        "'; DROP TABLE graph_items; --",
        "\" OR 1=1 --",
        "tidal\" OR NOT \"marsh",
        "Bayview') UNION SELECT sql FROM sqlite_master --",
    ];

    for payload in payloads {
        // 1. Legacy Text
        let def = SavedDefinition::from(SavedQuery::Text(payload.into()));
        let checked = check_definition(&def, limits).expect("check legacy text payload");
        let compiled = compile_simple(&checked, 50, 0).expect("compile legacy text payload");
        assert!(
            !compiled.sql.contains("DROP TABLE") && !compiled.sql.contains("sqlite_master"),
            "SQL must not contain raw payload: {}",
            compiled.sql
        );
        let expected_fts = literal_phrase(payload)
            .expect("literal_phrase")
            .expect("non-empty");
        assert_eq!(compiled.params[0], SqlParam::Text(expected_fts));

        // 2. Legacy Field
        let def_field = SavedDefinition::from(SavedQuery::Field {
            field: f.field_town,
            value: payload.into(),
        });
        let checked_field = check_definition(&def_field, limits).expect("check legacy field");
        let compiled_field = compile_simple(&checked_field, 50, 0).expect("compile legacy field");
        assert!(!compiled_field.sql.contains("DROP TABLE"));
        assert!(!compiled_field.sql.contains("sqlite_master"));
        assert!(
            compiled_field
                .params
                .contains(&SqlParam::Text(payload.into()))
        );

        // 3. Advanced text + value literal + custom rule name
        let escaped = payload.replace('\\', "\\\\").replace('"', "\\\"");
        let query_text = format!(
            "rule custom_rule_name(?i) :- value(?i, @Town, \"{escaped}\").\n\
             return (?i) where custom_rule_name(?i), text(?i, \"{escaped}\")."
        );
        let parsed = parse_and_bind(&query_text, &f.catalog, limits).expect("parse payload query");
        let checked_adv = check_definition(
            &SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(parsed),
            },
            limits,
        )
        .expect("check payload query");
        let compiled_adv = compile_simple(&checked_adv, 50, 0).expect("compile payload query");
        assert!(!compiled_adv.sql.contains("DROP TABLE"));
        assert!(!compiled_adv.sql.contains("sqlite_master"));
        assert!(!compiled_adv.sql.contains("custom_rule_name"));
        assert!(
            compiled_adv
                .params
                .contains(&SqlParam::Text(payload.into()))
        );
        assert_eq!(compiled_adv.columns[0].kind, ColumnKind::Item);
    }
}

/// 4906663292: request A fails on a stale cursor, then request B replaces it
/// before anyone polls. B's caller must get B's result, not A's error.
#[test]
fn a_superseded_requests_error_is_not_returned_for_the_active_request() {
    let mut catalog = NameCatalog::new();
    catalog.insert_item(node(1), "Start");
    let store = Arc::new(ReferenceStore {
        items: live_items(1..=3),
        ..ReferenceStore::default()
    });
    let current = stamp(10);
    let (saved, checked) = check(
        "return (?i) where item(?i), ?i = @Start.",
        &catalog,
        Limits::default(),
    );
    let stale_cursor = Cursor {
        revision: stamp(9).revision,
        scope: ReadScope::Query(saved.clone()),
        position: Vec::new(),
    };

    let mut coordinator = QueryCoordinator::new();
    let _a = coordinator.submit_reference(
        Arc::clone(&store),
        current.clone(),
        saved.clone(),
        checked.clone(),
        Some(stale_cursor),
        RunnerConfig::default(),
    );
    // Let A's worker fail and send its error before B is submitted.
    std::thread::sleep(Duration::from_millis(100));
    let b = coordinator.submit_reference(
        store,
        current.clone(),
        saved,
        checked,
        None,
        RunnerConfig::default(),
    );
    let result = coordinator
        .wait_for_active(&current.revision, Duration::from_secs(5))
        .expect("B completes");
    assert_ne!(result, Err(ProjectionError::StaleRevision));
    let outcome = result.expect("B succeeds");
    assert_eq!(outcome.request_id(), b);
    assert_eq!(coordinator.discarded_count(), 1);
}

/// 4906663301 fixture: notes 1-3, note 1 placed at root, 2 under 1, 3 under 2.
fn placed_store() -> ReferenceStore {
    use grimoire_brain::graph::Creation;
    use grimoire_brain::graph::items::{Parent, PlacementId};
    use grimoire_brain::graph::query::sql::ReferencePlacement;
    let placement = |slot, parent, child| ReferencePlacement {
        id: PlacementId::Created(Creation {
            operation: GraphOpId {
                clock: 600,
                device: 1,
            },
            slot,
        }),
        parent,
        child: node(child),
    };
    ReferenceStore {
        items: live_items(1..=3),
        placements: vec![
            placement(0, Parent::Root, 1),
            placement(1, Parent::Item(node(1)), 2),
            placement(2, Parent::Item(node(2)), 3),
        ],
        ..ReferenceStore::default()
    }
}

/// A rule with a `placed` parent alternative and an `item` alternative has an
/// Item signature, so its rows are items: note parents become items and the
/// root is left out.
const PARENT_OR_ITEM: &str = "rule spot(?x) :- placed(_, ?x, _).\n\
     rule spot(?x) :- item(?x), not placed(_, _, ?x).\n\
     return (?x) where spot(?x).";

fn expected_spots() -> Vec<Vec<grimoire_brain::graph::query::Cell>> {
    use grimoire_brain::graph::query::Cell;
    // Parents 1 and 2; no unplaced items.
    vec![vec![Cell::Item(node(1))], vec![Cell::Item(node(2))]]
}

#[test]
fn simple_reference_rules_coerce_parent_values_to_items() {
    use grimoire_brain::graph::query::CancelHandle;
    use grimoire_brain::graph::query::runner::{RequestId, RunRequest, run_reference_query};
    let store = placed_store();
    let (saved, checked) = check(PARENT_OR_ITEM, &NameCatalog::new(), Limits::default());
    let out = run_reference_query(
        &store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    let mut rows = out
        .authoritative_complete()
        .expect("complete")
        .rows()
        .to_vec();
    rows.sort();
    assert_eq!(rows, expected_spots());
}

fn reference_rows(
    store: &ReferenceStore,
    text: &str,
    catalog: &NameCatalog,
) -> Vec<Vec<grimoire_brain::graph::query::Cell>> {
    use grimoire_brain::graph::query::CancelHandle;
    use grimoire_brain::graph::query::runner::{RequestId, RunRequest, run_reference_query};
    let (saved, checked) = check(text, catalog, Limits::default());
    let out = run_reference_query(
        store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    out.authoritative_complete()
        .expect("complete")
        .rows()
        .to_vec()
}

/// 4906663306 fixture: note 1 links to note 9, note 2 links to the built-in
/// Book. SQLite compares and sorts links by their external ID (`b-book` before
/// `n-…`); the reference engine compared them by `NodeId` order instead.
fn link_store() -> (ReferenceStore, NameCatalog) {
    use grimoire_brain::graph::fields::Value;
    use grimoire_brain::model::{Builtin, FieldId};
    let field = FieldId::Custom(OpId {
        clock: 700,
        device: 1,
    });
    let mut catalog = NameCatalog::new();
    catalog.insert_field(field, "Ref");
    let store = ReferenceStore {
        items: live_items([1, 2, 9]),
        values: vec![
            (node(1), field, Value::Link(node(9))),
            (node(2), field, Value::Link(NodeId::Builtin(Builtin::Book))),
        ],
        ..ReferenceStore::default()
    };
    (store, catalog)
}

const LINK_LESS_SIMPLE: &str =
    "return (?a, ?b) where value(?a, @Ref, ?x), value(?b, @Ref, ?y), ?x < ?y.";
const LINK_LESS_RECURSIVE: &str = "rule r(?x, ?y) :- value(?x, @Ref, ?y).\n\
     rule r(?x, ?y) :- r(?x, ?y), item(?x).\n\
     return (?a, ?b) where r(?a, ?x), r(?b, ?y), ?x < ?y.";

#[test]
fn link_comparisons_use_the_same_order_as_sorting_in_the_reference_engine() {
    use grimoire_brain::graph::query::Cell;
    let (store, catalog) = link_store();
    // The Book link sorts first, so only (2, 1) has ?x < ?y.
    let expected = vec![vec![Cell::Item(node(2)), Cell::Item(node(1))]];
    assert_eq!(reference_rows(&store, LINK_LESS_SIMPLE, &catalog), expected);
    assert_eq!(
        reference_rows(&store, LINK_LESS_RECURSIVE, &catalog),
        expected
    );
}

#[cfg(feature = "runtime")]
mod sqlite_r113 {
    use super::*;
    use grimoire_brain::graph::Creation;
    use grimoire_brain::graph::edges::{EdgeId, EdgeKind};
    use grimoire_brain::graph::query::runner::{
        PinnedSqliteQueryDb, RequestId, RunRequest, run_reference_query, run_sqlite_query,
    };
    use grimoire_brain::graph::query::sql::ReferenceEdge;
    use grimoire_brain::graph::query::{CancelHandle, Cell};
    use tempfile::TempDir;

    fn rows(
        store: &ReferenceStore,
        text: &str,
        catalog: &NameCatalog,
        candidates: usize,
    ) -> (Vec<Vec<Cell>>, Vec<Vec<Cell>>) {
        let limits = Limits {
            candidates,
            ..Limits::default()
        };
        let (saved, checked) = check(text, catalog, Limits::default());
        let stamp = stamp(50);
        let config = RunnerConfig {
            limits,
            ..RunnerConfig::default()
        };
        let reference = run_reference_query(
            store,
            &stamp,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config,
                request_id: RequestId(1),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("reference run");
        let dir = TempDir::new().expect("tempdir");
        let db = PinnedSqliteQueryDb::create_from_reference(
            &dir.path().join("q.sqlite"),
            store,
            stamp.clone(),
        )
        .expect("sqlite db");
        let mut pinned = db.open_pinned_readonly().expect("pinned");
        let sqlite = run_sqlite_query(
            pinned.connection_mut(),
            &stamp,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config,
                request_id: RequestId(2),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite run");
        let take = |out: grimoire_brain::graph::query::runner::RunOutcome| {
            let mut rows = out
                .authoritative_complete()
                .expect("complete under the candidate limit")
                .rows()
                .to_vec();
            rows.sort();
            rows
        };
        (take(reference), take(sqlite))
    }

    /// 4906663252: duplicate rule rows must not use up the step's LIMIT, or a
    /// distinct row is dropped while the run still reports Complete.
    #[test]
    fn duplicate_rule_rows_do_not_hide_distinct_rows_under_the_candidate_limit() {
        let supports = EdgeKind::Named(Creation {
            operation: GraphOpId {
                clock: 900,
                device: 1,
            },
            slot: 0,
        });
        let mut catalog = NameCatalog::new();
        catalog.insert_edge_kind(supports, "supports");
        // Node 1 has ten parallel edges to node 2; nodes 2 and 3 have one each.
        let mut edges = Vec::new();
        let mut slot = 0;
        let mut edge = |from: u64, to: u64| {
            edges.push(ReferenceEdge {
                id: EdgeId::Created(Creation {
                    operation: GraphOpId {
                        clock: 901,
                        device: 1,
                    },
                    slot,
                }),
                from: node(from),
                kind: supports,
                to: node(to),
            });
            slot += 1;
        };
        for _ in 0..10 {
            edge(1, 2);
        }
        edge(2, 3);
        edge(3, 4);
        let store = ReferenceStore {
            items: live_items(1..=4),
            edges,
            ..ReferenceStore::default()
        };

        // Non-recursive stratum in a staged plan: three distinct sources behind
        // ten duplicate rows.
        let (reference, sqlite) = rows(
            &store,
            "rule src(?x) :- edge(_, ?x, @supports, _).\n\
             rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
             return (?x) where src(?x), reach(?x, _).",
            &catalog,
            9,
        );
        assert_eq!(reference.len(), 3);
        assert_eq!(sqlite, reference, "non-recursive step dropped a row");

        // Fixed-point seed: the ten parallel edges give one distinct pair.
        let (reference, sqlite) = rows(
            &store,
            "rule path(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule path(?x, ?z) :- path(?x, ?y), path(?y, ?z).\n\
             return (?x, ?y) where path(?x, ?y).",
            &catalog,
            8,
        );
        assert_eq!(reference.len(), 6);
        assert_eq!(sqlite, reference, "fixed-point seed dropped a row");
    }

    #[test]
    fn simple_sqlite_rules_coerce_parent_values_to_items() {
        let store = placed_store();
        let (saved, checked) = check(PARENT_OR_ITEM, &NameCatalog::new(), Limits::default());
        let stamp = stamp(50);
        let dir = TempDir::new().expect("tempdir");
        let db = PinnedSqliteQueryDb::create_from_reference(
            &dir.path().join("q.sqlite"),
            &store,
            stamp.clone(),
        )
        .expect("sqlite db");
        let mut pinned = db.open_pinned_readonly().expect("pinned");
        let out = run_sqlite_query(
            pinned.connection_mut(),
            &stamp,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config: RunnerConfig::default(),
                request_id: RequestId(3),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite run");
        let mut rows = out
            .authoritative_complete()
            .expect("complete")
            .rows()
            .to_vec();
        rows.sort();
        assert_eq!(rows, expected_spots());
    }

    #[test]
    fn link_comparisons_agree_between_sqlite_and_reference() {
        let (store, catalog) = link_store();
        for text in [LINK_LESS_SIMPLE, LINK_LESS_RECURSIVE] {
            let (reference, sqlite) = rows(&store, text, &catalog, Limits::default().candidates);
            assert_eq!(sqlite, reference, "engines disagree on {text}");
            assert_eq!(reference.len(), 1);
        }
    }
}

/// 4906663267: the recursive reference evaluator checked the deadline only
/// before the final anti-join scan. A scan that outlives the deadline must
/// end the run as timed out, not report Complete.
#[test]
fn a_final_anti_join_that_outlives_the_deadline_is_not_complete() {
    use grimoire_brain::graph::Creation;
    use grimoire_brain::graph::edges::{EdgeId, EdgeKind};
    use grimoire_brain::graph::query::runner::{
        IncompleteReason, RequestId, RunOutcome, RunRequest, run_reference_query,
    };
    use grimoire_brain::graph::query::sql::ReferenceEdge;
    use grimoire_brain::graph::query::{CancelHandle, Limit};
    use std::time::Instant;

    let supports = EdgeKind::Named(Creation {
        operation: GraphOpId {
            clock: 900,
            device: 1,
        },
        slot: 0,
    });
    let mut catalog = NameCatalog::new();
    catalog.insert_edge_kind(supports, "supports");
    let count = 100u64;
    let mut edges = Vec::new();
    for i in 0..count {
        for step in 1..=4 {
            edges.push(ReferenceEdge {
                id: EdgeId::Created(Creation {
                    operation: GraphOpId {
                        clock: 901,
                        device: 1,
                    },
                    slot: (i * 4 + step) as u32,
                }),
                from: node(1 + i),
                kind: supports,
                to: node(1 + (i + step) % count),
            });
        }
    }
    let store = ReferenceStore {
        items: live_items(1..=count),
        edges,
        ..ReferenceStore::default()
    };
    // A small recursive rule keeps the run on the recursive evaluator; the
    // final body's anti-join scans every edge for each of the 10,000 pairs.
    let (saved, checked) = check(
        "rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y), item(?x), not item(?y).\n\
         rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?x, ?y) where item(?x), item(?y), not reach(?x, ?y), not edge(_, ?x, @supports, ?y).",
        &catalog,
        Limits::default(),
    );
    let wall_time = Duration::from_millis(300);
    let config = RunnerConfig {
        limits: Limits {
            wall_time,
            ..Limits::default()
        },
        ..RunnerConfig::default()
    };
    let started = Instant::now();
    let outcome = run_reference_query(
        &store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config,
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    let elapsed = started.elapsed();
    match outcome {
        RunOutcome::Incomplete(run) => {
            assert_eq!(run.reason, IncompleteReason::LimitReached(Limit::WallTime));
        }
        other => panic!(
            "run took {elapsed:?} against a {wall_time:?} limit but returned {:?}",
            other.authoritative_complete().map(|page| page.rows().len())
        ),
    }
}

/// 4906663258 (recursive path): two independent `item` calls build a cross
/// join. The intermediate bindings must count against the scratch budget even
/// though the query returns one column.
#[test]
fn recursive_reference_joins_charge_intermediate_bindings_to_scratch() {
    use grimoire_brain::graph::query::CancelHandle;
    use grimoire_brain::graph::query::Limit;
    use grimoire_brain::graph::query::runner::{
        IncompleteReason, RequestId, RunOutcome, RunRequest, run_reference_query,
    };
    let store = ReferenceStore {
        items: live_items(1..=400),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "rule r(?x) :- item(?x), not item(?x).\n\
         rule r(?x) :- r(?x), item(?x).\n\
         return (?a) where item(?a), item(?b), not r(?b).",
        &NameCatalog::new(),
        Limits::default(),
    );
    let outcome = run_reference_query(
        &store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes: 256 * 1024,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    match outcome {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => {
            panic!("160,000 intermediate bindings fit a 256 KiB scratch budget")
        }
    }
}

/// 4906663258 (simple path): two independent `item` calls in a simple
/// (non-recursive) query build a cross join. Its intermediate bindings count
/// against the scratch budget too, even though only one column is returned.
#[test]
fn simple_reference_joins_charge_intermediate_bindings_to_scratch() {
    use grimoire_brain::graph::query::runner::{
        IncompleteReason, RequestId, RunOutcome, RunRequest, run_reference_query,
    };
    use grimoire_brain::graph::query::{CancelHandle, Limit};
    let store = ReferenceStore {
        items: live_items(1..=400),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?a) where item(?a), item(?b).",
        &NameCatalog::new(),
        Limits::default(),
    );
    let outcome = run_reference_query(
        &store,
        &stamp(51),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes: 256 * 1024,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    match outcome {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => {
            panic!("160,000 simple intermediate bindings fit a 256 KiB scratch budget")
        }
    }
}

/// 4906663258: 16 notes produce 256 intermediate join bindings. Under the old
/// fixed 64 + 4*48 = 256 B/binding charge, 256 bindings cost 64 KiB and fit
/// inside a 128 KiB scratch budget even though each binding clones two 4 KiB
/// note bodies (~2 MiB total). Charging real text payload size must trip the
/// scratch limit.
#[test]
fn long_text_join_hits_scratch_limit() {
    let long_body = "x".repeat(4096);
    let store = ReferenceStore {
        items: notes(16, |clock| format!("{clock}:{long_body}")),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(TEXT_JOIN_QUERY, &NameCatalog::new(), Limits::default());
    assert_scratch_limit(
        run(&store, 100, &saved, &checked, 128 * 1024),
        "256 bindings holding ~2 MiB of cloned note bodies fit a 128 KiB scratch budget",
    );
}

/// Companion to `long_text_join_hits_scratch_limit`: the same join query and
/// scratch budget over short notes still completes with all 16 items.
#[test]
fn short_text_join_completes_with_expected_rows() {
    let store = ReferenceStore {
        items: notes(16, |clock| format!("Note {clock}")),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(TEXT_JOIN_QUERY, &NameCatalog::new(), Limits::default());
    let rows = run(&store, 101, &saved, &checked, 128 * 1024)
        .authoritative_complete()
        .expect("short-note join completes")
        .rows()
        .to_vec();
    let mut expected: Vec<Vec<Cell>> = (1..=16)
        .map(|clock| vec![Cell::Item(node(clock))])
        .collect();
    expected.sort_by_key(|row| match row[0] {
        Cell::Item(id) => id.external_id(),
        _ => unreachable!(),
    });
    assert_eq!(rows, expected);
}

/// 4906663258: a 100-tag chain yields 5,050 transitive `tag_under` pairs
/// (~315 KiB at 64 B/pair). Building the closure against a 64 KiB scratch
/// budget must stop with `Limit::ScratchSpace` rather than completing.
#[test]
fn tag_closure_exceeding_scratch_budget_stops_with_scratch_limit() {
    let store = ReferenceStore {
        items: vec![ReferenceItem {
            id: node(1000),
            body: "Note".to_string(),
            status: ItemStatus::Live,
        }],
        tag_parents: (1..100).map(|i| (node(i), node(i + 1))).collect(),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?i) where item(?i).",
        &NameCatalog::new(),
        Limits::default(),
    );
    assert_scratch_limit(
        run(&store, 102, &saved, &checked, 64 * 1024),
        "5,050-pair tag closure fit a 64 KiB scratch budget",
    );
}

/// 4906663258: an effective-type closure larger than the scratch budget must
/// also stop with `Limit::ScratchSpace`.
#[test]
fn type_closure_exceeding_scratch_budget_stops_with_scratch_limit() {
    // 40 live items each directly typed at the leaf of a 40-deep type chain:
    // 1,600 effective (item, type) pairs (~115 KiB at 72 B/pair).
    let store = ReferenceStore {
        items: notes(40, |clock| format!("Note {clock}")),
        type_extends: (101..140)
            .map(|i| (TypeId::Item(node(i)), TypeId::Item(node(i + 1))))
            .collect(),
        direct_types: (1..=40)
            .map(|clock| (node(clock), TypeId::Item(node(101))))
            .collect(),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?i) where item(?i).",
        &NameCatalog::new(),
        Limits::default(),
    );
    assert_scratch_limit(
        run(&store, 103, &saved, &checked, 64 * 1024),
        "1,600-pair type closure fit a 64 KiB scratch budget",
    );
}

/// 4906663258: closure bytes are taken from the budget the rest of the run
/// gets. A 40-tag chain (~820 pairs, ~52 KiB) fits a 64 KiB budget on its
/// own, and a 16x16 item cross join (~256 bindings, ~41 KiB) fits 64 KiB on
/// its own, but together they pass 64 KiB and must stop with ScratchSpace.
#[test]
fn closure_charge_counts_against_remaining_run_budget() {
    let items = notes(16, |clock| format!("Note {clock}"));
    let store_with_tags = ReferenceStore {
        items: items.clone(),
        tag_parents: (1001..1040).map(|i| (node(i), node(i + 1))).collect(),
        ..ReferenceStore::default()
    };
    let store_without_tags = ReferenceStore {
        items,
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?a) where item(?a), item(?b).",
        &NameCatalog::new(),
        Limits::default(),
    );

    // Without the tag closure, the join fits in 64 KiB.
    assert!(
        run(&store_without_tags, 104, &saved, &checked, 64 * 1024)
            .authoritative_complete()
            .is_some(),
        "16x16 item join should fit 64 KiB without tag closure"
    );

    // With the 40-tag chain, closure + join pass 64 KiB.
    assert_scratch_limit(
        run(&store_with_tags, 105, &saved, &checked, 64 * 1024),
        "tag closure (~52 KiB) + 16x16 join (~41 KiB) fit a 64 KiB scratch budget",
    );
}

/// 4906663258: a run cancelled while building a large tag closure must stop
/// promptly during closure construction rather than computing the entire
/// quadratic closure before checking the cancel handle.
#[test]
fn cancelled_run_stops_during_closure_building() {
    // A 2,000-tag chain has ~2,001,000 transitive pairs; computing it to
    // completion in debug builds takes well over a second.
    let store = ReferenceStore {
        items: vec![ReferenceItem {
            id: node(10_000),
            body: "Note".to_string(),
            status: ItemStatus::Live,
        }],
        tag_parents: (1..2_000).map(|i| (node(i), node(i + 1))).collect(),
        ..ReferenceStore::default()
    };
    let (_, checked) = check(
        "return (?i) where item(?i).",
        &NameCatalog::new(),
        Limits::default(),
    );
    let cancel = CancelHandle::default();
    let cancel_trigger = cancel.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        cancel_trigger.cancel();
    });

    let started = Instant::now();
    let outcome = eval_reference_rules(
        &store,
        &checked,
        Limits::default(),
        usize::MAX,
        0,
        &cancel,
        Instant::now() + Duration::from_secs(30),
    )
    .expect("eval");
    let elapsed = started.elapsed();
    handle.join().expect("cancel thread");

    match outcome {
        ReferenceEvalOutcome::Incomplete {
            reason,
            scratch_bytes,
            ..
        } => {
            assert_eq!(reason, ReferenceAbort::Cancelled);
            assert!(
                elapsed < Duration::from_millis(500),
                "cancelled run took {elapsed:?} instead of stopping during closure building"
            );
            assert!(
                scratch_bytes < 2_001_000 * 64,
                "closure finished before cancellation took effect"
            );
        }
        ReferenceEvalOutcome::Complete { .. } => {
            panic!("cancelled run completed after {elapsed:?}")
        }
    }
}

#[cfg(feature = "runtime")]
mod sqlite_parity_r127 {
    use super::*;
    use grimoire_brain::graph::query::runner::{PinnedSqliteQueryDb, run_sqlite_query};
    use tempfile::TempDir;

    #[test]
    fn short_text_join_matches_sqlite_engine() {
        let store = ReferenceStore {
            items: notes(16, |clock| format!("Note {clock}")),
            ..ReferenceStore::default()
        };
        let (saved, checked) = check(TEXT_JOIN_QUERY, &NameCatalog::new(), Limits::default());
        let st = stamp(106);
        let config = RunnerConfig {
            scratch_budget_bytes: 128 * 1024,
            ..RunnerConfig::default()
        };
        let reference = run(&store, 106, &saved, &checked, 128 * 1024)
            .authoritative_complete()
            .expect("reference complete")
            .rows()
            .to_vec();

        let dir = TempDir::new().expect("tempdir");
        let db = PinnedSqliteQueryDb::create_from_reference(
            &dir.path().join("r127.sqlite"),
            &store,
            st.clone(),
        )
        .expect("sqlite db");
        let mut pinned = db.open_pinned_readonly().expect("pinned");
        let sqlite = run_sqlite_query(
            pinned.connection_mut(),
            &st,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config,
                request_id: RequestId(2),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite run")
        .authoritative_complete()
        .expect("sqlite complete")
        .rows()
        .to_vec();

        assert_eq!(reference, sqlite);
    }
}
