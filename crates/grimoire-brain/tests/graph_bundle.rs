#![cfg(test)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset};
use serde_json::json;
use sha2::{Digest, Sha256};

use grimoire_brain::graph::bundle::{
    BlobAvailability, BundleError, ExportOptions, ImportCandidate, ImportOutcome, RestoreOptions,
    enumerate_required_blobs, enumerate_updates_since, export_library_dir, pin_replica,
    pin_store_dir, plan_isolated_restore, resolve_media_inventory, restore_bundle_isolated,
    validate_and_classify_import, validate_bundle, verify_blob_bytes,
};
use grimoire_brain::graph::edges::{EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeId, EdgeKind};
use grimoire_brain::graph::fields::{
    EntryId, FIELDS_PAYLOAD_VERSION, FieldCommand, StoredValue, Value,
};
use grimoire_brain::graph::items::{
    OrderKey, PAYLOAD_VERSION as ITEMS_PAYLOAD_VERSION, Parent, Placement, PlacementCommand,
    PlacementId, Position,
};
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, History, LegacyMember, Subchange,
};
use grimoire_brain::graph::query::{QUERY_VERSION, QueryDefinition, SavedDefinition};
use grimoire_brain::graph::taxonomy::{
    Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TaxonomyCommand, TypeId,
};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::library::{Bibliography, Edition, EditionKey, Media, MediaKind};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Builtin, Change, Edit, FieldId, NodeId, OpId, Place};
use grimoire_brain::replica::Replica;
use grimoire_brain::review::{CardKey, Review, cards_for_text};
use grimoire_brain::schema::{FieldKind, FieldSpec, SavedQuery};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const DEVICE_A: u64 = 101;
const DEVICE_B: u64 = 202;
const LIBRARY_ID: LibraryId = LibraryId(3616);

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn sha256_array(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn op(device: u64, clock: u64) -> OpId {
    OpId { clock, device }
}

fn note(device: u64, clock: u64) -> NodeId {
    NodeId::Note(op(device, clock))
}

fn next_command(
    history: &History,
    device: u64,
    library: LibraryId,
    changes: Vec<Subchange>,
    legacy: Vec<LegacyMember>,
) -> Command {
    let (mut id, dependencies) = history.next_graph(device).unwrap();
    if let Some(last) = legacy.last() {
        id.clock = id.clock.max(last.id.clock + 1);
    }
    Command {
        version: ENVELOPE_VERSION,
        library,
        id,
        dependencies,
        changes,
        legacy,
    }
}

fn sample_bibliography(title: &str) -> Bibliography {
    let mut map = Bibliography::new();
    map.insert("id".into(), json!("work-1"));
    map.insert("type".into(), json!("book"));
    map.insert("title".into(), json!(title));
    map
}

fn snapshot_dir_hashes(root: &Path) -> Vec<(PathBuf, String)> {
    fn walk(base: &Path, current: &Path, out: &mut Vec<(PathBuf, String)>) {
        let mut entries: Vec<_> = fs::read_dir(current)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else if path.is_file() {
                let rel = path.strip_prefix(base).unwrap().to_owned();
                let hash = sha256_hex(&fs::read(&path).unwrap());
                out.push((rel, hash));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

struct RichFixture {
    _root: tempfile::TempDir,
    library_dir: PathBuf,
    present_blob_bytes: Vec<u8>,
    present_blob_hash: String,
    missing_blob_hash: String,
    field_blob_hash: String,
    card_note: NodeId,
    review_op: OpId,
    work_edition: EditionKey,
}

fn build_rich_library() -> RichFixture {
    let root = tempfile::tempdir().unwrap();
    let library_dir = root.path().join("live-library");
    let store_dir = library_dir.join("store");
    let files_dir = library_dir.join("files");
    fs::create_dir_all(&store_dir).unwrap();
    fs::create_dir_all(&files_dir).unwrap();
    fs::write(library_dir.join("device-id"), format!("{DEVICE_A}\n")).unwrap();

    // Derived/local files that must NEVER be copied into a WrOS bundle.
    fs::write(library_dir.join("live.sqlite"), b"derived-sqlite-bytes").unwrap();
    fs::create_dir_all(library_dir.join("graph-v1")).unwrap();
    fs::write(
        library_dir.join("graph-v1/projection.sqlite"),
        b"derived-graph-sqlite",
    )
    .unwrap();
    fs::create_dir_all(library_dir.join("readable")).unwrap();
    fs::write(library_dir.join("readable/today.md"), b"# Readable copy\n").unwrap();
    fs::write(
        library_dir.join("credentials.json"),
        b"{\"token\":\"secret\"}",
    )
    .unwrap();
    fs::write(
        library_dir.join("ui-settings.json"),
        b"{\"theme\":\"slate\"}",
    )
    .unwrap();

    // Two media blobs: one present on disk, one missing.
    let present_blob_bytes = b"%PDF-1.7\nTidal marsh field notes\n%%EOF\n".to_vec();
    let present_blob_hash = sha256_hex(&present_blob_bytes);
    fs::write(files_dir.join(&present_blob_hash), &present_blob_bytes).unwrap();

    let missing_blob_bytes = b"%PDF-1.7\nOffline archived manuscript\n%%EOF\n";
    let missing_blob_hash = sha256_hex(missing_blob_bytes);

    let field_blob_bytes = b"field-attachment-digest-target";
    let field_blob_digest = sha256_array(field_blob_bytes);
    let field_blob_hash = sha256_hex(field_blob_bytes);
    fs::write(files_dir.join(&field_blob_hash), field_blob_bytes).unwrap();

    let mut store = Store::open(&store_dir, DEVICE_A).unwrap();
    let today = NodeId::Today("2026-12-11".parse().unwrap());

    // 1. Today root + parent/child outline + tombstoned item + alias.
    store
        .append(Edit {
            id: op(DEVICE_A, 1),
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: today,
                place: Place::default(),
            },
        })
        .unwrap();

    store
        .append(Edit {
            id: op(DEVICE_A, 2),
            dependencies: [op(DEVICE_A, 1)].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today),
                    after: None,
                },
                text: "Estuary claim".into(),
                tag: None,
            },
        })
        .unwrap();

    store
        .append(Edit {
            id: op(DEVICE_A, 3),
            dependencies: [op(DEVICE_A, 2)].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today),
                    after: Some(note(DEVICE_A, 2)),
                },
                text: "Interview bullet".into(),
                tag: None,
            },
        })
        .unwrap();

    // Tombstoned item (deleted in v1).
    store
        .append(Edit {
            id: op(DEVICE_A, 4),
            dependencies: [op(DEVICE_A, 3)].into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(today),
                    after: Some(note(DEVICE_A, 3)),
                },
                text: "Deleted draft".into(),
                tag: None,
            },
        })
        .unwrap();
    store
        .append(Edit {
            id: op(DEVICE_A, 5),
            dependencies: [op(DEVICE_A, 4)].into(),
            change: Change::Delete {
                members: [note(DEVICE_A, 4)].into(),
            },
        })
        .unwrap();

    // Plain link, then a removed plain link (tombstoned edge).
    store
        .append(Edit {
            id: op(DEVICE_A, 6),
            dependencies: [op(DEVICE_A, 5)].into(),
            change: Change::SetLink {
                node: note(DEVICE_A, 3),
                target: note(DEVICE_A, 2),
                present: true,
            },
        })
        .unwrap();
    store
        .append(Edit {
            id: op(DEVICE_A, 7),
            dependencies: [op(DEVICE_A, 6)].into(),
            change: Change::SetLink {
                node: note(DEVICE_A, 3),
                target: note(DEVICE_A, 4),
                present: true,
            },
        })
        .unwrap();

    // Legacy tag, schema field, value, and saved query.
    let field_id = FieldId::Custom(op(DEVICE_A, 8));
    store
        .append(Edit {
            id: op(DEVICE_A, 8),
            dependencies: [op(DEVICE_A, 7)].into(),
            change: Change::DefineField {
                tag: NodeId::Builtin(Builtin::Book),
                field: field_id,
                spec: FieldSpec {
                    name: "Town".into(),
                    kind: FieldKind::Text,
                    required: false,
                },
            },
        })
        .unwrap();
    store
        .append(Edit {
            id: op(DEVICE_A, 9),
            dependencies: [op(DEVICE_A, 8)].into(),
            change: Change::SetField {
                node: note(DEVICE_A, 3),
                field: field_id,
                value: Some("Bayview".into()),
            },
        })
        .unwrap();
    store
        .append(Edit {
            id: op(DEVICE_A, 10),
            dependencies: [op(DEVICE_A, 9)].into(),
            change: Change::SetSearch {
                node: note(DEVICE_A, 2),
                query: Some(SavedQuery::Text("Estuary".into())),
            },
        })
        .unwrap();

    // 2. Concurrent edits from DEVICE_B to create causal alternatives in text,
    //    field values, and saved query!
    store.checkpoint().unwrap();
    let pin_before_b = pin_store_dir(&store_dir).unwrap();
    let mut replica_b = PagedLoroStore::restore(DEVICE_B, &pin_before_b.checkpoint).unwrap();
    // Concurrent local text edit on DEVICE_A on the same token (op 3) so
    // DEVICE_A and DEVICE_B produce two causal alternatives for that token.
    store
        .append(Edit {
            id: op(DEVICE_A, 11),
            dependencies: [op(DEVICE_A, 3)].into(),
            change: Change::EditText {
                token: op(DEVICE_A, 3),
                text: "Interview bullet (desk revision)".into(),
            },
        })
        .unwrap();
    let b_text = replica_b
        .append(Edit {
            id: op(DEVICE_B, 11),
            dependencies: [op(DEVICE_A, 3)].into(),
            change: Change::EditText {
                token: op(DEVICE_A, 3),
                text: "Interview bullet (field revision)".into(),
            },
        })
        .unwrap();
    let b_field = replica_b
        .append(Edit {
            id: op(DEVICE_B, 12),
            dependencies: [op(DEVICE_A, 8)].into(),
            change: Change::SetField {
                node: note(DEVICE_A, 3),
                field: field_id,
                value: Some("Harbor".into()),
            },
        })
        .unwrap();
    let b_query = replica_b
        .append(Edit {
            id: op(DEVICE_B, 13),
            dependencies: [op(DEVICE_A, 2)].into(),
            change: Change::SetSearch {
                node: note(DEVICE_A, 2),
                query: Some(SavedQuery::Text("Marsh".into())),
            },
        })
        .unwrap();
    store.import(&b_text).unwrap();
    store.import(&b_field).unwrap();
    store.import(&b_query).unwrap();

    // 3. Library work + edition with one present blob and one missing blob.
    let mut edition = Edition::new(sample_bibliography("Tidal Marsh Survey"), 1_733_900_000);
    edition.files.push(Media {
        sha256: present_blob_hash.clone(),
        size: present_blob_bytes.len() as u64,
        name: "marsh-survey.pdf".into(),
        kind: MediaKind::Pdf,
    });
    edition.files.push(Media {
        sha256: missing_blob_hash.clone(),
        size: missing_blob_bytes.len() as u64,
        name: "offline-archive.pdf".into(),
        kind: MediaKind::Pdf,
    });
    let work_op = op(DEVICE_A, 14);
    let work_edition = EditionKey {
        work: NodeId::Note(work_op),
        edition: work_op,
    };
    store
        .append(Edit {
            id: work_op,
            dependencies: [op(DEVICE_A, 10)].into(),
            change: Change::CreateWork {
                place: Place {
                    parent: Some(today),
                    after: Some(note(DEVICE_A, 3)),
                },
                edition,
            },
        })
        .unwrap();

    // 4. Persisted flashcard note + append-only review history.
    let card_op = op(DEVICE_A, 15);
    let card_note = NodeId::Note(card_op);
    let card_text = "Salinity threshold :: 15 ppt";
    let cards = cards_for_text(card_text, &[], card_op);
    assert_eq!(cards.len(), 1);
    let card_key = CardKey {
        node: card_note,
        id: cards[0].id,
    };
    store
        .append(Edit {
            id: card_op,
            dependencies: [work_op].into(),
            change: Change::NoteCards {
                node: card_note,
                content: Box::new(Change::CreateWithText {
                    place: Place {
                        parent: Some(today),
                        after: Some(NodeId::Note(work_op)),
                    },
                    text: card_text.into(),
                    tag: None,
                }),
                cards,
                added_links: BTreeSet::new(),
            },
        })
        .unwrap();

    let offset = FixedOffset::west_opt(8 * 3600).unwrap();
    let observed_at: DateTime<FixedOffset> =
        DateTime::parse_from_rfc3339("2026-12-11T19:30:00-08:00")
            .unwrap()
            .with_timezone(&offset);
    let review = Review::capture(card_key, 4, observed_at, None).unwrap();
    let review_op = op(DEVICE_A, 16);
    store
        .append(Edit {
            id: review_op,
            dependencies: [card_op].into(),
            change: Change::ReviewCard { review },
        })
        .unwrap();

    // 5. Graph commands across Items, Edges, Taxonomy, Fields, Query, and Source!
    let history = store.graph_history().unwrap();
    let shared_placement_id = PlacementId::Created(Creation {
        operation: GraphOpId {
            clock: 17,
            device: DEVICE_A,
        },
        slot: 0,
    });
    let cmd_items = next_command(
        &history,
        DEVICE_A,
        LIBRARY_ID,
        vec![
            Subchange::encode(
                Domain::Items,
                ITEMS_PAYLOAD_VERSION,
                &PlacementCommand::Place(Placement {
                    id: shared_placement_id,
                    child: note(DEVICE_A, 3),
                    position: Position {
                        parent: Parent::Item(note(DEVICE_A, 2)),
                        after: None,
                        order: OrderKey(vec![1]),
                    },
                    lifecycle: Lifecycle::Live,
                }),
            )
            .unwrap(),
            Subchange::encode(
                Domain::Source,
                1,
                &json!({
                    "item": note(DEVICE_A, 3),
                    "edition": work_edition,
                    "attachment_sha256": present_blob_hash,
                    "page": 3,
                    "quote": "Tidal marsh salinity rises in late summer"
                }),
            )
            .unwrap(),
        ],
        Vec::new(),
    );
    store.append_graph(&cmd_items, &[]).unwrap();

    let history = store.graph_history().unwrap();
    let kind_creation = Creation {
        operation: GraphOpId {
            clock: 18,
            device: DEVICE_A,
        },
        slot: 0,
    };
    let edge_creation = Creation {
        operation: GraphOpId {
            clock: 18,
            device: DEVICE_A,
        },
        slot: 1,
    };
    let field_entry_id = EntryId::Created(Creation {
        operation: GraphOpId {
            clock: 18,
            device: DEVICE_A,
        },
        slot: 2,
    });
    let cmd_graph_rich = next_command(
        &history,
        DEVICE_A,
        LIBRARY_ID,
        vec![
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::CreateKind {
                    id: kind_creation,
                    label: "supports".into(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Edges,
                EDGE_PAYLOAD_VERSION,
                &EdgeCommand::CreateEdge {
                    id: EdgeId::Created(edge_creation),
                    from: note(DEVICE_A, 3),
                    to: note(DEVICE_A, 2),
                    kind: EdgeKind::Named(kind_creation),
                    details: Some("field measurement confirms claim".into()),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: GraphOpId {
                            clock: 18,
                            device: DEVICE_A,
                        },
                        slot: 3,
                    }),
                    relation: Relation::TypeMembership {
                        item: note(DEVICE_A, 3),
                        member_of: TypeId::Item(note(DEVICE_A, 2)),
                    },
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Fields,
                FIELDS_PAYLOAD_VERSION,
                &FieldCommand::SetEntry {
                    id: field_entry_id,
                    item: note(DEVICE_A, 3),
                    field: field_id,
                    value: Some(StoredValue {
                        typed: Some(Value::FileHash(field_blob_digest)),
                        original: Some(field_blob_hash.clone()),
                    }),
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
            Subchange::encode(
                Domain::Query,
                QUERY_VERSION,
                &SavedDefinition {
                    version: QUERY_VERSION,
                    definition: QueryDefinition::Legacy(SavedQuery::Text("tidal marsh".into())),
                },
            )
            .unwrap(),
        ],
        Vec::new(),
    );
    store.append_graph(&cmd_graph_rich, &[]).unwrap();

    store.checkpoint().unwrap();

    RichFixture {
        _root: root,
        library_dir,
        present_blob_bytes,
        present_blob_hash,
        missing_blob_hash,
        field_blob_hash,
        card_note,
        review_op,
        work_edition,
    }
}

#[test]
fn round_trip_reproduces_ids_structures_tombstones_alternatives_queries_sources_and_cards() {
    let fixture = build_rich_library();
    let live_before = snapshot_dir_hashes(&fixture.library_dir);

    let export_parent = tempfile::tempdir().unwrap();
    let bundle_dir = export_parent.path().join("export-bundle");

    let export_report =
        export_library_dir(&fixture.library_dir, &bundle_dir, &ExportOptions::default()).unwrap();

    // Live library was strictly read-only.
    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);

    // Attachment inventory includes present blobs and lists missing blobs by hash.
    assert!(
        export_report
            .included_blobs
            .contains(&fixture.present_blob_hash)
    );
    assert!(
        export_report
            .included_blobs
            .contains(&fixture.field_blob_hash)
    );
    assert_eq!(export_report.missing_blobs.len(), 1);
    assert_eq!(
        export_report.missing_blobs[0].sha256,
        fixture.missing_blob_hash
    );

    // Derived caches, credentials, settings, readable copies, and device-id are excluded.
    assert!(!bundle_dir.join("live.sqlite").exists());
    assert!(!bundle_dir.join("graph-v1").exists());
    assert!(!bundle_dir.join("readable").exists());
    assert!(!bundle_dir.join("credentials.json").exists());
    assert!(!bundle_dir.join("ui-settings.json").exists());
    assert!(!bundle_dir.join("device-id").exists());

    // Pre-activation inspection detects conflicts and missing blobs.
    let inspection = validate_bundle(&bundle_dir).unwrap();
    assert_eq!(inspection.library_id, Some(LIBRARY_ID));
    assert_eq!(inspection.manifest.exported_from_device, Some(DEVICE_A));
    assert_eq!(inspection.missing_blobs.len(), 1);
    assert!(inspection.conflicts.conflicted_text_tokens >= 1);
    assert!(inspection.conflicts.conflicted_fields >= 1);
    assert!(inspection.conflicts.conflicted_queries >= 1);
    assert!(inspection.unresolved_references.dangling_edges >= 1);

    // Restore into an isolated new directory.
    let restore_parent = tempfile::tempdir().unwrap();
    let restored_dir = restore_parent.path().join("isolated-restore");
    let restore_report =
        restore_bundle_isolated(&bundle_dir, &restored_dir, &RestoreOptions::default()).unwrap();

    // Library ID is preserved; device ID is fresh and distinct from source.
    assert_eq!(restore_report.library_id, Some(LIBRARY_ID));
    assert_ne!(restore_report.device_id, 0);
    assert_ne!(restore_report.device_id, DEVICE_A);
    assert_eq!(restore_report.exported_from_device, Some(DEVICE_A));
    let written_device: u64 = fs::read_to_string(restored_dir.join("device-id"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(written_device, restore_report.device_id);

    // Present blobs restored byte-for-byte; missing blob remains absent.
    assert_eq!(
        fs::read(restored_dir.join("files").join(&fixture.present_blob_hash)).unwrap(),
        fixture.present_blob_bytes
    );
    assert!(
        !restored_dir
            .join("files")
            .join(&fixture.missing_blob_hash)
            .exists()
    );

    // Compare full histories, snapshots, legacy lifts, sources, and card history.
    let orig_store = Store::open(&fixture.library_dir.join("store"), DEVICE_A).unwrap();
    let orig_history = orig_store.graph_history().unwrap();
    let orig_snapshot = orig_store.project().unwrap();
    let orig_lift = orig_snapshot.lift_legacy();
    drop(orig_store);

    let mut restored_store =
        Store::open(&restore_report.store_root, restore_report.device_id).unwrap();
    let restored_history = restored_store.graph_history().unwrap();
    let restored_snapshot = restored_store.project().unwrap();
    let restored_lift = restored_snapshot.lift_legacy();

    assert_eq!(restored_history.library, Some(LIBRARY_ID));
    assert_eq!(restored_history.legacy, orig_history.legacy);
    assert_eq!(restored_history.commands, orig_history.commands);
    assert_eq!(restored_history.tips(), orig_history.tips());
    assert_eq!(restored_snapshot, orig_snapshot);
    assert_eq!(restored_lift, orig_lift);

    // Explicitly verify Library editions, cards, and append-only reviews.
    let orig_editions: Vec<_> = orig_snapshot.library_editions().collect();
    let restored_editions: Vec<_> = restored_snapshot.library_editions().collect();
    assert_eq!(restored_editions, orig_editions);
    assert!(
        restored_editions
            .iter()
            .any(|(key, _)| *key == fixture.work_edition)
    );

    assert_eq!(
        restored_snapshot.saved_cards(fixture.card_note),
        orig_snapshot.saved_cards(fixture.card_note)
    );
    let restored_reviews: Vec<_> = restored_snapshot.review_events().collect();
    assert_eq!(restored_reviews.len(), 1);
    assert_eq!(restored_reviews[0].0, fixture.review_op);
    assert_eq!(restored_reviews[0].1.grade, 4);

    // Restored store can accept new commands under its fresh device ID while
    // preserving LibraryId and leaving the live library untouched.
    let followup = next_command(
        &restored_history,
        restore_report.device_id,
        LIBRARY_ID,
        vec![
            Subchange::encode(
                Domain::Source,
                1,
                &json!({ "note": "post-restore verification" }),
            )
            .unwrap(),
        ],
        Vec::new(),
    );
    restored_store.append_graph(&followup, &[]).unwrap();
    assert_eq!(
        restored_store.graph_history().unwrap().library,
        Some(LIBRARY_ID)
    );
    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);
}

#[test]
fn missing_blobs_reported_and_strict_mode_refuses_without_touching_live() {
    let fixture = build_rich_library();
    let live_before = snapshot_dir_hashes(&fixture.library_dir);

    let work = tempfile::tempdir().unwrap();
    let bundle_dir = work.path().join("bundle");
    export_library_dir(&fixture.library_dir, &bundle_dir, &ExportOptions::default()).unwrap();

    // Strict restore refuses when blobs are missing and does not create destination.
    let strict_dest = work.path().join("strict-restore");
    let err = restore_bundle_isolated(
        &bundle_dir,
        &strict_dest,
        &RestoreOptions {
            device_id: None,
            allow_missing_blobs: false,
        },
    )
    .unwrap_err();
    assert!(matches!(
        err,
        BundleError::MissingBlobs { count: 1, ref hashes }
            if hashes == &vec![fixture.missing_blob_hash.clone()]
    ));
    assert!(!strict_dest.exists());

    // Deleting a blob that the manifest claims is Included fails as BadInventory.
    fs::remove_file(bundle_dir.join("blobs").join(&fixture.present_blob_hash)).unwrap();
    let err = validate_bundle(&bundle_dir).unwrap_err();
    assert!(matches!(err, BundleError::BadInventory(_)));

    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);
}

#[test]
fn bad_inventory_and_checksum_tampering_rejected_without_touching_live() {
    let fixture = build_rich_library();
    let live_before = snapshot_dir_hashes(&fixture.library_dir);

    let work = tempfile::tempdir().unwrap();

    // Case 1: Tampered checkpoint snapshot.
    let b1 = work.path().join("b1");
    export_library_dir(&fixture.library_dir, &b1, &ExportOptions::default()).unwrap();
    let snap_path = b1.join("authority/checkpoint.snapshot");
    let mut bytes = fs::read(&snap_path).unwrap();
    bytes[0] ^= 0xff;
    fs::write(&snap_path, bytes).unwrap();
    assert!(matches!(
        restore_bundle_isolated(&b1, &work.path().join("r1"), &RestoreOptions::default()),
        Err(BundleError::ChecksumMismatch { .. })
    ));
    assert!(!work.path().join("r1").exists());

    // Case 2: Tampered records.ndjson.
    let b2 = work.path().join("b2");
    export_library_dir(&fixture.library_dir, &b2, &ExportOptions::default()).unwrap();
    fs::write(b2.join("records.ndjson"), b"{\"tampered\":true}\n").unwrap();
    assert!(matches!(
        validate_bundle(&b2),
        Err(BundleError::BadInventory(_) | BundleError::ChecksumMismatch { .. })
    ));

    // Case 3: Tampered manifest.json without updating manifest.sha256.
    let b3 = work.path().join("b3");
    export_library_dir(&fixture.library_dir, &b3, &ExportOptions::default()).unwrap();
    let mut manifest_text = fs::read_to_string(b3.join("manifest.json")).unwrap();
    manifest_text.push(' ');
    fs::write(b3.join("manifest.json"), manifest_text).unwrap();
    assert!(matches!(
        validate_bundle(&b3),
        Err(BundleError::ChecksumMismatch { .. })
    ));

    // Case 4: Tampered blob content (same length, flipped byte).
    let b4 = work.path().join("b4");
    export_library_dir(&fixture.library_dir, &b4, &ExportOptions::default()).unwrap();
    let blob_path = b4.join("blobs").join(&fixture.present_blob_hash);
    let mut blob_bytes = fs::read(&blob_path).unwrap();
    blob_bytes[0] ^= 0x55;
    fs::write(&blob_path, blob_bytes).unwrap();
    assert!(matches!(
        validate_bundle(&b4),
        Err(BundleError::ChecksumMismatch { .. })
    ));

    // Case 5: Drift between records.ndjson and checkpoint (even with recomputed hashes).
    let b5 = work.path().join("b5");
    export_library_dir(&fixture.library_dir, &b5, &ExportOptions::default()).unwrap();
    let records_path = b5.join("records.ndjson");
    let lines: Vec<String> = fs::read_to_string(&records_path)
        .unwrap()
        .lines()
        .skip(1)
        .map(ToOwned::to_owned)
        .collect();
    let truncated_records = format!("{}\n", lines.join("\n"));
    fs::write(&records_path, &truncated_records).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(b5.join("manifest.json")).unwrap()).unwrap();
    manifest["records"]["sha256"] = json!(sha256_hex(truncated_records.as_bytes()));
    manifest["records"]["bytes"] = json!(truncated_records.len());
    manifest["records"]["record_count"] = json!(lines.len());
    let updated_manifest = serde_json::to_vec_pretty(&manifest).unwrap();
    fs::write(b5.join("manifest.json"), &updated_manifest).unwrap();
    fs::write(
        b5.join("manifest.sha256"),
        format!("{}\n", sha256_hex(&updated_manifest)),
    )
    .unwrap();
    assert!(matches!(
        validate_bundle(&b5),
        Err(BundleError::BadInventory(_))
    ));

    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);
}

#[test]
fn interrupted_export_is_reported_and_never_touches_live() {
    let fixture = build_rich_library();
    let live_before = snapshot_dir_hashes(&fixture.library_dir);

    let work = tempfile::tempdir().unwrap();
    let bundle_dir = work.path().join("interrupted");
    export_library_dir(&fixture.library_dir, &bundle_dir, &ExportOptions::default()).unwrap();

    // Missing COMPLETE marker simulates crash before final publication.
    fs::remove_file(bundle_dir.join("COMPLETE")).unwrap();
    let dest = work.path().join("restore-target");
    assert!(matches!(
        restore_bundle_isolated(&bundle_dir, &dest, &RestoreOptions::default()),
        Err(BundleError::InterruptedExport(_))
    ));
    assert!(!dest.exists());

    // Restore COMPLETE marker, set manifest.complete = false, update manifest.sha256.
    fs::write(bundle_dir.join("COMPLETE"), "wros-bundle-v1\n").unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle_dir.join("manifest.json")).unwrap()).unwrap();
    manifest["complete"] = json!(false);
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    fs::write(bundle_dir.join("manifest.json"), &manifest_bytes).unwrap();
    fs::write(
        bundle_dir.join("manifest.sha256"),
        format!("{}\n", sha256_hex(&manifest_bytes)),
    )
    .unwrap();
    assert!(matches!(
        validate_bundle(&bundle_dir),
        Err(BundleError::InterruptedExport(_))
    ));

    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);
}

#[test]
fn unsupported_format_stream_envelope_and_record_versions_rejected_without_touching_live() {
    let fixture = build_rich_library();
    let live_before = snapshot_dir_hashes(&fixture.library_dir);

    let work = tempfile::tempdir().unwrap();

    let rewrite_manifest = |dir: &Path, mutate: &dyn Fn(&mut serde_json::Value)| {
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        mutate(&mut manifest);
        let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        fs::write(dir.join("manifest.json"), &bytes).unwrap();
        fs::write(
            dir.join("manifest.sha256"),
            format!("{}\n", sha256_hex(&bytes)),
        )
        .unwrap();
    };

    // Unsupported bundle format_version.
    let b_fmt = work.path().join("b-fmt");
    export_library_dir(&fixture.library_dir, &b_fmt, &ExportOptions::default()).unwrap();
    rewrite_manifest(&b_fmt, &|m| m["format_version"] = json!(99));
    assert!(matches!(
        validate_bundle(&b_fmt),
        Err(BundleError::UnsupportedFormatVersion(99))
    ));

    // Unsupported record_stream_version.
    let b_stream = work.path().join("b-stream");
    export_library_dir(&fixture.library_dir, &b_stream, &ExportOptions::default()).unwrap();
    rewrite_manifest(&b_stream, &|m| m["record_stream_version"] = json!(42));
    assert!(matches!(
        validate_bundle(&b_stream),
        Err(BundleError::UnsupportedRecordStreamVersion(42))
    ));

    // Unsupported envelope_version.
    let b_env = work.path().join("b-env");
    export_library_dir(&fixture.library_dir, &b_env, &ExportOptions::default()).unwrap();
    rewrite_manifest(&b_env, &|m| m["envelope_version"] = json!(7));
    assert!(matches!(
        validate_bundle(&b_env),
        Err(BundleError::UnsupportedEnvelopeVersion(7))
    ));

    // Unknown versioned record in records.ndjson: preserved during inspection,
    // blocks activation on isolated restore.
    let b_rec = work.path().join("b-rec");
    export_library_dir(&fixture.library_dir, &b_rec, &ExportOptions::default()).unwrap();
    let records_path = b_rec.join("records.ndjson");
    let mut records_text = fs::read_to_string(&records_path).unwrap();
    let existing_count = records_text.lines().count();
    records_text.push_str(
        "{\"record_version\":2,\"kind\":\"future_sync_anchor\",\"payload\":{\"epoch\":1}}\n",
    );
    fs::write(&records_path, &records_text).unwrap();
    rewrite_manifest(&b_rec, &|m| {
        m["records"]["sha256"] = json!(sha256_hex(records_text.as_bytes()));
        m["records"]["bytes"] = json!(records_text.len());
        m["records"]["record_count"] = json!(existing_count + 1);
    });

    let inspection = validate_bundle(&b_rec).unwrap();
    assert_eq!(inspection.unknown_records.len(), 1);
    assert_eq!(inspection.unknown_records[0].kind, "future_sync_anchor");
    assert_eq!(inspection.unknown_records[0].record_version, 2);

    let plan = plan_isolated_restore(&b_rec, &RestoreOptions::default()).unwrap();
    assert!(!plan.can_activate);
    assert!(!plan.blockers.is_empty());

    let dest = work.path().join("r-rec");
    assert!(matches!(
        restore_bundle_isolated(&b_rec, &dest, &RestoreOptions::default()),
        Err(BundleError::UnsupportedRecordVersion {
            ref kind,
            version: 2
        }) if kind == "future_sync_anchor"
    ));
    assert!(!dest.exists());

    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);
}

#[test]
fn isolated_restore_refuses_live_destination_and_reused_device_id() {
    let fixture = build_rich_library();
    let live_before = snapshot_dir_hashes(&fixture.library_dir);

    let work = tempfile::tempdir().unwrap();
    let bundle_dir = work.path().join("bundle");
    export_library_dir(&fixture.library_dir, &bundle_dir, &ExportOptions::default()).unwrap();

    // Refuses restoring into the live library directory.
    assert!(matches!(
        restore_bundle_isolated(
            &bundle_dir,
            &fixture.library_dir,
            &RestoreOptions::default()
        ),
        Err(BundleError::DestinationNotIsolated(_))
    ));

    // Refuses reusing the exporting device ID.
    let dest = work.path().join("reused-device");
    assert!(matches!(
        restore_bundle_isolated(
            &bundle_dir,
            &dest,
            &RestoreOptions {
                device_id: Some(DEVICE_A),
                allow_missing_blobs: true,
            }
        ),
        Err(BundleError::ReusedDeviceId(DEVICE_A))
    ));
    assert!(!dest.exists());

    // Refuses reserved device ID 0.
    let dest_zero = work.path().join("zero-device");
    assert!(matches!(
        restore_bundle_isolated(
            &bundle_dir,
            &dest_zero,
            &RestoreOptions {
                device_id: Some(0),
                allow_missing_blobs: true,
            }
        ),
        Err(BundleError::InvalidDeviceId)
    ));
    assert!(!dest_zero.exists());

    assert_eq!(snapshot_dir_hashes(&fixture.library_dir), live_before);
}

#[test]
fn authority_boundary_pin_enumerate_classify_and_media_resolution() {
    let fixture = build_rich_library();

    // 1. Pin and enumerate from store directory on disk.
    let pinned_disk = pin_store_dir(&fixture.library_dir.join("store")).unwrap();
    assert_eq!(pinned_disk.library_id, Some(LIBRARY_ID));
    assert!(pinned_disk.revision().is_some());
    assert!(pinned_disk.coverage.generation.is_some());

    // 2. Bounded update enumeration after an earlier frontier.
    let mut local = PagedLoroStore::new(DEVICE_A).unwrap();
    let e1 = Edit {
        id: op(DEVICE_A, 1),
        dependencies: BTreeSet::new(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: "First note".into(),
            tag: None,
        },
    };
    local.append(e1.clone()).unwrap();
    let early_pin = pin_replica(&local).unwrap();

    let mut peer = PagedLoroStore::restore(DEVICE_B, &early_pin.checkpoint).unwrap();
    let e2 = Edit {
        id: op(DEVICE_B, 2),
        dependencies: [op(DEVICE_A, 1)].into(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: "Second note".into(),
            tag: None,
        },
    };
    let e3 = Edit {
        id: op(DEVICE_B, 3),
        dependencies: [op(DEVICE_B, 2)].into(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: "Third note".into(),
            tag: None,
        },
    };
    peer.append(e2.clone()).unwrap();
    peer.append(e3.clone()).unwrap();

    let full_slice = enumerate_updates_since(&peer, &early_pin.frontier, 1024 * 1024).unwrap();
    assert!(!full_slice.truncated);
    assert_eq!(full_slice.edits.len(), 2);

    let tiny_slice = enumerate_updates_since(&peer, &early_pin.frontier, 1).unwrap();
    assert!(tiny_slice.truncated);

    // 3. Validate and classify incoming candidates without mutating `local`.
    let applied = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: full_slice.sha256.clone(),
            edits: full_slice.edits.clone(),
            commands: full_slice.commands.clone(),
        },
    );
    assert!(applied.verified_receipt);
    assert_eq!(applied.outcome, ImportOutcome::Applied);
    assert_eq!(applied.new_legacy_count, 2);

    // Already present (idempotent repeat).
    let already_bytes = serde_json::to_vec(&(&vec![e1.clone()], &Vec::<Command>::new())).unwrap();
    let already = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: sha256_hex(&already_bytes),
            edits: vec![e1.clone()],
            commands: Vec::new(),
        },
    );
    assert_eq!(already.outcome, ImportOutcome::AlreadyPresent);
    assert_eq!(already.already_present_count, 1);

    // Waiting for dependencies (send e3 without e2).
    let waiting_bytes = serde_json::to_vec(&(&vec![e3.clone()], &Vec::<Command>::new())).unwrap();
    let waiting = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: sha256_hex(&waiting_bytes),
            edits: vec![e3],
            commands: Vec::new(),
        },
    );
    assert!(matches!(
        waiting.outcome,
        ImportOutcome::WaitingForDependencies { ref missing_legacy, .. }
            if missing_legacy.contains(&op(DEVICE_B, 2))
    ));

    // Reused ID with different payload -> ReusedIdConflict.
    let conflicting = Edit {
        id: op(DEVICE_A, 1),
        dependencies: BTreeSet::new(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: "Tampered different text".into(),
            tag: None,
        },
    };
    let conflict_bytes =
        serde_json::to_vec(&(&vec![conflicting.clone()], &Vec::<Command>::new())).unwrap();
    let conflict = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: sha256_hex(&conflict_bytes),
            edits: vec![conflicting],
            commands: Vec::new(),
        },
    );
    assert_eq!(
        conflict.outcome,
        ImportOutcome::ReusedIdConflict {
            id: OperationId::Legacy(op(DEVICE_A, 1))
        }
    );

    // Damaged receipt hash -> Damaged with verified_receipt == false.
    let damaged = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: "0".repeat(64),
            edits: vec![e2],
            commands: Vec::new(),
        },
    );
    assert!(!damaged.verified_receipt);
    assert!(matches!(damaged.outcome, ImportOutcome::Damaged { .. }));

    // Unsupported envelope version -> Unsupported.
    let unsupported_cmd = Command {
        version: 99,
        library: LIBRARY_ID,
        id: GraphOpId {
            clock: 10,
            device: DEVICE_B,
        },
        dependencies: BTreeSet::new(),
        changes: vec![Subchange::encode(Domain::Items, 1, &"future").unwrap()],
        legacy: Vec::new(),
    };
    let unsupported_bytes =
        serde_json::to_vec(&(&Vec::<Edit>::new(), &vec![unsupported_cmd.clone()])).unwrap();
    let unsupported = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: sha256_hex(&unsupported_bytes),
            edits: Vec::new(),
            commands: vec![unsupported_cmd],
        },
    );
    assert!(matches!(
        unsupported.outcome,
        ImportOutcome::Unsupported { .. }
    ));

    // 4. Media resolution boundary: enumerate, verify bytes, report availability.
    let orig_store = Store::open(&fixture.library_dir.join("store"), DEVICE_A).unwrap();
    let history = orig_store.graph_history().unwrap();
    let reqs = enumerate_required_blobs(&history).unwrap();
    let req_hashes: BTreeSet<_> = reqs.iter().map(|r| r.sha256.clone()).collect();
    assert!(req_hashes.contains(&fixture.present_blob_hash));
    assert!(req_hashes.contains(&fixture.missing_blob_hash));
    assert!(req_hashes.contains(&fixture.field_blob_hash));

    verify_blob_bytes(
        &fixture.present_blob_bytes,
        &fixture.present_blob_hash,
        Some(fixture.present_blob_bytes.len() as u64),
    )
    .unwrap();
    assert!(matches!(
        verify_blob_bytes(b"wrong bytes", &fixture.present_blob_hash, None),
        Err(BundleError::ChecksumMismatch { .. })
    ));

    let resolutions =
        resolve_media_inventory(&history, Some(&fixture.library_dir.join("files"))).unwrap();
    let present_res = resolutions
        .iter()
        .find(|r| r.requirement.sha256 == fixture.present_blob_hash)
        .unwrap();
    assert!(matches!(
        present_res.availability,
        BlobAvailability::Available { .. }
    ));
    let missing_res = resolutions
        .iter()
        .find(|r| r.requirement.sha256 == fixture.missing_blob_hash)
        .unwrap();
    assert_eq!(missing_res.availability, BlobAvailability::Missing);
}
