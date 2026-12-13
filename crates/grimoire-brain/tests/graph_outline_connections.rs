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
