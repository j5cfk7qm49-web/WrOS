#![cfg(test)]
#![cfg(feature = "runtime")]

//! Brain session 11: connections, types, fields, conflicts and queries for the
//! terminal Outline, on `PagedBrain`.

use chrono::NaiveDate;
use grimoire_brain::bounded_store::{Direction, PagedBrain, edge_id_text};
use grimoire_brain::graph::edges::UnavailableEndpoint;
use grimoire_brain::model::{NodeId, Place};

const DEVICE: u64 = 7;

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    brain: PagedBrain,
    today: NodeId,
    claim: NodeId,
    source: NodeId,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let mut brain = PagedBrain::open(&root, DEVICE).unwrap();
        let today = brain.ensure_today(date()).unwrap();
        let claim = brain
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Remote work helps focus",
            )
            .unwrap();
        let source = brain
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: Some(claim),
                },
                "Survey of 400 writers",
            )
            .unwrap();
        Self {
            _dir: dir,
            root,
            brain,
            today,
            claim,
            source,
        }
    }

    fn reopen(&mut self) {
        let temporary =
            PagedBrain::open(self._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
        drop(std::mem::replace(&mut self.brain, temporary));
        self.brain = PagedBrain::open(&self.root, DEVICE).unwrap();
    }
}

#[test]
fn a_simple_link_is_listed_both_ways_and_kept_after_reopening() {
    let mut f = Fixture::new();
    let change = f.brain.add_link(f.claim, f.source).unwrap();

    let out = f.brain.connections(f.claim, Direction::Outgoing).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].edge, change.edge);
    assert_eq!(out[0].kind, "link");
    assert!(!out[0].named);
    assert_eq!(out[0].other, f.source);
    assert_eq!(out[0].other_title, "Survey of 400 writers");

    let back = f.brain.connections(f.source, Direction::Incoming).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].other, f.claim);

    f.reopen();
    let out = f.brain.connections(f.claim, Direction::Outgoing).unwrap();
    assert_eq!(out.len(), 1, "the link survives a reopen");
    assert!(out[0].id_text().starts_with("edge:"));
}

#[test]
fn parallel_edges_are_separate_and_undo_takes_back_only_its_own() {
    let mut f = Fixture::new();
    let first = f.brain.add_link(f.claim, f.source).unwrap();
    let second = f
        .brain
        .add_relationship(f.claim, f.source, Direction::Outgoing, "cites", None)
        .unwrap();
    let third = f.brain.add_link(f.claim, f.source).unwrap();
    assert_ne!(first.edge, third.edge, "two links between the same notes");

    let out = f.brain.connections(f.claim, Direction::Outgoing).unwrap();
    assert_eq!(out.len(), 3);

    f.brain.undo_connection_change(second).unwrap();
    let out = f.brain.connections(f.claim, Direction::Outgoing).unwrap();
    let edges: Vec<_> = out.iter().map(|row| row.edge).collect();
    assert_eq!(out.len(), 2);
    assert!(edges.contains(&first.edge));
    assert!(edges.contains(&third.edge));
    assert!(!edges.contains(&second.edge));
}

#[test]
fn a_named_relationship_reads_from_the_other_side_and_reuses_its_kind() {
    let mut f = Fixture::new();
    // "Survey supports Remote work", added while standing on the claim.
    let change = f
        .brain
        .add_relationship(
            f.claim,
            f.source,
            Direction::Incoming,
            "supports",
            Some("page 12, table 3"),
        )
        .unwrap();

    let incoming = f.brain.connections(f.claim, Direction::Incoming).unwrap();
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].kind, "supports");
    assert!(incoming[0].named);
    assert_eq!(incoming[0].other, f.source);
    assert_eq!(incoming[0].details.as_deref(), Some("page 12, table 3"));

    let outgoing = f.brain.connections(f.source, Direction::Outgoing).unwrap();
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].edge, change.edge);

    let details = f.brain.relationship_details(change.edge).unwrap();
    assert_eq!(details.kind, "supports");
    assert_eq!(details.from.item, f.source);
    assert_eq!(details.to.item, f.claim);
    assert!(details.live);
    assert!(details.alternatives.is_empty());

    f.brain
        .add_relationship(f.today, f.source, Direction::Incoming, "Supports", None)
        .unwrap();
    assert_eq!(
        f.brain.relationship_kinds().unwrap(),
        vec!["supports".to_owned()],
        "the same name in another case is the same kind"
    );
}

#[test]
fn removing_one_connection_keeps_both_notes_and_the_others() {
    let mut f = Fixture::new();
    let keep = f.brain.add_link(f.claim, f.source).unwrap();
    let drop = f
        .brain
        .add_relationship(f.claim, f.source, Direction::Outgoing, "cites", None)
        .unwrap();
    f.brain.remove_connection(drop.edge).unwrap();

    let out = f.brain.connections(f.claim, Direction::Outgoing).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].edge, keep.edge);
    assert!(!f.brain.relationship_details(drop.edge).unwrap().live);
    assert!(f.brain.connections(f.source, Direction::Incoming).is_ok());
    assert!(
        f.brain.remove_connection(drop.edge).is_err(),
        "a removed connection can't be removed twice"
    );
}

#[test]
fn a_deleted_end_is_shown_by_its_id_with_how_to_get_it_back() {
    let mut f = Fixture::new();
    let change = f.brain.add_link(f.claim, f.source).unwrap();
    f.brain.delete_everywhere(f.source).unwrap();

    let out = f.brain.connections(f.claim, Direction::Outgoing).unwrap();
    assert_eq!(out.len(), 1, "the edge stays when its end is deleted");
    assert_eq!(out[0].other, f.source);
    assert_eq!(out[0].unavailable, Some(UnavailableEndpoint::Deleted));

    let details = f.brain.relationship_details(change.edge).unwrap();
    assert_eq!(details.to.item, f.source);
    assert_eq!(details.to.unavailable, Some(UnavailableEndpoint::Deleted));
    assert!(details.to.recovery.as_deref().unwrap().contains("Restore"));
    assert!(edge_id_text(change.edge).starts_with("edge:"));
}

#[test]
fn a_connection_to_an_unknown_note_is_refused() {
    let mut f = Fixture::new();
    let stranger = NodeId::Today(NaiveDate::from_ymd_opt(1999, 1, 1).unwrap());
    assert!(f.brain.add_link(f.claim, stranger).is_err());
    assert!(
        f.brain
            .connections(f.claim, Direction::Outgoing)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_relationship_needs_a_name() {
    let mut f = Fixture::new();
    assert!(
        f.brain
            .add_relationship(f.claim, f.source, Direction::Outgoing, "   ", None)
            .is_err()
    );
}

// Types, fields, incomplete items and conflicts.

use grimoire_brain::graph::fields::ValueKind;

#[test]
fn rc36_maj_b_006_ambiguous_fields_never_pick_an_arbitrary_type() {
    let mut f = Fixture::new();
    for ty in ["Interview", "Source"] {
        f.brain.add_type(f.source, ty).unwrap();
        f.brain
            .add_field_to_type(ty, "Date", ValueKind::Date, false, true)
            .unwrap();
    }
    assert!(f.brain.field_named(f.source, " date ").is_err());
    assert_eq!(f.brain.field_named(f.source, "other").unwrap(), None);
}

#[test]
fn an_item_can_have_two_types_and_gets_both_types_fields() {
    let mut f = Fixture::new();
    f.brain.add_type(f.source, "Interview").unwrap();
    f.brain.add_type(f.source, "Source").unwrap();
    assert!(
        f.brain.add_type(f.source, "interview").is_err(),
        "the same type twice is refused"
    );
    f.brain
        .add_field_to_type("Interview", "Interview date", ValueKind::Date, true, false)
        .unwrap();
    f.brain
        .add_field_to_type("Source", "Publisher", ValueKind::Text, false, true)
        .unwrap();

    let schema = f.brain.item_schema(f.source).unwrap();
    assert_eq!(schema.types, vec!["Interview", "Source"]);
    let names: Vec<_> = schema
        .fields
        .iter()
        .map(|line| line.name.as_str())
        .collect();
    assert_eq!(names, vec!["Interview date", "Publisher"]);
    let date = &schema.fields[0];
    assert!(date.essential);
    assert!(!date.shown, "hidden by default");
    assert!(date.incomplete);
    assert_eq!(date.from_types, vec!["Interview"]);
}

#[test]
fn a_quick_note_without_its_essential_field_saves_and_is_listed_until_filled() {
    let mut f = Fixture::new();
    f.brain.add_type(f.source, "Interview").unwrap();
    let field = f
        .brain
        .add_field_to_type("Interview", "Interview date", ValueKind::Date, true, false)
        .unwrap();

    let incomplete = f.brain.incomplete_items().unwrap();
    assert_eq!(incomplete.len(), 1);
    assert_eq!(incomplete[0].item, f.source);
    assert_eq!(incomplete[0].missing, vec!["Interview date"]);

    f.brain
        .set_field_text(f.source, field, "2026-12-01")
        .unwrap();
    assert!(f.brain.incomplete_items().unwrap().is_empty());
    f.reopen();
    let schema = f.brain.item_schema(f.source).unwrap();
    assert_eq!(schema.fields[0].values, vec!["2026-12-01"]);
}

#[test]
fn tightening_permitted_values_keeps_old_values_and_flags_exceptions() {
    let mut f = Fixture::new();
    f.brain.add_type(f.claim, "Claim").unwrap();
    f.brain.add_type(f.source, "Claim").unwrap();
    let field = f
        .brain
        .add_field_to_type("Claim", "Status", ValueKind::Text, false, true)
        .unwrap();
    f.brain.set_field_text(f.claim, field, "open").unwrap();
    f.brain.set_field_text(f.source, field, "maybe").unwrap();

    let preview = f
        .brain
        .preview_permitted_values(field, &["open", "settled"])
        .unwrap();
    assert_eq!(preview.affected.len(), 2);
    assert_eq!(preview.exceptions(), 1);
    assert_eq!(preview.affected[0].value, "maybe");
    assert!(preview.affected[0].exception);
    assert_eq!(
        f.brain.item_schema(f.source).unwrap().fields[0].problems,
        Vec::<String>::new(),
        "a preview saves nothing"
    );

    f.brain.apply_permitted_values(&preview).unwrap();
    let source = f.brain.item_schema(f.source).unwrap();
    assert_eq!(
        source.fields[0].values,
        vec!["maybe"],
        "the old value stays"
    );
    assert_eq!(
        source.fields[0].problems,
        vec!["isn't one of the permitted values"]
    );
}

#[test]
fn a_stale_permitted_values_preview_is_not_saved() {
    let mut f = Fixture::new();
    f.brain.add_type(f.claim, "Claim").unwrap();
    let field = f
        .brain
        .add_field_to_type("Claim", "Status", ValueKind::Text, false, true)
        .unwrap();
    let preview = f.brain.preview_permitted_values(field, &["open"]).unwrap();
    f.brain.set_field_text(f.claim, field, "maybe").unwrap();
    assert!(f.brain.apply_permitted_values(&preview).is_err());
    assert!(
        f.brain.item_schema(f.claim).unwrap().fields[0]
            .problems
            .is_empty()
    );
}

#[test]
fn a_value_conflict_is_listed_and_resolved_by_keeping_one_version() {
    let mut f = Fixture::new();
    f.brain.add_type(f.claim, "Claim").unwrap();
    let field = f
        .brain
        .add_field_to_type("Claim", "Status", ValueKind::Text, false, true)
        .unwrap();
    f.brain.set_field_text(f.claim, field, "open").unwrap();
    f.brain
        .set_field_text_concurrently(f.claim, field, "settled")
        .unwrap();

    let conflicts = f.brain.value_conflicts().unwrap();
    assert_eq!(conflicts.len(), 1);
    let mut versions = conflicts[0].versions.clone();
    versions.sort();
    assert_eq!(versions, vec!["open", "settled"]);
    let keep = conflicts[0]
        .versions
        .iter()
        .position(|value| value == "settled")
        .unwrap();
    f.brain.resolve_value_conflict(&conflicts[0], keep).unwrap();

    assert!(f.brain.value_conflicts().unwrap().is_empty());
    assert_eq!(
        f.brain.item_schema(f.claim).unwrap().fields[0].values,
        vec!["settled"]
    );
}

// Advanced queries.

use grimoire_brain::bounded_store::{QueryRun, QueryState};
use std::time::Duration;

#[test]
fn a_query_joins_a_relationship_and_returns_item_rows_by_title() {
    let mut f = Fixture::new();
    f.brain
        .add_relationship(f.claim, f.source, Direction::Incoming, "supports", None)
        .unwrap();
    let mut run = QueryRun::new(
        "return (?i) where edge(?e, ?i, @supports, @\"Remote work helps focus\").".to_owned(),
    );
    run.start(&mut f.brain).unwrap();
    run.wait(Duration::from_secs(10));
    let QueryState::Done { rows, truncated } = &run.state else {
        panic!("expected rows, got {:?}", run.state);
    };
    assert!(!truncated);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].items,
        vec![(f.source, "Survey of 400 writers".to_owned())]
    );
}

#[test]
fn a_query_by_type_and_field_finds_incomplete_notes() {
    let mut f = Fixture::new();
    f.brain.add_type(f.source, "Interview").unwrap();
    f.brain
        .add_field_to_type("Interview", "Interview date", ValueKind::Date, true, false)
        .unwrap();
    let mut run =
        QueryRun::new("return (?i) where type(?i, @Interview), incomplete(?i).".to_owned());
    run.start(&mut f.brain).unwrap();
    run.wait(Duration::from_secs(10));
    let QueryState::Done { rows, .. } = &run.state else {
        panic!("expected rows, got {:?}", run.state);
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].items[0].0, f.source);
}

#[test]
fn cancelling_a_query_keeps_its_text_to_edit() {
    let mut f = Fixture::new();
    let text = "return (?i) where item(?i).".to_owned();
    let mut run = QueryRun::new(text.clone());
    run.start(&mut f.brain).unwrap();
    assert!(run.is_running());
    run.cancel();
    assert!(!run.poll(), "a cancelled run's late result is dropped");
    let QueryState::Stopped(message) = &run.state else {
        panic!("expected a stop, got {:?}", run.state);
    };
    assert!(message.contains("cancelled"));
    assert_eq!(run.text, text);

    run.start(&mut f.brain).unwrap();
    run.wait(Duration::from_secs(10));
    assert!(matches!(run.state, QueryState::Done { .. }), "runs again");
}

#[test]
fn a_query_that_runs_out_of_time_keeps_its_text() {
    let mut f = Fixture::new();
    let text = "return (?i) where item(?i).".to_owned();
    let mut run = QueryRun::new(text.clone()).with_time_limit(Duration::ZERO);
    run.start(&mut f.brain).unwrap();
    run.wait(Duration::from_secs(10));
    let QueryState::Stopped(message) = &run.state else {
        panic!("expected a stop, got {:?}", run.state);
    };
    assert!(message.contains("still here"));
    assert_eq!(run.text, text);
}

#[test]
fn a_query_with_a_mistake_says_so_without_running() {
    let mut f = Fixture::new();
    let mut run = QueryRun::new("return (?i) where".to_owned());
    run.start(&mut f.brain).unwrap();
    let QueryState::Stopped(message) = &run.state else {
        panic!("expected a stop, got {:?}", run.state);
    };
    assert!(message.starts_with("This query can't run"));
}

#[test]
fn a_text_query_finds_words_below_a_notes_first_line() {
    let mut f = Fixture::new();
    let note = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.today),
                after: Some(f.source),
            },
            "Field notes\nThe lighthouse keeper kept a tide log",
        )
        .unwrap();
    let mut run = QueryRun::new("return (?i) where text(?i, \"lighthouse\").".to_owned());
    run.start(&mut f.brain).unwrap();
    run.wait(Duration::from_secs(10));
    let QueryState::Done { rows, .. } = &run.state else {
        panic!("expected rows, got {:?}", run.state);
    };
    assert_eq!(rows.len(), 1, "the word is in the note's second line");
    assert_eq!(rows[0].items, vec![(note, "Field notes".to_owned())]);
}

/// Measures how long starting a query takes on the caller's thread in a
/// large library. Run with `--release --ignored` and `--nocapture`.
#[test]
#[ignore]
fn starting_a_query_in_a_large_library_is_measured() {
    let mut f = Fixture::new();
    let mut after = Some(f.source);
    for n in 0..5_000 {
        after = Some(
            f.brain
                .create_note_with_text(
                    Place {
                        parent: Some(f.today),
                        after,
                    },
                    &format!("Note {n}\nSome words about item {n} and the tide"),
                )
                .unwrap(),
        );
    }
    f.brain
        .add_relationship(f.claim, f.source, Direction::Incoming, "supports", None)
        .unwrap();
    let mut run = QueryRun::new("return (?i) where text(?i, \"tide\").".to_owned());
    let started = std::time::Instant::now();
    run.start(&mut f.brain).unwrap();
    let start = started.elapsed();
    run.wait(Duration::from_secs(60));
    eprintln!("start on caller: {start:?}, total: {:?}", started.elapsed());
    assert!(
        matches!(run.state, QueryState::Done { .. }),
        "{:?}",
        run.state
    );
}

#[test]
fn resolving_a_value_conflict_leaves_an_unseen_concurrent_version_open() {
    let mut f = Fixture::new();
    f.brain.add_type(f.claim, "Claim").unwrap();
    let field = f
        .brain
        .add_field_to_type("Claim", "Status", ValueKind::Text, false, true)
        .unwrap();
    f.brain.set_field_text(f.claim, field, "open").unwrap();
    f.brain
        .set_field_text_concurrently(f.claim, field, "settled")
        .unwrap();
    // The writer opens Conflicts and sees two versions.
    let conflicts = f.brain.value_conflicts().unwrap();
    assert_eq!(conflicts.len(), 1);
    let keep = conflicts[0]
        .versions
        .iter()
        .position(|value| value == "settled")
        .unwrap();
    // Another device writes a third version before the writer chooses.
    f.brain
        .set_field_text_concurrently(f.claim, field, "withdrawn")
        .unwrap();
    f.brain.resolve_value_conflict(&conflicts[0], keep).unwrap();

    let remaining = f.brain.value_conflicts().unwrap();
    assert_eq!(remaining.len(), 1, "a version nobody saw stays in conflict");
    let mut versions = remaining[0].versions.clone();
    versions.sort();
    assert_eq!(versions, vec!["settled", "withdrawn"]);
}

#[test]
fn a_placed_query_sees_live_outline_placements() {
    let mut f = Fixture::new();
    let child = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.claim),
                after: None,
            },
            "Tidal marsh erosion",
        )
        .unwrap();
    let mut run =
        QueryRun::new("return (?i) where placed(?p, @\"Remote work helps focus\", ?i).".to_owned());
    run.start(&mut f.brain).unwrap();
    run.wait(Duration::from_secs(10));
    let QueryState::Done { rows, .. } = &run.state else {
        panic!("expected rows, got {:?}", run.state);
    };
    assert_eq!(rows.len(), 1, "placed() must see live outline placements");
    assert_eq!(rows[0].items[0].0, child);
}
