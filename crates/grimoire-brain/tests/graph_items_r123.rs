#![cfg(test)]
//! Round 123 tests for Finding 1 (4906653571): plain v1 inserts and moves
//! with an `after` anchor keep the place Go back (RC35) shows after a
//! mirrored reorder, and converge across two and three writers.

use std::collections::BTreeSet;

use grimoire_brain::graph::LibraryId;
use grimoire_brain::graph::items::{
    ItemGraph, OrderKey, Parent, PlacementId, create_item_command, move_placement_command,
};
use grimoire_brain::graph::publication::History;
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const LIB: LibraryId = LibraryId(9231);
const DEV_A: u64 = 101;
const DEV_B: u64 = 202;
const DEV_C: u64 = 303;

struct Writer {
    _dir: tempfile::TempDir,
    store: Store,
    device: u64,
}

impl Writer {
    fn new(device: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), device).unwrap();
        Self {
            _dir: dir,
            store,
            device,
        }
    }

    fn history(&self) -> History {
        self.store.graph_history().unwrap()
    }

    fn graph(&self) -> ItemGraph {
        ItemGraph::replay(&self.history()).unwrap()
    }

    fn import(&mut self, bytes: &[u8]) {
        self.store.import(bytes).unwrap();
    }

    /// Append a v1 edit using only the v1 legacy clock and tips, as an RC35
    /// ("Go back") build would without knowing about graph command clocks.
    fn append_rc35(&mut self, change: Change) -> (OpId, Vec<u8>) {
        let history = self.history();
        let max_v1_clock = history.legacy.keys().next_back().map_or(0, |op| op.clock);
        let (_, dependencies) = history.next_legacy(self.device).unwrap();
        let id = OpId {
            clock: max_v1_clock + 1,
            device: self.device,
        };
        let bytes = self
            .store
            .append(Edit {
                id,
                dependencies,
                change,
            })
            .unwrap();
        (id, bytes)
    }

    fn create_item(
        &mut self,
        parent: Parent,
        after: Option<PlacementId>,
        text: &str,
    ) -> (NodeId, PlacementId, Vec<u8>) {
        let prepared = create_item_command(
            &self.history(),
            LIB,
            self.device,
            parent,
            after,
            text.into(),
            None,
        )
        .unwrap();
        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (
            prepared.created_item.unwrap(),
            prepared.created_placement.unwrap(),
            bytes,
        )
    }

    fn move_placement(
        &mut self,
        id: PlacementId,
        parent: Parent,
        after: Option<PlacementId>,
    ) -> Vec<u8> {
        let prepared =
            move_placement_command(&self.history(), LIB, self.device, id, parent, after).unwrap();
        self.store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap()
    }

    fn go_back_root(&self) -> Vec<NodeId> {
        self.store.project().unwrap().children(None)
    }

    fn graph_root(&self) -> Vec<NodeId> {
        self.graph()
            .children(Parent::Root)
            .into_iter()
            .map(|placement| placement.child)
            .collect()
    }
}

fn root_placement(graph: &ItemGraph, item: NodeId) -> PlacementId {
    graph
        .children(Parent::Root)
        .iter()
        .find(|placement| placement.child == item)
        .map(|placement| placement.id)
        .unwrap()
}

/// Two writers: RC35 inserts and moves notes with `after` anchors after RC36
/// has created and reordered notes with mirrored moves. Both devices converge
/// to the exact same graph and match Go back's sibling order.
#[test]
fn old_build_insert_and_move_after_mirrored_reorder_converge_two_writers_r123() {
    let mut old = Writer::new(DEV_A);
    let mut new = Writer::new(DEV_B);

    let (a_op, ua) = old.append_rc35(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let a = NodeId::Note(a_op);
    let (b_op, ub) = old.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "B".into(),
        tag: None,
    });
    let b = NodeId::Note(b_op);
    let (e_op, ue) = old.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(b),
        },
        text: "E".into(),
        tag: None,
    });
    let e = NodeId::Note(e_op);

    new.import(&ua);
    new.import(&ub);
    new.import(&ue);

    // RC36 inserts C after A -> [A, C, B, E], then moves E after C -> [A, C, E, B].
    let after_a = root_placement(&new.graph(), a);
    let (c, c_place, uc) = new.create_item(Parent::Root, Some(after_a), "C");
    let e_place = root_placement(&new.graph(), e);
    let ue_move = new.move_placement(e_place, Parent::Root, Some(c_place));

    old.import(&uc);
    old.import(&ue_move);
    assert_eq!(old.go_back_root(), vec![a, c, e, b]);

    // RC35 inserts D after C (using an RC35 v1 clock that ties cmd's clock),
    // then moves B after D -> [A, C, D, B, E].
    let (d_op, ud) = old.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(c),
        },
        text: "D".into(),
        tag: None,
    });
    let d = NodeId::Note(d_op);
    assert_eq!(old.go_back_root(), vec![a, c, d, e, b]);

    let (_, ub_move) = old.append_rc35(Change::Move {
        node: b,
        place: Place {
            parent: None,
            after: Some(d),
        },
    });
    assert_eq!(old.go_back_root(), vec![a, c, d, b, e]);

    new.import(&ud);
    new.import(&ub_move);

    assert_eq!(new.graph_root(), vec![a, c, d, b, e]);
    assert_eq!(old.graph_root(), vec![a, c, d, b, e]);
    assert_eq!(old.graph(), new.graph());
}

/// Three writers: two RC35 devices concurrently insert after a note that RC36
/// placed by mirrored reorder, while RC36 also inserts a note concurrently.
/// Every delivery order converges to the same `ItemGraph` and preserves the
/// Go-back order among the anchored notes.
#[test]
fn three_writers_concurrent_v1_inserts_after_mirrored_reorder_converge_r123() {
    let mut old_a = Writer::new(DEV_A);
    let mut new_b = Writer::new(DEV_B);
    let mut old_c = Writer::new(DEV_C);

    let (a_op, ua) = old_a.append_rc35(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let a = NodeId::Note(a_op);
    let (b_op, ub) = old_a.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "B".into(),
        tag: None,
    });
    let b = NodeId::Note(b_op);
    let (x_op, ux) = old_a.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "X".into(),
        tag: None,
    });
    let x = NodeId::Note(x_op);

    for peer in [&mut new_b, &mut old_c] {
        peer.import(&ua);
        peer.import(&ub);
        peer.import(&ux);
    }

    // RC36 inserts C after X -> [A, X, C, B].
    let after_x = root_placement(&new_b.graph(), x);
    let (c, _c_place, uc) = new_b.create_item(Parent::Root, Some(after_x), "C");
    old_a.import(&uc);
    old_c.import(&uc);
    assert_eq!(old_a.go_back_root(), vec![a, x, c, b]);
    assert_eq!(old_c.go_back_root(), vec![a, x, c, b]);

    // Concurrently: old_a inserts D after C, old_c inserts E after C, and
    // new_b inserts F after X.
    let (d_op, ud) = old_a.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(c),
        },
        text: "D".into(),
        tag: None,
    });
    let d = NodeId::Note(d_op);
    let (e_op, ue) = old_c.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(c),
        },
        text: "E".into(),
        tag: None,
    });
    let e = NodeId::Note(e_op);
    let (f, _, uf) = new_b.create_item(Parent::Root, Some(after_x), "F");

    // Deliver the three concurrent updates in different orders to three peers.
    old_a.import(&ue);
    old_a.import(&uf);

    new_b.import(&ud);
    new_b.import(&ue);

    old_c.import(&uf);
    old_c.import(&ud);

    // Every device converges to the exact same ItemGraph.
    let g_a = old_a.graph();
    let g_b = new_b.graph();
    let g_c = old_c.graph();
    assert_eq!(g_a, g_b);
    assert_eq!(g_b, g_c);

    // In Go back, both D and E land after C and before B (E before D because
    // E's OpId sorts after D's when both anchor on C).
    let root = old_a.graph_root();
    let go_back = old_a.go_back_root();
    assert_eq!(root.len(), 7);
    assert_eq!(
        root.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([a, x, f, c, e, d, b])
    );
    assert_eq!(root, go_back);
    let pos = |node: NodeId| root.iter().position(|&n| n == node).unwrap();
    assert!(pos(c) < pos(e));
    assert!(pos(e) < pos(d));
    assert!(pos(d) < pos(b));
}

/// Three writers: an RC35 insert happens offline concurrently with the very
/// first mirrored reorder from RC36. Every device converges and preserves the
/// pre-reorder notes' relative order with the newly inserted notes.
#[test]
fn three_writers_concurrent_v1_insert_and_first_mirrored_reorder_converge_r123() {
    let mut old_a = Writer::new(DEV_A);
    let mut new_b = Writer::new(DEV_B);
    let mut old_c = Writer::new(DEV_C);

    let (a_op, ua) = old_a.append_rc35(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let a = NodeId::Note(a_op);
    let (b_op, ub) = old_a.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "B".into(),
        tag: None,
    });
    let b = NodeId::Note(b_op);
    let (x_op, ux) = old_a.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "X".into(),
        tag: None,
    });
    let x = NodeId::Note(x_op);

    for peer in [&mut new_b, &mut old_c] {
        peer.import(&ua);
        peer.import(&ub);
        peer.import(&ux);
    }

    // Offline concurrently:
    // - old_a inserts D after A (before X!)
    // - new_b inserts C after X (first mirrored reorder!)
    // - old_c inserts E after X
    let (d_op, ud) = old_a.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "D".into(),
        tag: None,
    });
    let d = NodeId::Note(d_op);
    let after_x = root_placement(&new_b.graph(), x);
    let (c, _, uc) = new_b.create_item(Parent::Root, Some(after_x), "C");
    let (e_op, ue) = old_c.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(x),
        },
        text: "E".into(),
        tag: None,
    });
    let e = NodeId::Note(e_op);

    old_a.import(&uc);
    old_a.import(&ue);

    new_b.import(&ue);
    new_b.import(&ud);

    old_c.import(&ud);
    old_c.import(&uc);

    assert_eq!(old_a.graph(), new_b.graph());
    assert_eq!(new_b.graph(), old_c.graph());

    // D stays between A and X; C and E both stay between X and B (C must not
    // jump before X due to D shifting v1 indices).
    let root = new_b.graph_root();
    let pos = |node: NodeId| root.iter().position(|&n| n == node).unwrap();
    assert!(pos(a) < pos(d));
    assert!(pos(d) < pos(x));
    assert!(pos(x) < pos(c));
    assert!(pos(x) < pos(e));
    assert!(pos(c) < pos(b));
    assert!(pos(e) < pos(b));
}

/// A library with no mirrored reorder replays with the exact same order and
/// integer `OrderKey`s as before.
#[test]
fn library_without_mirrored_reorder_replays_identically_r123() {
    let mut old = Writer::new(DEV_A);
    let (a_op, _) = old.append_rc35(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let a = NodeId::Note(a_op);
    let (b_op, _) = old.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "B".into(),
        tag: None,
    });
    let b = NodeId::Note(b_op);
    let (c_op, _) = old.append_rc35(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(a),
        },
        text: "C".into(),
        tag: None,
    });
    let c = NodeId::Note(c_op);

    let graph = old.graph();
    let children = graph.children(Parent::Root);
    let nodes: Vec<_> = children.iter().map(|p| p.child).collect();
    let keys: Vec<_> = children.iter().map(|p| p.position.order.clone()).collect();
    assert_eq!(nodes, vec![a, c, b]);
    assert_eq!(
        keys,
        vec![OrderKey(vec![1]), OrderKey(vec![2]), OrderKey(vec![3])]
    );
}
