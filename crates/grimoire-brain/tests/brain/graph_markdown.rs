use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
    CreatedFileIdentity, EXPORT_MARKER, EXPORT_READERS_LOCK, ExportError, ExportOptions,
    ExportSink, ExportSupplement, FsExportSink, INDEX_FILENAME, LATEST_FILENAME, SourceCitation,
    UNFILED_FILENAME, anchor_id, export_markdown, export_markdown_with_options,
    export_markdown_with_sink, latest_markdown_export, open_latest_markdown_export,
};
use grimoire_brain::graph::projection::{
    Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead, Projection, ReadRevision,
    ReferenceProjection, Revision,
};
use grimoire_brain::graph::query::{CancelHandle, SavedDefinition};
use grimoire_brain::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TypeDefinition, TypeId,
};
use grimoire_brain::graph::{LibraryId, Lifecycle, Version};
use grimoire_brain::model::{FieldId, NodeId};
use grimoire_brain::schema::SavedQuery;
use tempfile::TempDir;

use crate::common::{creation, note, operation};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn base_revision(library: u64, clocks: &[u64]) -> Revision {
    Revision {
        library: LibraryId(library),
        frontier: clocks.iter().map(|&c| operation(c, 1)).collect(),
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
        frontier.insert(operation(next_clock, 1));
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

fn leftovers(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".staging-")
                || name.contains(".previous-")
                || name.starts_with("LATEST.txt.tmp-")
            {
                names.push(name);
            }
        }
    }
    names
}

fn projection(body_one: &str, body_two: &str) -> ReferenceProjection {
    let base = Revision {
        library: LibraryId(128),
        frontier: Default::default(),
        schema: GRAPH_PROJECTION_SCHEMA,
    };
    let mut proj = ReferenceProjection::new(base.clone());
    let mut changes = Vec::new();
    for (rank, (id, body)) in [(note(1, 1), body_one), (note(2, 1), body_two)]
        .into_iter()
        .enumerate()
    {
        changes.push(FactChange::Item(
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
        ));
        let placement = PlacementId::Legacy(id);
        changes.push(FactChange::Placement(
            placement,
            Some(Placement {
                id: placement,
                child: id,
                position: Position {
                    parent: Parent::Root,
                    after: None,
                    order: OrderKey(vec![rank as u64 + 1]),
                },
                lifecycle: Lifecycle::Live,
            }),
        ));
    }
    let to = Revision {
        frontier: [operation(1, 1)].into(),
        ..base.clone()
    };
    let applied = proj.apply_delta(&Delta {
        from: base,
        to,
        changes,
    });
    assert!(applied.is_ok(), "{applied:?}");
    proj
}

fn snapshot_tree(root: &Path) -> io::Result<BTreeMap<String, Vec<u8>>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .into_owned();
            if entry.file_type()?.is_dir() {
                walk(base, &path, out)?;
            } else {
                out.insert(rel, fs::read(&path)?);
            }
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files)?;
    Ok(files)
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
                    observed_additions: BTreeSet::from([operation(1, 1)]),
                    presence: vec![Version {
                        origin: operation(1, 1),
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
                        origin: operation(1, 1),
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
                        origin: operation(1, 1),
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

/// Finding 4906668802: an existing folder the exporter does not own must never
/// be replaced or have its contents deleted. Repeat exports to a folder the
/// exporter made, and exports to an empty folder, still work.
#[test]
fn r114_export_refuses_a_nonempty_folder_it_does_not_own() -> TestResult {
    let proj = projection("First Page\nBody one.", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;

    let foreign = tmp.path().join("my-drafts");
    fs::create_dir(&foreign)?;
    fs::write(foreign.join("draft.txt"), b"keep me")?;
    fs::create_dir(foreign.join("chapter"))?;
    fs::write(foreign.join("chapter").join("notes.md"), b"also keep me")?;

    let result = export_markdown(&read, &foreign, &cancel);
    assert!(
        matches!(result, Err(ExportError::InvalidDestination(_))),
        "a foreign folder must be refused: {result:?}"
    );
    assert_eq!(fs::read(foreign.join("draft.txt"))?, b"keep me");
    assert_eq!(
        fs::read(foreign.join("chapter").join("notes.md"))?,
        b"also keep me"
    );
    assert!(latest_markdown_export(&foreign)?.is_none());
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&foreign).is_empty(), "{:?}", leftovers(&foreign));

    // An empty existing folder is fine to export into.
    let empty = tmp.path().join("empty");
    fs::create_dir(&empty)?;
    export_markdown(&read, &empty, &cancel)?;
    assert!(latest_dir(&empty)?.join(INDEX_FILENAME).is_file());

    // A folder the exporter made can be exported to again and again.
    let owned = tmp.path().join("export");
    export_markdown(&read, &owned, &cancel)?;
    export_markdown(&read, &owned, &cancel)?;
    assert!(latest_dir(&owned)?.join("first-page.md").is_file());

    // If a writer adds a file to an export folder, the next export leaves
    // it: the marker says the exports are the exporter's, not the folder.
    fs::write(owned.join("stray.txt"), b"scratch")?;
    export_markdown(&read, &owned, &cancel)?;
    assert_eq!(fs::read(owned.join("stray.txt"))?, b"scratch");
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&owned).is_empty(), "{:?}", leftovers(&owned));
    Ok(())
}

/// Finding 4906668790: a reader must always see a complete export while it is
/// overwritten, never a missing pointer or missing folder.
#[test]
fn r114_overwrite_keeps_an_export_visible_throughout() -> TestResult {
    let proj = projection("First Page\nBody one.", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    export_markdown(&read, &out, &cancel)?;

    let stop = Arc::new(AtomicBool::new(false));
    let gaps = Arc::new(AtomicUsize::new(0));
    let watcher = {
        let stop = Arc::clone(&stop);
        let gaps = Arc::clone(&gaps);
        let out = out.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let dir = match latest_markdown_export(&out) {
                    Ok(Some(dir)) => dir,
                    _ => {
                        gaps.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                match dir.join(INDEX_FILENAME).symlink_metadata() {
                    Ok(meta) if meta.is_file() => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        // Only acceptable if LATEST.txt already moved to a newer export.
                        match latest_markdown_export(&out) {
                            Ok(Some(newer)) if newer != dir => {}
                            _ => {
                                gaps.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    _ => {
                        gaps.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
    };
    for _ in 0..300 {
        export_markdown(&read, &out, &cancel)?;
    }
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    assert_eq!(
        gaps.load(Ordering::Relaxed),
        0,
        "a reader saw no export while it was being replaced"
    );
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&out).is_empty(), "{:?}", leftovers(&out));
    Ok(())
}

struct FailFirstWrite;

impl ExportSink for FailFirstWrite {
    fn write_file(
        &mut self,
        _dir: &Path,
        _filename: &str,
        _contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        (None, Err(io::Error::other("injected failure")))
    }
}

/// Finding 4906668790 (second half): if the process stopped between moving the
/// old export aside and moving the new one in (legacy swap), the previous
/// export is put back the next time the exporter runs, even if that export
/// then fails.
#[test]
fn r114_interrupted_swap_restores_the_previous_export() -> TestResult {
    let proj = projection("First Page\nBody one.", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    export_markdown(&read, &out, &cancel)?;
    let before = fs::read(latest_dir(&out)?.join("first-page.md"))?;

    // Simulate a stop between the two renames of the legacy fallback path.
    let backup = tmp.path().join(".export.previous-999999-1");
    fs::rename(&out, &backup)?;
    assert!(!out.exists());

    let mut sink = FailFirstWrite;
    let result = export_markdown_with_sink(
        &read,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &cancel,
        &mut sink,
    );
    assert!(matches!(result, Err(ExportError::Io(_))));
    assert_eq!(fs::read(latest_dir(&out)?.join("first-page.md"))?, before);
    assert!(
        leftovers(tmp.path()).is_empty(),
        "{:?}",
        leftovers(tmp.path())
    );
    assert!(leftovers(&out).is_empty(), "{:?}", leftovers(&out));

    // And a normal export still works afterwards.
    let mut sink = FsExportSink;
    export_markdown_with_sink(
        &read,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &cancel,
        &mut sink,
    )?;
    assert!(latest_dir(&out)?.join(INDEX_FILENAME).is_file());
    Ok(())
}

/// Concurrent reader repeatedly opens the latest export and lists the folder
/// it names during 100 overwrites (without relying on renameat2). It must
/// never see a missing LATEST.txt, a missing folder, or an incomplete folder,
/// even when an export publishes and cleans up while it reads.
#[test]
fn r128_concurrent_reader_never_sees_gap_or_partial_export() -> TestResult {
    let proj = projection("First Page\nBody one.", "Second Page\nBody two.");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");

    let initial = export_markdown(&read, &out, &cancel)?;
    assert_eq!(initial.published_dir, out.join("export-0001"));
    assert_eq!(latest_markdown_export(&out)?, Some(initial.published_dir));

    let expected: BTreeSet<String> = [INDEX_FILENAME, "first-page.md", "second-page.md"]
        .into_iter()
        .map(str::to_owned)
        .collect();

    let stop = Arc::new(AtomicBool::new(false));
    let missing_latest = Arc::new(AtomicUsize::new(0));
    let missing_dir = Arc::new(AtomicUsize::new(0));
    let incomplete_dir = Arc::new(AtomicUsize::new(0));
    let successful_reads = Arc::new(AtomicUsize::new(0));

    let reader = {
        let stop = Arc::clone(&stop);
        let missing_latest = Arc::clone(&missing_latest);
        let missing_dir = Arc::clone(&missing_dir);
        let incomplete_dir = Arc::clone(&incomplete_dir);
        let successful_reads = Arc::clone(&successful_reads);
        let out = out.clone();
        let expected = expected.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                // The reader holds the export open while it lists it, so a
                // concurrent export's cleanup must leave this folder alone.
                let held = match open_latest_markdown_export(&out) {
                    Ok(Some(held)) => held,
                    _ => {
                        missing_latest.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                match fs::read_dir(held.path()) {
                    Ok(entries) => {
                        let names: BTreeSet<String> = entries
                            .flatten()
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect();
                        if expected.is_subset(&names) {
                            successful_reads.fetch_add(1, Ordering::Relaxed);
                        } else {
                            incomplete_dir.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        missing_dir.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
    };

    for _ in 0..100 {
        export_markdown(&read, &out, &cancel)?;
    }
    stop.store(true, Ordering::Relaxed);
    let _ = reader.join();

    assert_eq!(missing_latest.load(Ordering::Relaxed), 0);
    assert_eq!(missing_dir.load(Ordering::Relaxed), 0);
    assert_eq!(incomplete_dir.load(Ordering::Relaxed), 0);
    assert!(
        successful_reads.load(Ordering::Relaxed) > 0,
        "reader thread should complete at least one full check"
    );

    // Cleanup skips older folders while the reader holds one, so they may
    // remain until an export runs with no reader.
    export_markdown(&read, &out, &cancel)?;
    let final_dir = latest_markdown_export(&out)?.ok_or("expected LATEST.txt")?;
    assert_eq!(final_dir, out.join("export-0102"));
    assert!(final_dir.is_dir());
    // Only the marker, the readers lock, LATEST.txt, and export-0102 remain.
    let top_entries: BTreeSet<String> = fs::read_dir(&out)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        top_entries,
        BTreeSet::from([
            EXPORT_MARKER.to_owned(),
            EXPORT_READERS_LOCK.to_owned(),
            LATEST_FILENAME.to_owned(),
            "export-0102".to_owned(),
        ])
    );
    Ok(())
}

struct CancelAfterFirstWrite {
    writes: usize,
    cancel: CancelHandle,
    inner: FsExportSink,
}

impl ExportSink for CancelAfterFirstWrite {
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

struct FailOnSecondWrite {
    writes: usize,
    inner: FsExportSink,
}

impl ExportSink for FailOnSecondWrite {
    fn write_file(
        &mut self,
        dir: &Path,
        filename: &str,
        contents: &[u8],
    ) -> (Option<CreatedFileIdentity>, io::Result<()>) {
        self.writes += 1;
        if self.writes == 2 {
            return (
                None,
                Err(io::Error::other("injected write error during step 3")),
            );
        }
        self.inner.write_file(dir, filename, contents)
    }
}

/// Cancellation and a write failure during step 3 leave the entire chosen
/// folder byte-for-byte unchanged (no stray staging dirs, marker untouched,
/// LATEST.txt untouched, active export-NNNN untouched).
#[test]
fn r128_step3_cancel_and_write_failure_leave_chosen_folder_byte_identical() -> TestResult {
    let proj_v1 = projection("First Page\nV1.", "Second Page\nV1.");
    let proj_v2 = projection("First Page\nV2.", "Second Page\nV2.");
    let read_v1 = proj_v1.open_read()?;
    let read_v2 = proj_v2.open_read()?;
    let ok_cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");

    export_markdown(&read_v1, &out, &ok_cancel)?;
    let before = snapshot_tree(&out)?;

    // Cancel during step 3 after first file write.
    let mid_cancel = CancelHandle::default();
    let mut cancel_sink = CancelAfterFirstWrite {
        writes: 0,
        cancel: mid_cancel.clone(),
        inner: FsExportSink,
    };
    let cancelled = export_markdown_with_sink(
        &read_v2,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &mid_cancel,
        &mut cancel_sink,
    );
    assert!(matches!(cancelled, Err(ExportError::Cancelled)));
    assert_eq!(snapshot_tree(&out)?, before);

    // Write failure during step 3 on second file write.
    let mut fail_sink = FailOnSecondWrite {
        writes: 0,
        inner: FsExportSink,
    };
    let failed = export_markdown_with_sink(
        &read_v2,
        &out,
        &ExportOptions::default(),
        &ExportSupplement::default(),
        &ok_cancel,
        &mut fail_sink,
    );
    assert!(matches!(failed, Err(ExportError::Io(_))));
    assert_eq!(snapshot_tree(&out)?, before);
    Ok(())
}

/// An old flat export (marker + top-level .md files, no LATEST.txt) migrates
/// cleanly: after one export, LATEST.txt names a complete export-0001 folder.
/// The old top-level files stay, because the same folder shape is left by a
/// cancelled first export whose pages the writer saved there (4941105835).
#[test]
fn r128_old_flat_export_migrates_and_keeps_legacy_files() -> TestResult {
    let proj = projection("First Page\nNew.", "Second Page\nNew.");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("legacy");

    fs::create_dir(&out)?;
    fs::write(
        out.join(EXPORT_MARKER),
        b"This folder is a WrOS Brain Markdown export.\n",
    )?;
    fs::write(out.join(INDEX_FILENAME), b"# Old flat index\n")?;
    fs::write(out.join("old-flat-page.md"), b"# Old flat page\n")?;
    assert!(latest_markdown_export(&out)?.is_none());

    let report = export_markdown(&read, &out, &cancel)?;
    let latest = latest_markdown_export(&out)?.ok_or("expected LATEST.txt after migration")?;
    assert_eq!(report.published_dir, latest);
    assert_eq!(latest, out.join("export-0001"));
    assert!(latest.join(INDEX_FILENAME).is_file());
    assert!(latest.join("first-page.md").is_file());
    assert!(latest.join("second-page.md").is_file());

    // Old top-level flat files stay beside the marker, LATEST.txt, and export-0001.
    assert_eq!(fs::read(out.join(INDEX_FILENAME))?, b"# Old flat index\n");
    assert_eq!(
        fs::read(out.join("old-flat-page.md"))?,
        b"# Old flat page\n"
    );
    assert!(out.join(EXPORT_MARKER).is_file());
    assert!(out.join(LATEST_FILENAME).is_file());
    Ok(())
}

/// Stale leftovers from stopped exports (orphan export-NNNN, .staging-*,
/// LATEST.txt.tmp-*) are cleaned up by the next successful export, and export
/// numbering expands past 4 digits when needed.
#[test]
fn r128_leftovers_cleaned_and_numbering_widens_past_9999() -> TestResult {
    let proj = projection("First Page", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");

    export_markdown(&read, &out, &cancel)?;
    // Plant leftovers simulating stopped exports, including export-9999. A
    // folder the exporter made carries its own folder marker.
    fs::create_dir(out.join("export-9999"))?;
    fs::write(out.join("export-9999").join("orphan.md"), b"orphan")?;
    fs::write(
        out.join("export-9999").join(".wros-markdown-export-folder"),
        b"marker",
    )?;
    fs::create_dir(out.join(".staging-4294967294-1"))?;
    fs::write(
        out.join(".staging-4294967294-1")
            .join(".wros-markdown-export-folder"),
        b"marker",
    )?;
    fs::write(
        out.join("export-9999")
            .join(".wros-latest.tmp-4294967294-2"),
        b"export-9999\n",
    )?;
    fs::write(out.join("LATEST.txt.tmp-4294967294-2"), b"export-9999\n")?;

    let report = export_markdown(&read, &out, &cancel)?;
    assert_eq!(report.published_dir, out.join("export-10000"));
    assert_eq!(
        latest_markdown_export(&out)?,
        Some(out.join("export-10000"))
    );
    assert!(!out.join("export-0001").exists());
    assert!(!out.join("export-9999").exists());
    assert!(!out.join(".staging-4294967294-1").exists());
    assert!(out.join("LATEST.txt.tmp-4294967294-2").is_file());
    Ok(())
}

/// `latest_markdown_export` refuses `../x`, `a/b`, absolute paths, and any
/// value that is not a plain `export-NNNN` folder name.
#[test]
fn r128_latest_markdown_export_refuses_unsafe_pointer_names() -> TestResult {
    let tmp = TempDir::new()?;
    let out = tmp.path().join("export");
    fs::create_dir(&out)?;

    // Missing LATEST.txt returns Ok(None).
    assert_eq!(latest_markdown_export(&out)?, None);

    for bad in [
        "../x\n",
        "a/b\n",
        "/tmp/export-0001\n",
        "export-0001/sub\n",
        "export-0001\\sub\n",
        "export-..\n",
        "export-123\n",
        "export-\n",
        "\n",
        "export-0001\nexport-0002\n",
    ] {
        fs::write(out.join(LATEST_FILENAME), bad)?;
        let res = latest_markdown_export(&out);
        assert!(
            res.as_ref()
                .is_err_and(|e| e.kind() == io::ErrorKind::InvalidData),
            "expected InvalidData for {bad:?}, got {res:?}"
        );
    }

    // Valid plain names (4 digits or wider) succeed.
    fs::write(out.join(LATEST_FILENAME), "export-0007\n")?;
    assert_eq!(latest_markdown_export(&out)?, Some(out.join("export-0007")));
    fs::write(out.join(LATEST_FILENAME), "export-10000\n")?;
    assert_eq!(
        latest_markdown_export(&out)?,
        Some(out.join("export-10000"))
    );
    Ok(())
}

/// A folder without the marker that holds the writer's own files is refused
/// and left completely untouched.
#[test]
fn r128_foreign_folder_without_marker_is_refused_and_untouched() -> TestResult {
    let proj = projection("First Page", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let foreign = tmp.path().join("writer-notes");
    fs::create_dir(&foreign)?;
    fs::write(foreign.join("chapter-1.md"), b"my draft")?;

    let before = snapshot_tree(&foreign)?;
    let res = export_markdown(&read, &foreign, &cancel);
    assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
    assert_eq!(snapshot_tree(&foreign)?, before);
    Ok(())
}

/// A symlinked destination is refused and untouched.
#[cfg(unix)]
#[test]
fn r128_symlinked_destination_is_refused() -> TestResult {
    use std::os::unix::fs::symlink;

    let proj = projection("First Page", "Second Page");
    let read = proj.open_read()?;
    let cancel = CancelHandle::default();
    let tmp = TempDir::new()?;
    let target = tmp.path().join("real-dir");
    fs::create_dir(&target)?;
    let link = tmp.path().join("link-dir");
    symlink(&target, &link)?;

    let res = export_markdown(&read, &link, &cancel);
    assert!(matches!(res, Err(ExportError::InvalidDestination(_))));
    assert!(fs::read_dir(&target)?.next().is_none());
    Ok(())
}
