use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

use chrono::NaiveDate;
use grimoire_brain::graph::edges::{Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord};
use grimoire_brain::graph::fields::{
    Cardinality, Choice, ChoiceId, FieldBinding, FieldDefinition, FieldEntry, FiniteNumber,
    Restrictions, StoredValue, Validation, Value, ValueKind,
};
use grimoire_brain::graph::items::{
    Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position,
};
use grimoire_brain::graph::markdown::{
    CreatedFileIdentity, ExportError, ExportOptions, ExportSink, ExportSupplement, FsExportSink,
    INDEX_FILENAME, SourceCitation, UNFILED_FILENAME, anchor_id, export_markdown,
    export_markdown_with_options, export_markdown_with_sink, latest_markdown_export,
};
use grimoire_brain::graph::projection::{
    Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead, Projection, ReadRevision,
    ReferenceProjection, Revision,
};
use grimoire_brain::graph::query::{CancelHandle, SavedDefinition};
use grimoire_brain::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TypeDefinition, TypeId,
};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId, Version};
use grimoire_brain::model::{FieldId, NodeId, OpId};
use grimoire_brain::schema::SavedQuery;
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn note(clock: u64, device: u64) -> NodeId {
    NodeId::Note(OpId { clock, device })
}

fn graph_op(clock: u64, device: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn creation(clock: u64, device: u64, slot: u32) -> Creation {
    Creation {
        operation: graph_op(clock, device),
        slot,
    }
}

fn op_id(clock: u64, device: u64) -> OperationId {
    OperationId::Graph(graph_op(clock, device))
}

fn base_revision(library: u64, clocks: &[u64]) -> Revision {
    Revision {
        library: LibraryId(library),
        frontier: clocks.iter().map(|&c| op_id(c, 1)).collect(),
        schema: GRAPH_PROJECTION_SCHEMA,
    }
}

fn live_item_change(id: NodeId, body: &str) -> FactChange {
    FactChange::Item(
        id,
        Some(ItemRead {
            status: ItemStatus::Live,
            item: Some(Item {
                id,
                lifecycle: Lifecycle::Live,
                body: body.to_owned(),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn unfiled_item_change(id: NodeId, body: &str) -> FactChange {
    FactChange::Item(
        id,
        Some(ItemRead {
            status: ItemStatus::Unfiled,
            item: Some(Item {
                id,
                lifecycle: Lifecycle::Live,
                body: body.to_owned(),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn deleted_item_change(id: NodeId, body: &str) -> FactChange {
    FactChange::Item(
        id,
        Some(ItemRead {
            status: ItemStatus::Deleted,
            item: Some(Item {
                id,
                lifecycle: Lifecycle::Removed,
                body: body.to_owned(),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn placement_change(id: PlacementId, child: NodeId, parent: Parent, rank: u64) -> FactChange {
    FactChange::Placement(
        id,
        Some(Placement {
            id,
            child,
            position: Position {
                parent,
                after: None,
                order: OrderKey(vec![rank]),
            },
            lifecycle: Lifecycle::Live,
        }),
    )
}

fn edge_change(
    id: EdgeId,
    from: NodeId,
    to: NodeId,
    kind: EdgeKind,
    details: Option<&str>,
) -> FactChange {
    FactChange::Edge(
        id,
        Some(EdgeRecord {
            edge: Edge {
                id,
                from,
                to,
                kind,
                details: details.map(str::to_owned),
                lifecycle: Lifecycle::Live,
            },
            alternatives: EdgeAlternatives::default(),
        }),
    )
}

fn apply(projection: &mut ReferenceProjection, next_clock: u64, changes: Vec<FactChange>) {
    let from = projection.open_read().map(|r| r.stamp().revision.clone());
    assert!(from.is_ok());
    if let Ok(from) = from {
        let mut frontier = from.frontier.clone();
        frontier.insert(op_id(next_clock, 1));
        let to = Revision {
            library: from.library,
            frontier,
            schema: from.schema,
        };
        let result = projection.apply_delta(&Delta { from, to, changes });
        assert!(result.is_ok(), "apply_delta failed: {result:?}");
    }
}

fn latest_dir(chosen: &Path) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    latest_markdown_export(chosen)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing LATEST.txt").into())
}

fn snapshot_dir(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>, io::Error> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let data = fs::read(entry.path())?;
        files.insert(name, data);
    }
    Ok(files)
}

fn assert_no_staging_leftovers(dir: &Path) -> TestResult {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".staging-")
                && !name.contains(".previous-")
                && !name.starts_with("LATEST.txt.tmp-"),
            "unexpected temporary entry left behind: {name}"
        );
    }
    Ok(())
}

#[test]
fn stable_anchors_survive_rename_and_handle_filename_collisions() -> TestResult {
    let mut proj = ReferenceProjection::new(base_revision(1, &[]));
    let page_a = note(1, 1);
    let page_b = note(2, 1);
    let child = note(3, 1);
    let today = NodeId::Today(NaiveDate::from_ymd_opt(2026, 12, 11).ok_or("valid test date")?);

    apply(
        &mut proj,
        1,
        vec![
            live_item_change(page_a, "Field Notes\nIntro paragraph."),
            live_item_change(page_b, "Field Notes"),
            live_item_change(child, "Marsh salinity reading"),
            live_item_change(today, "Daily log entry"),
            placement_change(PlacementId::Legacy(page_a), page_a, Parent::Root, 1),
            placement_change(PlacementId::Legacy(page_b), page_b, Parent::Root, 2),
            placement_change(PlacementId::Legacy(today), today, Parent::Root, 3),
            placement_change(PlacementId::Legacy(child), child, Parent::Item(page_a), 1),
        ],
    );

    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    let cancel = CancelHandle::default();

    let read1 = proj.open_read()?;
    let report1 = export_markdown(&read1, &out, &cancel)?;
    assert_eq!(report1.canonical_items, 4);
    assert_eq!(report1.shared_references, 0);
    let published1 = latest_dir(&out)?;
    assert_eq!(report1.published_dir, published1);

    // Readable filenames with collision disambiguation.
    let page_a_file = published1.join("field-notes.md");
    let page_b_file = published1.join(format!("field-notes-{}.md", page_b.external_id()));
    let today_file = published1.join("2026-12-11.md");
    assert!(page_a_file.is_file());
    assert!(page_b_file.is_file());
    assert!(today_file.is_file());
    assert!(published1.join(INDEX_FILENAME).is_file());

    let anchor_a = format!("<a id=\"{}\"></a>", anchor_id(page_a));
    let anchor_child = format!("<a id=\"{}\"></a>", anchor_id(child));
    let content_a1 = fs::read_to_string(&page_a_file)?;
    assert!(content_a1.contains(&anchor_a));
    assert!(content_a1.contains(&anchor_child));
    assert!(content_a1.contains("Intro paragraph."));

    // Rename page_a and child; export again and prove stable anchors survive.
    apply(
        &mut proj,
        2,
        vec![
            live_item_change(page_a, "Estuary Observations\nIntro paragraph."),
            live_item_change(child, "Updated salinity reading"),
        ],
    );

    let read2 = proj.open_read()?;
    let report2 = export_markdown(&read2, &out, &cancel)?;
    assert_eq!(report2.canonical_items, 4);
    let published2 = latest_dir(&out)?;
    assert_eq!(report2.published_dir, published2);

    let renamed_file = published2.join("estuary-observations.md");
    assert!(renamed_file.is_file());
    assert!(
        !published2
            .join(format!("field-notes-{}.md", page_b.external_id()))
            .exists(),
        "page_b should now claim uncollided field-notes.md"
    );
    assert!(published2.join("field-notes.md").is_file());

    let content_a2 = fs::read_to_string(&renamed_file)?;
    assert!(content_a2.contains(&anchor_a));
    assert!(content_a2.contains(&anchor_child));
    assert!(content_a2.contains("Updated salinity reading"));
    assert_no_staging_leftovers(tmp.path())?;
    assert_no_staging_leftovers(&out)?;
    Ok(())
}

#[test]
fn shared_blocks_render_once_and_diamond_dag_does_not_expand_routes() -> TestResult {
    let mut proj = ReferenceProjection::new(base_revision(2, &[]));
    let page_a = note(1, 1);
    let page_b = note(2, 1);
    let shared = note(3, 1);
    let shared_child = note(4, 1);

    apply(
        &mut proj,
        1,
        vec![
            live_item_change(page_a, "Interviews"),
            live_item_change(page_b, "Chapter One"),
            live_item_change(shared, "Harbor biologist quote"),
            live_item_change(shared_child, "Follow-up measurement"),
            placement_change(PlacementId::Legacy(page_a), page_a, Parent::Root, 1),
            placement_change(PlacementId::Legacy(page_b), page_b, Parent::Root, 2),
            placement_change(
                PlacementId::Created(creation(1, 1, 1)),
                shared,
                Parent::Item(page_a),
                1,
            ),
            placement_change(
                PlacementId::Created(creation(1, 1, 2)),
                shared,
                Parent::Item(page_b),
                1,
            ),
            placement_change(
                PlacementId::Created(creation(1, 1, 3)),
                shared_child,
                Parent::Item(shared),
                1,
            ),
        ],
    );

    let tmp = TempDir::new()?;
    let out = tmp.path().join("shared-export");
    let cancel = CancelHandle::default();

    let read = proj.open_read()?;
    let report = export_markdown(&read, &out, &cancel)?;
    assert_eq!(report.canonical_items, 4);
    assert_eq!(report.shared_references, 1);

    let published = latest_dir(&out)?;
    assert_eq!(report.published_dir, published);
    let page_a_md = fs::read_to_string(published.join("interviews.md"))?;
    let page_b_md = fs::read_to_string(published.join("chapter-one.md"))?;

    let shared_anchor = format!("<a id=\"{}\"></a>", anchor_id(shared));
    let child_anchor = format!("<a id=\"{}\"></a>", anchor_id(shared_child));

    // Canonical definition and child subtree live in interviews.md only.
    assert_eq!(page_a_md.matches(&shared_anchor).count(), 1);
    assert_eq!(page_a_md.matches(&child_anchor).count(), 1);

    // chapter-one.md references the shared block without duplicating its anchor or children.
    assert_eq!(page_b_md.matches(&shared_anchor).count(), 0);
    assert_eq!(page_b_md.matches(&child_anchor).count(), 0);
    assert!(
        page_b_md.contains(&format!(
            "[Harbor biologist quote](interviews.md#{})",
            anchor_id(shared)
        )),
        "expected cross-file link to shared block, got:\n{page_b_md}"
    );

    // Exponential diamond DAG: 24 layers => 2^24 (~16.7 million) distinct paths.
    let mut dag_proj = ReferenceProjection::new(base_revision(3, &[]));
    let root = note(1, 1);
    let mut changes = vec![
        live_item_change(root, "Diamond Root"),
        placement_change(PlacementId::Legacy(root), root, Parent::Root, 1),
    ];
    let mut prev_layer = vec![root];
    let mut next_clock = 2u64;
    let mut slot = 1u32;

    for layer in 0..24u32 {
        let left = note(next_clock, 1);
        next_clock += 1;
        let right = note(next_clock, 1);
        next_clock += 1;
        changes.push(live_item_change(left, &format!("Layer {layer} Left")));
        changes.push(live_item_change(right, &format!("Layer {layer} Right")));

        for &parent in &prev_layer {
            changes.push(placement_change(
                PlacementId::Created(creation(10, 1, slot)),
                left,
                Parent::Item(parent),
                1,
            ));
            slot += 1;
            changes.push(placement_change(
                PlacementId::Created(creation(10, 1, slot)),
                right,
                Parent::Item(parent),
                2,
            ));
            slot += 1;
        }
        prev_layer = vec![left, right];
    }
    apply(&mut dag_proj, 1, changes);

    let dag_out = tmp.path().join("diamond-export");
    let dag_read = dag_proj.open_read()?;
    let dag_report = export_markdown(&dag_read, &dag_out, &cancel)?;
    // 1 root + 24 * 2 = 49 distinct items, each rendered canonically once.
    assert_eq!(dag_report.canonical_items, 49);
    // Every layer after layer 0 has 2 parents * 2 children = 4 placements, 2 canonical + 2 shared.
    assert_eq!(dag_report.shared_references, 46);

    let dag_published = latest_dir(&dag_out)?;
    assert_eq!(dag_report.published_dir, dag_published);
    let dag_md = fs::read_to_string(dag_published.join("diamond-root.md"))?;
    assert_eq!(dag_md.matches("<a id=\"").count(), 49);
    Ok(())
}

#[test]
fn cyclic_links_and_cyclic_placements_export_without_expanding_every_route() -> TestResult {
    let mut proj = ReferenceProjection::new(base_revision(4, &[]));
    let a = note(1, 1);
    let b = note(2, 1);
    let c = note(3, 1);

    let supports_kind = creation(1, 1, 10);
    let contradicts_kind = creation(1, 1, 11);

    apply(
        &mut proj,
        1,
        vec![
            live_item_change(a, "Claim A"),
            live_item_change(b, "Claim B"),
            live_item_change(c, "Claim C"),
            placement_change(PlacementId::Legacy(a), a, Parent::Root, 1),
            placement_change(PlacementId::Legacy(b), b, Parent::Item(a), 1),
            placement_change(PlacementId::Legacy(c), c, Parent::Item(b), 1),
            // Defensive placement cycle back from C -> A.
            placement_change(
                PlacementId::Created(creation(1, 1, 99)),
                a,
                Parent::Item(c),
                1,
            ),
            // Cyclic edges: A -> B -> C -> A, plus self-loop A -> A, plus parallel edge A -> B.
            edge_change(
                EdgeId::Legacy { from: a, to: b },
                a,
                b,
                EdgeKind::Plain,
                None,
            ),
            edge_change(
                EdgeId::Created(creation(1, 1, 20)),
                a,
                b,
                EdgeKind::Named(supports_kind),
                Some("field data"),
            ),
            edge_change(
                EdgeId::Created(creation(1, 1, 21)),
                b,
                c,
                EdgeKind::Named(contradicts_kind),
                None,
            ),
            edge_change(
                EdgeId::Created(creation(1, 1, 22)),
                c,
                a,
                EdgeKind::Named(supports_kind),
                Some("closes loop"),
            ),
            edge_change(
                EdgeId::Created(creation(1, 1, 23)),
                a,
                a,
                EdgeKind::Plain,
                Some("self reference"),
            ),
        ],
    );

    let mut supplement = ExportSupplement::default();
    supplement
        .named_kinds
        .insert(supports_kind, "supports".to_owned());
    supplement
        .named_kinds
        .insert(contradicts_kind, "contradicts".to_owned());

    let tmp = TempDir::new()?;
    let out = tmp.path().join("cyclic-export");
    let cancel = CancelHandle::default();

    let read = proj.open_read()?;
    let report =
        export_markdown_with_options(&read, &out, &ExportOptions::default(), &supplement, &cancel)?;

    assert_eq!(report.canonical_items, 3);
    assert_eq!(report.edges_rendered, 5);
    assert_eq!(report.cycles_broken, 1);

    let published = latest_dir(&out)?;
    assert_eq!(report.published_dir, published);
    let md = fs::read_to_string(published.join("claim-a.md"))?;
    assert_eq!(md.matches("<a id=\"").count(), 3);
    assert!(md.contains(&format!(
        "supports: [Claim B](#{}) (field data)",
        anchor_id(b)
    )));
    assert!(md.contains(&format!("contradicts: [Claim C](#{})", anchor_id(c))));
    assert!(md.contains(&format!(
        "supports: [Claim A](#{}) (closes loop)",
        anchor_id(a)
    )));
    assert!(md.contains(&format!(
        "Link: [Claim A](#{}) (self reference)",
        anchor_id(a)
    )));
    assert!(md.contains(&format!(
        "See [Claim A](#{}) (cyclic placement)",
        anchor_id(a)
    )));
    Ok(())
}

#[test]
fn exports_fields_sources_unfiled_and_unresolved_targets() -> TestResult {
    let mut proj = ReferenceProjection::new(base_revision(5, &[]));
    let page = note(1, 1);
    let capture = note(2, 1);
    let unfiled_root = note(3, 1);
    let unfiled_child = note(4, 1);
    let deleted_target = note(5, 1);
    let missing_target = note(6, 1);
    let type_node = note(7, 1);
    let tag_node = note(8, 1);

    let date_field = FieldId::Graph(creation(1, 1, 1));
    let rating_field = FieldId::Graph(creation(1, 1, 2));
    let status_field = FieldId::Graph(creation(1, 1, 3));
    let retired_choice = ChoiceId::Created(creation(1, 1, 4));
    let interview_type = TypeId::Item(type_node);

    let interview_date = NaiveDate::from_ymd_opt(2026, 5, 14).ok_or("valid date")?;
    let rating = FiniteNumber::try_from(4.5).map_err(io::Error::other)?;

    apply(
        &mut proj,
        1,
        vec![
            live_item_change(page, "Research Log"),
            live_item_change(capture, "Tidal marsh capture"),
            unfiled_item_change(unfiled_root, "Stray thought"),
            live_item_change(unfiled_child, "Nested under stray thought"),
            deleted_item_change(deleted_target, "Old draft"),
            live_item_change(type_node, "Interview"),
            live_item_change(tag_node, "Estuary"),
            placement_change(PlacementId::Legacy(page), page, Parent::Root, 1),
            placement_change(PlacementId::Legacy(capture), capture, Parent::Item(page), 1),
            placement_change(
                PlacementId::Legacy(unfiled_child),
                unfiled_child,
                Parent::Item(unfiled_root),
                1,
            ),
            FactChange::Type(
                interview_type,
                Some(TypeDefinition {
                    id: interview_type,
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Tag(
                tag_node,
                Some(TagDefinition {
                    id: tag_node,
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Assignment(
                RelationId::Created(creation(1, 1, 5)),
                Some(Assignment {
                    id: RelationId::Created(creation(1, 1, 5)),
                    relation: Relation::TypeMembership {
                        item: capture,
                        member_of: interview_type,
                    },
                    observed_additions: BTreeSet::from([op_id(1, 1)]),
                    presence: vec![Version {
                        origin: op_id(1, 1),
                        value: true,
                    }],
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Field(
                date_field,
                Some(FieldDefinition {
                    id: date_field,
                    name: "Interview Date".to_owned(),
                    kind: ValueKind::Date,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Field(
                rating_field,
                Some(FieldDefinition {
                    id: rating_field,
                    name: "Confidence".to_owned(),
                    kind: ValueKind::Number,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Field(
                status_field,
                Some(FieldDefinition {
                    id: status_field,
                    name: "Status".to_owned(),
                    kind: ValueKind::Choice,
                    restrictions: Restrictions::default(),
                    choices: vec![Choice {
                        id: retired_choice.clone(),
                        label: "Archived Draft".to_owned(),
                        lifecycle: Lifecycle::Removed,
                    }],
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Binding(
                interview_type,
                date_field,
                Some(FieldBinding {
                    owner: interview_type,
                    field: date_field,
                    cardinality: Cardinality::One,
                    essential: true,
                    shown: true,
                    restrictions: Restrictions::default(),
                }),
            ),
            FactChange::Entry(
                grimoire_brain::graph::fields::EntryId::Created(creation(1, 1, 6)),
                Some(FieldEntry {
                    id: grimoire_brain::graph::fields::EntryId::Created(creation(1, 1, 6)),
                    item: capture,
                    field: date_field,
                    versions: vec![Version {
                        origin: op_id(1, 1),
                        value: Some(StoredValue {
                            typed: Some(Value::Date(interview_date)),
                            original: Some("2026-05-14".to_owned()),
                        }),
                    }],
                }),
            ),
            FactChange::FieldValidation(
                capture,
                date_field,
                Some(Validation {
                    agreed: vec![Value::Date(interview_date)],
                    diagnostics: Vec::new(),
                }),
            ),
            FactChange::FieldValidation(
                capture,
                rating_field,
                Some(Validation {
                    agreed: vec![Value::Number(rating)],
                    diagnostics: Vec::new(),
                }),
            ),
            FactChange::FieldValidation(
                capture,
                status_field,
                Some(Validation {
                    agreed: vec![Value::Choice(retired_choice)],
                    diagnostics: Vec::new(),
                }),
            ),
            edge_change(
                EdgeId::Legacy {
                    from: capture,
                    to: deleted_target,
                },
                capture,
                deleted_target,
                EdgeKind::Plain,
                None,
            ),
            edge_change(
                EdgeId::Legacy {
                    from: capture,
                    to: missing_target,
                },
                capture,
                missing_target,
                EdgeKind::Plain,
                None,
            ),
        ],
    );

    let mut supplement = ExportSupplement::default();
    supplement.unfiled_roots.push(unfiled_root);
    supplement.tags.insert(capture, vec![tag_node]);
    supplement.sources.insert(
        capture,
        SourceCitation {
            title: Some("Salt Marsh Ecology".to_owned()),
            author: Some("R. Mercer".to_owned()),
            issued: Some("2024".to_owned()),
            edition: Some("2nd ed.".to_owned()),
            locator: Some("p. 42".to_owned()),
            quote: Some("Spartina roots stabilize the upper bank.".to_owned()),
            unavailable_reason: None,
        },
    );
    supplement
        .last_known_titles
        .insert(deleted_target, "Old draft".to_owned());
    supplement.saved_queries.insert(
        page,
        SavedDefinition::from(SavedQuery::Text("tidal marsh".to_owned())),
    );

    let tmp = TempDir::new()?;
    let out = tmp.path().join("rich-export");
    let cancel = CancelHandle::default();

    let read = proj.open_read()?;
    let report =
        export_markdown_with_options(&read, &out, &ExportOptions::default(), &supplement, &cancel)?;

    assert_eq!(report.canonical_items, 4);
    assert_eq!(report.unfiled_items, 2);
    assert_eq!(report.unresolved_targets, 2);

    let published = latest_dir(&out)?;
    assert_eq!(report.published_dir, published);
    let page_md = fs::read_to_string(published.join("research-log.md"))?;
    assert!(page_md.contains("Tag: Estuary"));
    assert!(page_md.contains("Types: Interview"));
    assert!(page_md.contains("Interview Date: 2026-05-14"));
    assert!(page_md.contains("Confidence: 4.5"));
    assert!(page_md.contains("Status: Archived Draft"));
    assert!(page_md.contains("Source: R. Mercer, Salt Marsh Ecology, (2024), 2nd ed., p. 42"));
    assert!(page_md.contains("> Spartina roots stabilize the upper bank."));
    assert!(page_md.contains(&format!(
        "Unresolved target: \"Old draft\" ({}, deleted)",
        deleted_target.external_id()
    )));
    assert!(page_md.contains(&format!(
        "Unresolved target: {} (missing)",
        missing_target.external_id()
    )));
    assert!(page_md.contains("Saved query:"));

    let unfiled_md = fs::read_to_string(published.join(UNFILED_FILENAME))?;
    assert!(unfiled_md.contains("# Unfiled"));
    assert!(unfiled_md.contains(&format!(
        "<a id=\"{}\"></a>Stray thought",
        anchor_id(unfiled_root)
    )));
    assert!(unfiled_md.contains(&format!(
        "<a id=\"{}\"></a>Nested under stray thought",
        anchor_id(unfiled_child)
    )));
    Ok(())
}

struct CancelAfterFirstWriteSink {
    writes: usize,
    cancel: CancelHandle,
    inner: FsExportSink,
}

impl ExportSink for CancelAfterFirstWriteSink {
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        let (created, res) = self.inner.write_file(dir, filename, contents);
        if let Err(err) = res {
            return (created, Err(err));
        }
        self.writes += 1;
        if self.writes == 1 {
            self.cancel.cancel();
        }
        (created, Ok(()))
    }
}

struct FailOnNthWriteSink {
    fail_on: usize,
    writes: usize,
    inner: FsExportSink,
}

impl ExportSink for FailOnNthWriteSink {
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        self.writes += 1;
        if self.writes == self.fail_on {
            return (
                None,
                Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "injected write failure",
                )),
            );
        }
        self.inner.write_file(dir, filename, contents)
    }
}

#[test]
fn cancellation_and_injected_write_failure_preserve_prior_complete_output() -> TestResult {
    let mut proj = ReferenceProjection::new(base_revision(6, &[]));
    let page1 = note(1, 1);
    let page2 = note(2, 1);

    apply(
        &mut proj,
        1,
        vec![
            live_item_change(page1, "First Page\nVersion one."),
            live_item_change(page2, "Second Page\nVersion one."),
            placement_change(PlacementId::Legacy(page1), page1, Parent::Root, 1),
            placement_change(PlacementId::Legacy(page2), page2, Parent::Root, 2),
        ],
    );

    let tmp = TempDir::new()?;
    let out = tmp.path().join("complete-export");
    let ok_cancel = CancelHandle::default();

    // 1. Produce initial complete export (revision 1).
    let read_v1 = proj.open_read()?;
    let report_v1 = export_markdown(&read_v1, &out, &ok_cancel)?;
    let v1_dir = latest_dir(&out)?;
    assert_eq!(report_v1.published_dir, v1_dir);
    let v1_snapshot = snapshot_dir(&v1_dir)?;
    assert!(v1_snapshot.contains_key("first-page.md"));
    assert!(v1_snapshot.contains_key("second-page.md"));
    assert!(v1_snapshot.contains_key(INDEX_FILENAME));

    // Mutate to revision 2 (different contents and an extra page).
    let page3 = note(3, 1);
    apply(
        &mut proj,
        2,
        vec![
            live_item_change(page1, "First Page\nVersion two."),
            live_item_change(page3, "Third Page\nVersion two."),
            placement_change(PlacementId::Legacy(page3), page3, Parent::Root, 3),
        ],
    );
    let read_v2 = proj.open_read()?;

    // 2a. Pre-cancelled export leaves v1 intact.
    let pre_cancel = CancelHandle::default();
    pre_cancel.cancel();
    let res_pre = export_markdown(&read_v2, &out, &pre_cancel);
    assert!(matches!(res_pre, Err(ExportError::Cancelled)));
    assert_eq!(latest_dir(&out)?, v1_dir);
    assert_eq!(snapshot_dir(&v1_dir)?, v1_snapshot);
    assert_no_staging_leftovers(tmp.path())?;
    assert_no_staging_leftovers(&out)?;

    // 2b. Mid-write cancellation leaves v1 intact and cleans up staging folder.
    let mid_cancel = CancelHandle::default();
    let mut cancel_sink = CancelAfterFirstWriteSink {
        writes: 0,
        cancel: mid_cancel.clone(),
        inner: FsExportSink,
    };
    let res_mid = export_markdown_with_sink(
        &read_v2,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &mid_cancel,
        &mut cancel_sink,
    );
    assert!(matches!(res_mid, Err(ExportError::Cancelled)));
    assert_eq!(cancel_sink.writes, 1);
    assert_eq!(latest_dir(&out)?, v1_dir);
    assert_eq!(snapshot_dir(&v1_dir)?, v1_snapshot);
    assert_no_staging_leftovers(tmp.path())?;
    assert_no_staging_leftovers(&out)?;

    // 3. Injected write failure on the second file leaves v1 intact and cleans up staging folder.
    let mut fail_sink = FailOnNthWriteSink {
        fail_on: 2,
        writes: 0,
        inner: FsExportSink,
    };
    let res_fail = export_markdown_with_sink(
        &read_v2,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &ok_cancel,
        &mut fail_sink,
    );
    assert!(matches!(res_fail, Err(ExportError::Io(_))));
    assert_eq!(fail_sink.writes, 2);
    assert_eq!(latest_dir(&out)?, v1_dir);
    assert_eq!(snapshot_dir(&v1_dir)?, v1_snapshot);
    assert_no_staging_leftovers(tmp.path())?;
    assert_no_staging_leftovers(&out)?;

    // 4. A subsequent complete export succeeds and replaces v1 cleanly.
    let report_v2 = export_markdown(&read_v2, &out, &ok_cancel)?;
    assert_eq!(report_v2.canonical_items, 3);
    let v2_dir = latest_dir(&out)?;
    assert_eq!(report_v2.published_dir, v2_dir);
    let v2_snapshot = snapshot_dir(&v2_dir)?;
    assert!(v2_snapshot.contains_key("third-page.md"));
    let first_v2 = fs::read_to_string(v2_dir.join("first-page.md"))?;
    assert!(first_v2.contains("Version two."));
    assert_no_staging_leftovers(tmp.path())?;
    assert_no_staging_leftovers(&out)?;
    Ok(())
}

#[cfg(feature = "runtime")]
#[test]
fn sqlite_and_reference_projections_produce_identical_markdown() -> TestResult {
    use grimoire_brain::graph::projection::SqliteProjection;

    let initial = base_revision(7, &[]);
    let mut reference = ReferenceProjection::new(initial.clone());
    let tmp = TempDir::new()?;
    let db_path = tmp.path().join("projection.sqlite");
    let mut sqlite = SqliteProjection::open(&db_path, initial)?;

    let root = note(1, 1);
    let child = note(2, 1);
    let unplaced = note(3, 1);
    let delta = Delta {
        from: base_revision(7, &[]),
        to: base_revision(7, &[1]),
        changes: vec![
            live_item_change(root, "Shared Oracle Page"),
            live_item_change(child, "Child bullet"),
            live_item_change(unplaced, "Unplaced note"),
            placement_change(PlacementId::Legacy(root), root, Parent::Root, 1),
            placement_change(PlacementId::Legacy(child), child, Parent::Item(root), 1),
            edge_change(
                EdgeId::Legacy {
                    from: child,
                    to: root,
                },
                child,
                root,
                EdgeKind::Plain,
                None,
            ),
        ],
    };

    reference.apply_delta(&delta)?;
    sqlite.apply_delta(&delta)?;

    let ref_dir = tmp.path().join("ref-out");
    let sql_dir = tmp.path().join("sql-out");
    let cancel = CancelHandle::default();

    let ref_read = reference.open_read()?;
    let sql_read = sqlite.open_read()?;

    let ref_report = export_markdown(&ref_read, &ref_dir, &cancel)?;
    let sql_report = export_markdown(&sql_read, &sql_dir, &cancel)?;

    let ref_published = latest_dir(&ref_dir)?;
    let sql_published = latest_dir(&sql_dir)?;
    assert_eq!(ref_report.published_dir, ref_published);
    assert_eq!(sql_report.published_dir, sql_published);
    assert_eq!(ref_published.file_name(), sql_published.file_name());
    assert_eq!(ref_report.revision, sql_report.revision);
    assert_eq!(ref_report.files, sql_report.files);
    assert_eq!(ref_report.canonical_items, sql_report.canonical_items);
    assert_eq!(ref_report.shared_references, sql_report.shared_references);
    assert_eq!(ref_report.unfiled_items, 1);
    assert_eq!(ref_report.unfiled_items, sql_report.unfiled_items);
    assert!(sql_published.join("unfiled.md").is_file());
    assert_eq!(ref_report.edges_rendered, sql_report.edges_rendered);
    assert_eq!(ref_report.unresolved_targets, sql_report.unresolved_targets);
    assert_eq!(ref_report.cycles_broken, sql_report.cycles_broken);
    assert_eq!(snapshot_dir(&ref_published)?, snapshot_dir(&sql_published)?);
    Ok(())
}

#[test]
fn pagination_reserved_names_unfiled_links_and_invalid_destination() -> TestResult {
    let mut proj = ReferenceProjection::new(base_revision(8, &[]));
    let idx_page = note(1, 1);
    let con_page = note(2, 1);
    let punct_page = note(3, 1);
    let unfiled = note(4, 1);

    let url_field = FieldId::Graph(creation(2, 1, 1));
    let link_field = FieldId::Graph(creation(2, 1, 2));
    let hash_field = FieldId::Graph(creation(2, 1, 3));
    let raw_field = FieldId::Graph(creation(2, 1, 4));

    apply(
        &mut proj,
        1,
        vec![
            live_item_change(idx_page, "Index"),
            live_item_change(con_page, "CON"),
            live_item_change(punct_page, "!!!"),
            unfiled_item_change(unfiled, "Unfiled target note"),
            placement_change(PlacementId::Legacy(idx_page), idx_page, Parent::Root, 1),
            placement_change(PlacementId::Legacy(con_page), con_page, Parent::Root, 2),
            placement_change(PlacementId::Legacy(punct_page), punct_page, Parent::Root, 3),
            edge_change(
                EdgeId::Legacy {
                    from: idx_page,
                    to: unfiled,
                },
                idx_page,
                unfiled,
                EdgeKind::Plain,
                None,
            ),
            edge_change(
                EdgeId::Legacy {
                    from: idx_page,
                    to: con_page,
                },
                idx_page,
                con_page,
                EdgeKind::Plain,
                None,
            ),
            FactChange::Field(
                url_field,
                Some(FieldDefinition {
                    id: url_field,
                    name: "Website".to_owned(),
                    kind: ValueKind::Url,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Field(
                link_field,
                Some(FieldDefinition {
                    id: link_field,
                    name: "Related".to_owned(),
                    kind: ValueKind::Link,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Field(
                hash_field,
                Some(FieldDefinition {
                    id: hash_field,
                    name: "Digest".to_owned(),
                    kind: ValueKind::FileHash,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::Field(
                raw_field,
                Some(FieldDefinition {
                    id: raw_field,
                    name: "Legacy Date".to_owned(),
                    kind: ValueKind::Date,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
            FactChange::FieldValidation(
                idx_page,
                url_field,
                Some(Validation {
                    agreed: vec![Value::Url("https://example.org/marsh".to_owned())],
                    diagnostics: Vec::new(),
                }),
            ),
            FactChange::FieldValidation(
                idx_page,
                link_field,
                Some(Validation {
                    agreed: vec![Value::Link(unfiled)],
                    diagnostics: Vec::new(),
                }),
            ),
            FactChange::FieldValidation(
                idx_page,
                hash_field,
                Some(Validation {
                    agreed: vec![Value::FileHash([0xab; 32])],
                    diagnostics: Vec::new(),
                }),
            ),
            FactChange::Entry(
                grimoire_brain::graph::fields::EntryId::Created(creation(2, 1, 5)),
                Some(FieldEntry {
                    id: grimoire_brain::graph::fields::EntryId::Created(creation(2, 1, 5)),
                    item: idx_page,
                    field: raw_field,
                    versions: vec![Version {
                        origin: op_id(1, 1),
                        value: Some(StoredValue {
                            typed: None,
                            original: Some("spring 2026".to_owned()),
                        }),
                    }],
                }),
            ),
            FactChange::FieldValidation(
                idx_page,
                raw_field,
                Some(Validation {
                    agreed: Vec::new(),
                    diagnostics: vec![grimoire_brain::graph::fields::Diagnostic {
                        item: idx_page,
                        field: raw_field,
                        entry: Some(grimoire_brain::graph::fields::EntryId::Created(creation(
                            2, 1, 5,
                        ))),
                        kind: grimoire_brain::graph::fields::DiagnosticKind::Unparseable,
                    }],
                }),
            ),
        ],
    );

    let mut supplement = ExportSupplement::default();
    supplement.unfiled_roots.push(unfiled);

    let tmp = TempDir::new()?;
    let out = tmp.path().join("edge-cases");
    let cancel = CancelHandle::default();
    let options = ExportOptions {
        page_size: 1,
        include_unfiled: true,
        include_index: true,
        ..ExportOptions::default()
    };

    let read = proj.open_read()?;
    let report = export_markdown_with_options(&read, &out, &options, &supplement, &cancel)?;
    assert_eq!(report.canonical_items, 4);
    assert_eq!(report.unfiled_items, 1);

    // Reserved names ("Index", "CON", "!!!") fall back to external IDs instead of clobbering INDEX.md.
    let published = latest_dir(&out)?;
    assert_eq!(report.published_dir, published);
    let idx_item_file = published.join(format!("{}.md", idx_page.external_id()));
    let con_item_file = published.join(format!("{}.md", con_page.external_id()));
    let punct_item_file = published.join(format!("{}.md", punct_page.external_id()));
    assert!(idx_item_file.is_file());
    assert!(con_item_file.is_file());
    assert!(punct_item_file.is_file());
    assert!(published.join(INDEX_FILENAME).is_file());
    assert!(published.join(UNFILED_FILENAME).is_file());

    let idx_md = fs::read_to_string(&idx_item_file)?;
    assert!(idx_md.contains("Website: https://example.org/marsh"));
    assert!(idx_md.contains(&format!(
        "Related: [Unfiled target note](unfiled.md#{})",
        anchor_id(unfiled)
    )));
    assert!(idx_md.contains(&format!(
        "Link: [Unfiled target note](unfiled.md#{})",
        anchor_id(unfiled)
    )));
    assert!(
        idx_md.contains(&format!(
            "Link: [CON]({}.md#{})",
            con_page.external_id(),
            anchor_id(con_page)
        )),
        "second page of outgoing links must be rendered: {idx_md}"
    );
    assert!(idx_md.contains("Digest: sha256:abababab"));
    assert!(idx_md.contains("Legacy Date: spring 2026 [diagnostics: Unparseable]"));

    // Exporting to an existing regular file must fail without modifying the file.
    let regular_file = tmp.path().join("not-a-dir");
    fs::write(&regular_file, b"keep me")?;
    let bad = export_markdown(&read, &regular_file, &cancel);
    assert!(matches!(bad, Err(ExportError::InvalidDestination(_))));
    assert_eq!(fs::read(&regular_file)?, b"keep me");
    Ok(())
}
