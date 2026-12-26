#![cfg(test)]

use std::collections::BTreeSet;

use grimoire_brain::graph::edges::{EdgeCommand, EdgeId, EdgeState};
use grimoire_brain::graph::items::{
    ItemGraph, ItemStatus, ItemsError, OrderKey, Parent, Placement, PlacementCommand,
    PlacementConflictReason, PlacementId, PlacementReplay, Position, create_item_command,
    delete_item_command, move_placement_command, place_existing_command, remove_placement_command,
    restore_item_command, restore_placement_command, undo_command,
};
use grimoire_brain::graph::publication::{Command, ENVELOPE_VERSION, History, LegacyRole};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};

use crate::common::Store;

const LIB: LibraryId = LibraryId(9201);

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

    fn append_v1(&mut self, change: Change) -> (OpId, Vec<u8>) {
        let history = self.history();
        let (id, dependencies) = history.next_legacy(self.device).unwrap();
        let edit = Edit {
            id,
            dependencies,
            change,
        };
        let bytes = self.store.append(edit).unwrap();
        (id, bytes)
    }

    fn append_v1_with_deps(&mut self, change: Change, extra: &[OpId]) -> (OpId, Vec<u8>) {
        let history = self.history();
        let (id, mut dependencies) = history.next_legacy(self.device).unwrap();
        dependencies.extend(extra.iter().copied());
        let edit = Edit {
            id,
            dependencies,
            change,
        };
        let bytes = self.store.append(edit).unwrap();
        (id, bytes)
    }

    fn create_item(
        &mut self,
        parent: Parent,
        after: Option<PlacementId>,
        text: &str,
    ) -> (NodeId, PlacementId, GraphOpId, Vec<u8>) {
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
        // Verify graph clock is strictly above the last legacy member.
        if let Some(last) = prepared.command.legacy.last() {
            assert!(prepared.command.id.clock > last.id.clock);
        }

        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (
            prepared.created_item.unwrap(),
            prepared.created_placement.unwrap(),
            prepared.command.id,
            bytes,
        )
    }

    fn place_existing(
        &mut self,
        child: NodeId,
        parent: Parent,
        after: Option<PlacementId>,
    ) -> (PlacementId, GraphOpId, Vec<u8>) {
        let prepared =
            place_existing_command(&self.history(), LIB, self.device, child, parent, after)
                .unwrap();
        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (
            prepared.created_placement.unwrap(),
            prepared.command.id,
            bytes,
        )
    }

    fn move_placement(
        &mut self,
        id: PlacementId,
        parent: Parent,
        after: Option<PlacementId>,
    ) -> (GraphOpId, bool, Vec<u8>) {
        let prepared =
            move_placement_command(&self.history(), LIB, self.device, id, parent, after).unwrap();
        if let Some(last) = prepared.command.legacy.last() {
            assert!(prepared.command.id.clock > last.id.clock);
        }

        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (prepared.command.id, prepared.stale_anchor, bytes)
    }

    fn remove_placement(&mut self, id: PlacementId) -> (GraphOpId, Vec<u8>) {
        let prepared = remove_placement_command(&self.history(), LIB, self.device, id).unwrap();
        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (prepared.command.id, bytes)
    }

    fn delete_item(&mut self, node: NodeId) -> (GraphOpId, Vec<u8>) {
        let prepared = delete_item_command(&self.history(), LIB, self.device, node).unwrap();
        if let Some(last) = prepared.command.legacy.last() {
            assert!(prepared.command.id.clock > last.id.clock);
        }

        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (prepared.command.id, bytes)
    }

    fn restore_item(&mut self, node: NodeId, deletion: OperationId) -> (GraphOpId, Vec<u8>) {
        let prepared =
            restore_item_command(&self.history(), LIB, self.device, node, deletion).unwrap();
        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (prepared.command.id, bytes)
    }

    fn restore_placement(
        &mut self,
        id: PlacementId,
        removal: OperationId,
        dest: Option<(Parent, Option<PlacementId>)>,
    ) -> (GraphOpId, Vec<u8>) {
        let prepared =
            restore_placement_command(&self.history(), LIB, self.device, id, removal, dest)
                .unwrap();
        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (prepared.command.id, bytes)
    }

    fn undo(&mut self, target: OperationId) -> (GraphOpId, Vec<u8>) {
        let prepared = undo_command(&self.history(), LIB, self.device, target).unwrap();
        let bytes = self
            .store
            .append_graph(&prepared.command, &prepared.legacy)
            .unwrap();
        (prepared.command.id, bytes)
    }

    fn note(&mut self, parent: Option<NodeId>, after: Option<NodeId>, text: &str) -> NodeId {
        let (id, _) = self.append_v1(Change::CreateWithText {
            place: Place { parent, after },
            text: text.into(),
            tag: None,
        });
        NodeId::Note(id)
    }

    fn visible_in_go_back(&self, node: NodeId) -> bool {
        self.store.project().unwrap().is_visible(node)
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

#[test]
fn legacy_lift_and_multi_token_bodies_preserve_identities() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);

    let today = NodeId::Today("2026-12-11".parse().unwrap());
    let (_, u1) = a.append_v1(Change::Create {
        node: today,
        place: Place::default(),
    });
    let (op_left, u2) = a.append_v1(Change::CreateWithText {
        place: Place {
            parent: Some(today),
            after: None,
        },
        text: "Left".into(),
        tag: None,
    });
    let left = NodeId::Note(op_left);
    let (op_right, u3) = a.append_v1(Change::CreateWithText {
        place: Place {
            parent: Some(today),
            after: Some(left),
        },
        text: " right".into(),
        tag: None,
    });
    let right = NodeId::Note(op_right);
    let (_, u4) = a.append_v1(Change::Join { left, right });

    for u in [&u1, &u2, &u3, &u4] {
        b.import(u);
    }

    // Concurrent edits to the existing joined token `op_right`.
    let (_, ua) = a.append_v1(Change::EditText {
        token: op_right,
        text: " from A".into(),
    });
    let (_, ub) = b.append_v1(Change::EditText {
        token: op_right,
        text: " from B".into(),
    });
    a.import(&ub);
    b.import(&ua);

    let ga = a.graph();
    let gb = b.graph();
    assert_eq!(ga, gb);

    let lift = a.history().v1_snapshot().unwrap().lift_legacy();
    assert_eq!(ga.aliases()[&right], left);
    assert_eq!(ga.status(right), ItemStatus::Deleted);
    assert_eq!(ga.status(left), ItemStatus::Live);
    assert_eq!(ga.item(left).unwrap().body, lift.items[&left].body);
    assert_eq!(ga.item(left).unwrap().tokens.len(), 2);
    assert_eq!(ga.item(left).unwrap().tokens[0].id, op_left);
    assert_eq!(ga.item(left).unwrap().tokens[1].id, op_right);
    assert_eq!(ga.item(left).unwrap().tokens[1].alternatives.len(), 2);
    assert_eq!(
        ga.children(Parent::Item(today))
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![PlacementId::Legacy(left)]
    );
}

#[test]
fn order_key_allocation_and_stale_sibling_anchor() {
    let k1 = OrderKey::initial();
    assert!(k1.is_valid());
    let k0 = OrderKey::between(None, Some(&k1));
    assert!(k0.is_valid() && k0 < k1);
    let k2 = OrderKey::between(Some(&k1), None);
    assert!(k2.is_valid() && k1 < k2);
    let km = OrderKey::between(Some(&k1), Some(&k2));
    assert!(km.is_valid() && k1 < km && km < k2);
    let km2 = OrderKey::between(Some(&k1), Some(&km));
    assert!(km2.is_valid() && k1 < km2 && km2 < km);
    let max_k = OrderKey(vec![u64::MAX]);
    let after_max = OrderKey::between(Some(&max_k), None);
    assert!(after_max.is_valid() && max_k < after_max);

    let mut a = Writer::new(DEV_A);
    let (root, _, _, _) = a.create_item(Parent::Root, None, "Root");
    let (c1, p1, _, _) = a.create_item(Parent::Item(root), None, "One");
    let (c2, p2, _, _) = a.create_item(Parent::Item(root), Some(p1), "Two");
    let (c3, p3, _, _) = a.create_item(Parent::Item(root), Some(p1), "Middle");
    assert_eq!(
        a.graph()
            .children(Parent::Item(root))
            .iter()
            .map(|p| p.child)
            .collect::<Vec<_>>(),
        vec![c1, c3, c2]
    );

    // Remove p2, then ask to move p1 after the now-stale anchor p2:
    // should report stale_anchor and append after the last surviving child (p3).
    a.remove_placement(p2);
    let (_, stale, _) = a.move_placement(p1, Parent::Item(root), Some(p2));
    assert!(stale);
    assert_eq!(
        a.graph()
            .children(Parent::Item(root))
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![p3, p1]
    );
}

#[test]
fn shared_parent_child_list_routes_and_unfiled() {
    let mut a = Writer::new(DEV_A);
    let (root1, pr1, _, _) = a.create_item(Parent::Root, None, "Project A");
    let (root2, pr2, _, _) = a.create_item(Parent::Root, Some(pr1), "Project B");
    let (shared, ps1, _, _) = a.create_item(Parent::Item(root1), None, "Interview");
    let (ps2, _, _) = a.place_existing(shared, Parent::Item(root2), None);
    let (child, pc, _, _) = a.create_item(Parent::Item(shared), None, "Quote");
    let (grandchild, pgc, _, _) = a.create_item(Parent::Item(child), None, "Footnote");

    let g = a.graph();
    assert_eq!(g.placements_of(shared).len(), 2);
    assert_eq!(
        g.routes_to(child),
        vec![vec![pr1, ps1, pc], vec![pr2, ps2, pc]]
    );
    let preview = g.shared_parent_preview(Parent::Item(shared));
    assert!(preview.shared);
    assert_eq!(preview.parent_routes, vec![vec![pr1, ps1], vec![pr2, ps2]]);

    // Edit child's body once; visible through both routes.
    let child_token = g.item(child).unwrap().tokens[0].id;
    a.append_v1(Change::EditText {
        token: child_token,
        text: "Updated quote".into(),
    });
    assert_eq!(a.graph().item(child).unwrap().body, "Updated quote");

    // Remove pc from the shared parent: vanishes from both routes, child
    // enters Unfiled, and grandchild stays attached under child!
    let stale_route = vec![pr1, ps1, pc];
    a.remove_placement(pc);
    let g2 = a.graph();
    assert!(g2.children(Parent::Item(shared)).is_empty());
    assert_eq!(g2.status(child), ItemStatus::Unfiled);
    assert_eq!(g2.status(grandchild), ItemStatus::Unfiled);
    assert_eq!(g2.unfiled_roots(), &[child]);
    assert_eq!(
        g2.children(Parent::Item(child))
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![pgc]
    );
    let refresh = g2.refresh_route(&stale_route, child);
    assert!(!refresh.valid);
    assert_eq!(refresh.surviving_ancestor, vec![pr1, ps1]);
    assert!(refresh.item_routes.is_empty());
}

#[test]
fn local_validation_rejects_self_placement_cycles_and_self_anchor() {
    let mut a = Writer::new(DEV_A);
    let (n1, p1, _, _) = a.create_item(Parent::Root, None, "A");
    let (n2, _p2, _, _) = a.create_item(Parent::Item(n1), None, "B");
    let (n3, _p3, _, _) = a.create_item(Parent::Item(n2), None, "C");

    assert!(matches!(
        place_existing_command(&a.history(), LIB, DEV_A, n1, Parent::Item(n1), None),
        Err(ItemsError::WouldCycle { .. })
    ));
    assert!(matches!(
        place_existing_command(&a.history(), LIB, DEV_A, n1, Parent::Item(n3), None),
        Err(ItemsError::WouldCycle { .. })
    ));
    assert!(matches!(
        move_placement_command(&a.history(), LIB, DEV_A, p1, Parent::Item(n3), None),
        Err(ItemsError::WouldCycle { .. })
    ));
    assert!(matches!(
        move_placement_command(&a.history(), LIB, DEV_A, p1, Parent::Root, Some(p1)),
        Err(ItemsError::SelfAnchor(_))
    ));
}

#[test]
fn two_and_three_writer_convergence_under_reordered_and_duplicate_delivery() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);
    let mut c = Writer::new(DEV_C);

    // Seed shared base.
    let (r1, pr1, _, u0) = a.create_item(Parent::Root, None, "Root 1");
    let (r2, pr2, _, u1) = a.create_item(Parent::Root, Some(pr1), "Root 2");
    let (x, px, _, u2) = a.create_item(Parent::Item(r1), None, "Shared item");
    for u in [&u0, &u1, &u2] {
        b.import(u);
        c.import(u);
    }

    // Three offline writers diverge.
    let (_, _, _, ua1) = a.create_item(Parent::Item(r1), Some(px), "From A");
    let (_, _, ua2) = a.move_placement(px, Parent::Item(r2), None);
    let (_, _, _, ub1) = b.create_item(Parent::Item(r1), Some(px), "From B");
    let (px_b, _, ub2) = b.place_existing(x, Parent::Item(r2), None);
    let (_, _, uc1) = c.move_placement(px, Parent::Root, Some(pr2));
    let (_, _, _, uc2) = c.create_item(Parent::Item(x), None, "Child from C");

    let updates_a = [ua1, ua2];
    let updates_b = [ub1, ub2];
    let updates_c = [uc1, uc2];

    // Deliver in different orders + duplicates to each replica.
    // A receives: B, C, B (duplicate)
    for u in updates_b
        .iter()
        .chain(updates_c.iter())
        .chain(updates_b.iter())
    {
        a.import(u);
    }
    // B receives: C (reversed), A, C (duplicate)
    for u in updates_c
        .iter()
        .rev()
        .chain(updates_a.iter())
        .chain(updates_c.iter())
    {
        b.import(u);
    }
    // C receives: A, B (reversed), A (duplicate), B
    for u in updates_a
        .iter()
        .chain(updates_b.iter().rev())
        .chain(updates_a.iter())
        .chain(updates_b.iter())
    {
        c.import(u);
    }

    let ga = a.graph();
    let gb = b.graph();
    let gc = c.graph();
    assert_eq!(ga, gb);
    assert_eq!(gb, gc);
    assert!(ga.placement(px_b).unwrap().lifecycle == Lifecycle::Live);
    assert!(
        ga.placement_conflicts()
            .iter()
            .any(|conflict| conflict.placement == px
                && conflict.reason == PlacementConflictReason::CompetingMove)
    );
}

#[test]
fn concurrent_two_and_three_node_cycles_resolve_deterministically() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);
    let mut c = Writer::new(DEV_C);

    let (na, pa, _, u1) = a.create_item(Parent::Root, None, "A");
    let (nb, pb, _, u2) = a.create_item(Parent::Root, Some(pa), "B");
    let (nc, pc, _, u3) = a.create_item(Parent::Root, Some(pb), "C");
    for u in [&u1, &u2, &u3] {
        b.import(u);
        c.import(u);
    }

    // 3-node concurrent cycle: A under B, B under C, C under A.
    let (op_a, _, ua) = a.move_placement(pa, Parent::Item(nb), None);
    let (op_b, _, ub) = b.move_placement(pb, Parent::Item(nc), None);
    let (op_c, _, uc) = c.move_placement(pc, Parent::Item(na), None);

    a.import(&ub);
    a.import(&uc);
    b.import(&uc);
    b.import(&ua);
    c.import(&ua);
    c.import(&ub);

    let ga = a.graph();
    let gb = b.graph();
    let gc = c.graph();
    assert_eq!(ga, gb);
    assert_eq!(gb, gc);

    // DEV_C > DEV_B > DEV_A at equal clock: pc->na and pb->nc are admitted;
    // pa->nb would close the cycle A -> C -> B -> A, so pa->nb is rejected.
    assert_eq!(ga.placement(pc).unwrap().position.parent, Parent::Item(na));
    assert_eq!(ga.placement(pb).unwrap().position.parent, Parent::Item(nc));
    assert_eq!(ga.placement(pa).unwrap().lifecycle, Lifecycle::Removed);
    assert_eq!(ga.unfiled_roots(), &[na]);
    assert_eq!(ga.status(na), ItemStatus::Unfiled);
    assert_eq!(ga.status(nc), ItemStatus::Unfiled);
    assert_eq!(ga.status(nb), ItemStatus::Unfiled);
    assert!(ga.placement_conflicts().iter().any(|conflict| {
        conflict.placement == pa
            && conflict.origin == OperationId::Graph(op_a)
            && conflict.destination.parent == Parent::Item(nb)
            && conflict.reason == PlacementConflictReason::Cycle
    }));
    // All three ops exist and neither op_b nor op_c was lost.
    assert_ne!(op_b, op_c);
}

#[test]
fn competing_moves_resolve_when_both_alternatives_are_observed() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);
    let mut c = Writer::new(DEV_C);

    let (r1, pr1, _, u1) = a.create_item(Parent::Root, None, "Dest 1");
    let (r2, pr2, _, u2) = a.create_item(Parent::Root, Some(pr1), "Dest 2");
    let (r3, _, _, u3) = a.create_item(Parent::Root, Some(pr2), "Dest 3");
    let (_, px, _, u4) = a.create_item(Parent::Root, None, "Movable");
    for u in [&u1, &u2, &u3, &u4] {
        b.import(u);
        c.import(u);
    }

    let (op_a, _, ua) = a.move_placement(px, Parent::Item(r1), None);
    let (op_b, _, ub) = b.move_placement(px, Parent::Item(r2), None);
    c.import(&ua);
    c.import(&ub);

    let before = c.graph();
    assert_eq!(
        before.placement(px).unwrap().position.parent,
        Parent::Item(r2)
    );
    assert_eq!(before.placement_conflicts().len(), 1);
    assert_eq!(
        before.placement_conflicts()[0].origin,
        OperationId::Graph(op_a)
    );
    assert_eq!(
        before.placement_conflicts()[0].destination.parent,
        Parent::Item(r1)
    );
    assert_eq!(
        before.placement_conflicts()[0].reason,
        PlacementConflictReason::CompetingMove
    );
    assert_ne!(op_a, op_b);

    // Writer C observes both and resolves by moving to r3.
    let (_, _, uc) = c.move_placement(px, Parent::Item(r3), None);
    a.import(&ub);
    a.import(&uc);
    assert_eq!(
        a.graph().placement(px).unwrap().position.parent,
        Parent::Item(r3)
    );
    assert!(a.graph().placement_conflicts().is_empty());
}

#[test]
fn removal_versus_move_and_edit_through_another_placement() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);

    let (r1, _, _, u1) = a.create_item(Parent::Root, None, "R1");
    let (r2, _, _, u2) = a.create_item(Parent::Root, None, "R2");
    let (item, p1, _, u3) = a.create_item(Parent::Item(r1), None, "Original");
    let (p2, _, u4) = a.place_existing(item, Parent::Item(r2), None);
    for u in [&u1, &u2, &u3, &u4] {
        b.import(u);
    }

    let token = a.graph().item(item).unwrap().tokens[0].id;
    // Writer A removes p1 concurrently with Writer B editing the item and moving p1.
    let (rem_op, ua) = a.remove_placement(p1);
    let (_, ub1) = b.append_v1(Change::EditText {
        token,
        text: "Edited through p2".into(),
    });
    let (move_op, _, ub2) = b.move_placement(p1, Parent::Root, None);

    a.import(&ub1);
    a.import(&ub2);
    b.import(&ua);

    let ga = a.graph();
    assert_eq!(ga, b.graph());
    assert_eq!(ga.placement(p1).unwrap().lifecycle, Lifecycle::Removed);
    assert!(ga.is_explicitly_removed(p1));
    assert_eq!(ga.placement(p2).unwrap().lifecycle, Lifecycle::Live);
    assert_eq!(ga.status(item), ItemStatus::Live);
    assert_eq!(ga.item(item).unwrap().body, "Edited through p2");
    assert!(ga.placement_conflicts().iter().any(|conflict| {
        conflict.placement == p1
            && conflict.origin == OperationId::Graph(move_op)
            && conflict.destination.parent == Parent::Root
            && conflict.reason
                == PlacementConflictReason::ConcurrentMoveWithRemoval {
                    removal: OperationId::Graph(rem_op),
                }
    }));
}

#[test]
fn global_deletion_versus_edit_and_placement_and_unfiled_children() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);
    let mut c = Writer::new(DEV_C);

    let (root, _, _, u1) = a.create_item(Parent::Root, None, "Root");
    let (parent, _pp, _, u2) = a.create_item(Parent::Item(root), None, "Parent");
    let (child, pc, _, u3) = a.create_item(Parent::Item(parent), None, "Child");
    let (grandchild, pgc, _, u4) = a.create_item(Parent::Item(child), None, "Grandchild");
    for u in [&u1, &u2, &u3, &u4] {
        b.import(u);
        c.import(u);
    }

    let parent_token = a.graph().item(parent).unwrap().tokens[0].id;
    // A deletes parent everywhere; B edits parent; C places parent under Root.
    let (del_op, ua) = a.delete_item(parent);
    let (edit_op, ub) = b.append_v1(Change::EditText {
        token: parent_token,
        text: "Edited while deleted".into(),
    });
    let (extra_p, place_op, uc) = c.place_existing(parent, Parent::Root, None);

    // Check Go-back v1 compatibility: parent is hidden, child was refiled to
    // root via CompatibilityOnly move, while RC36 replay did not move pc!
    let v1_after_del = a.history().v1_snapshot().unwrap();
    assert!(!v1_after_del.is_visible(parent));
    assert!(v1_after_del.is_visible(child));
    assert_eq!(v1_after_del.parent(child), None);
    let cmd_members = &a.history().commands[&del_op].legacy;
    assert!(
        cmd_members
            .iter()
            .any(|m| m.role == LegacyRole::CompatibilityOnly)
    );
    assert!(cmd_members.iter().any(|m| m.role == LegacyRole::Mirror));

    a.import(&ub);
    a.import(&uc);
    b.import(&ua);
    b.import(&uc);
    c.import(&ua);
    c.import(&ub);

    let ga = a.graph();
    assert_eq!(ga, b.graph());
    assert_eq!(ga, c.graph());

    // Deletion controls visibility; edit does not resurrect parent.
    assert_eq!(ga.status(parent), ItemStatus::Deleted);
    assert_eq!(ga.item(parent).unwrap().lifecycle, Lifecycle::Removed);
    assert_eq!(ga.item(parent).unwrap().body, "Edited while deleted");

    // Child and grandchild survive via Unfiled, with grandchild still under child.
    assert_eq!(ga.status(child), ItemStatus::Unfiled);
    assert_eq!(ga.status(grandchild), ItemStatus::Unfiled);
    assert_eq!(ga.unfiled_roots(), &[child]);
    assert_eq!(
        ga.children(Parent::Item(child))
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![pgc]
    );
    assert!(!ga.is_explicitly_removed(pc));

    // Conflicts preserve both the concurrent edit and concurrent placement.
    assert!(ga.item_conflicts().iter().any(|conflict| {
        conflict.item == parent
            && conflict.deletion == OperationId::Graph(del_op)
            && conflict.edit == OperationId::Legacy(edit_op)
    }));
    assert!(ga.placement_conflicts().iter().any(|conflict| {
        conflict.placement == extra_p
            && conflict.origin == OperationId::Graph(place_op)
            && conflict.reason
                == PlacementConflictReason::DeletedItem {
                    deletion: OperationId::Graph(del_op),
                }
    }));

    // Restoring parent restores its body, its placements, and brings child back!
    a.restore_item(parent, OperationId::Graph(del_op));
    let restored = a.graph();
    assert_eq!(restored.status(parent), ItemStatus::Live);
    assert_eq!(restored.item(parent).unwrap().body, "Edited while deleted");
    assert_eq!(restored.status(child), ItemStatus::Live);
    assert_eq!(restored.status(grandchild), ItemStatus::Live);
    assert!(restored.unfiled_roots().is_empty());
    assert_eq!(restored.placements_of(parent).len(), 2);
}

#[test]
fn frozen_member_v1_deletion_preserves_graph_descendants_and_restores() {
    let mut old_writer = Writer::new(DEV_A);
    let mut graph_writer = Writer::new(DEV_B);

    let (op_a, u1) = old_writer.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let node_a = NodeId::Note(op_a);
    let (op_b, u2) = old_writer.append_v1(Change::CreateWithText {
        place: Place {
            parent: Some(node_a),
            after: None,
        },
        text: "B".into(),
        tag: None,
    });
    let node_b = NodeId::Note(op_b);
    graph_writer.import(&u1);
    graph_writer.import(&u2);

    // Old writer freezes {A, B} in v1 Delete; graph writer concurrently adds C under A.
    let mut members = BTreeSet::new();
    members.insert(node_a);
    members.insert(node_b);
    let (del_op, u_del) = old_writer.append_v1(Change::Delete { members });
    let (node_c, pc, _, u_c) = graph_writer.create_item(Parent::Item(node_a), None, "C");

    old_writer.import(&u_c);
    graph_writer.import(&u_del);

    let g = graph_writer.graph();
    assert_eq!(g, old_writer.graph());
    assert_eq!(g.status(node_a), ItemStatus::Deleted);
    assert_eq!(g.status(node_b), ItemStatus::Deleted);
    // C was not in the frozen set: it stays live in Unfiled!
    assert_eq!(g.status(node_c), ItemStatus::Unfiled);
    assert_eq!(g.unfiled_roots(), &[node_c]);
    assert!(g.placement_conflicts().iter().any(|conflict| {
        conflict.placement == pc
            && conflict.reason == PlacementConflictReason::DeletedParent { parent: node_a }
    }));

    // Restoring the v1 deletion brings A, B, and C's placement under A back.
    let (_, u_res) =
        old_writer.append_v1_with_deps(Change::Restore { deletion: del_op }, &[del_op]);
    graph_writer.import(&u_res);
    let restored = graph_writer.graph();
    assert_eq!(restored.status(node_a), ItemStatus::Live);
    assert_eq!(restored.status(node_b), ItemStatus::Live);
    assert_eq!(restored.status(node_c), ItemStatus::Live);
    assert_eq!(
        restored
            .children(Parent::Item(node_a))
            .iter()
            .map(|p| p.child)
            .collect::<Vec<_>>(),
        vec![node_c, node_b]
    );
}

#[test]
fn rollback_time_unmapped_v1_moves_preserve_graph_placements() {
    let mut a = Writer::new(DEV_A);
    let (p1, _, _, _) = a.create_item(Parent::Root, None, "P1");
    let (p2, _, _, _) = a.create_item(Parent::Root, None, "P2");
    let (p3, _, _, _) = a.create_item(Parent::Root, None, "P3");
    let (x, px_legacy, _, _) = a.create_item(Parent::Item(p1), None, "X");
    let (px_extra, _, _) = a.place_existing(x, Parent::Item(p2), None);

    // Simulate rollback to Go back: an unmapped v1 Move moves X under P3.
    let (v1_move, _) = a.append_v1(Change::Move {
        node: x,
        place: Place {
            parent: Some(p3),
            after: None,
        },
    });
    assert!(!a.history().members.contains_key(&v1_move));

    let g = a.graph();
    // Graph-only placement under P2 is untouched!
    assert_eq!(
        g.placement(px_extra).unwrap().position.parent,
        Parent::Item(p2)
    );
    assert_eq!(g.placement(px_extra).unwrap().lifecycle, Lifecycle::Live);
    // Legacy placement reflects the unmapped v1 rollback move (it did not
    // observe the graph command's Place, so both are maximal and the higher
    // clock v1 move wins while the prior graph position is kept in conflicts).
    assert_eq!(
        g.placement(px_legacy).unwrap().position.parent,
        Parent::Item(p3)
    );
    assert_eq!(g.placement(px_legacy).unwrap().lifecycle, Lifecycle::Live);
}

#[test]
fn restore_preserves_explicit_removals_and_independent_concurrent_deletions() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);

    let (r1, _, _, u1) = a.create_item(Parent::Root, None, "R1");
    let (r2, _, _, u2) = a.create_item(Parent::Root, None, "R2");
    let (x, p1, _, u3) = a.create_item(Parent::Item(r1), None, "X");
    let (p2, _, u4) = a.place_existing(x, Parent::Item(r2), None);
    let (rem_p1, u5) = a.remove_placement(p1);
    for u in [&u1, &u2, &u3, &u4, &u5] {
        b.import(u);
    }

    // Two independent concurrent deletions of X.
    let (del_a, ua) = a.delete_item(x);
    let (del_b, ub) = b.delete_item(x);
    a.import(&ub);
    b.import(&ua);
    assert_eq!(a.graph().active_item_deletions(x).len(), 2);

    // Restoring only del_a leaves X deleted because del_b is still active.
    let (_, u_ra) = a.restore_item(x, OperationId::Graph(del_a));
    b.import(&u_ra);
    assert_eq!(a.graph().status(x), ItemStatus::Deleted);
    assert_eq!(
        a.graph().active_item_deletions(x),
        vec![OperationId::Graph(del_b)]
    );

    // Restoring del_b makes X live: p2 reappears, while explicitly removed p1 stays removed!
    let (_, u_rb) = a.restore_item(x, OperationId::Graph(del_b));
    b.import(&u_rb);
    let g = a.graph();
    assert_eq!(g, b.graph());
    assert_eq!(g.status(x), ItemStatus::Live);
    assert_eq!(g.placement(p2).unwrap().lifecycle, Lifecycle::Live);
    assert_eq!(g.placement(p1).unwrap().lifecycle, Lifecycle::Removed);
    assert!(g.is_explicitly_removed(p1));

    // Explicit restore_placement brings p1 back (even to a new destination).
    a.restore_placement(p1, OperationId::Graph(rem_p1), Some((Parent::Root, None)));
    let g2 = a.graph();
    assert_eq!(g2.placement(p1).unwrap().lifecycle, Lifecycle::Live);
    assert_eq!(g2.placement(p1).unwrap().position.parent, Parent::Root);
}

#[test]
fn undo_and_redo_with_concurrent_edits_and_placement_replay_trait() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);

    let (r1, _, _, u1) = a.create_item(Parent::Root, None, "R1");
    let (r2, _, _, u2) = a.create_item(Parent::Root, None, "R2");
    let (r3, _, _, u3) = a.create_item(Parent::Root, None, "R3");
    let (x, px, _, u4) = a.create_item(Parent::Item(r1), None, "X");
    for u in [&u1, &u2, &u3, &u4] {
        b.import(u);
    }

    // A moves px to r2, then undoes that move -> reverts to r1!
    let (move_a, _, u_ma) = a.move_placement(px, Parent::Item(r2), None);
    assert_eq!(
        a.graph().placement(px).unwrap().position.parent,
        Parent::Item(r2)
    );
    let (undo_a, u_ua) = a.undo(OperationId::Graph(move_a));
    assert_eq!(
        a.graph().placement(px).unwrap().position.parent,
        Parent::Item(r1)
    );
    // Redo (undo the Undo) -> back at r2!
    let (_redo_a, u_ra) = a.undo(OperationId::Graph(undo_a));
    assert_eq!(
        a.graph().placement(px).unwrap().position.parent,
        Parent::Item(r2)
    );

    // Now test concurrent move: B moves px to r3 without seeing A's move/undo.
    let (_, _, u_mb) = b.move_placement(px, Parent::Item(r3), None);
    a.import(&u_mb);
    b.import(&u_ma);
    b.import(&u_ua);
    b.import(&u_ra);
    assert_eq!(a.graph(), b.graph());

    // Foreign undo is rejected locally.
    let (rem_a, u_rem) = a.remove_placement(px);
    b.import(&u_rem);
    assert!(matches!(
        undo_command(&b.history(), LIB, DEV_B, OperationId::Graph(rem_a)),
        Err(ItemsError::InvalidUndo(_, DEV_B))
    ));
    // Owner undo of removal restores placement.
    let (_, u_unrem) = a.undo(OperationId::Graph(rem_a));
    b.import(&u_unrem);
    assert_eq!(a.graph().placement(px).unwrap().lifecycle, Lifecycle::Live);

    // Direct PlacementReplay trait check.
    let mut direct = ItemGraph::default();
    let p_direct = PlacementId::Created(Creation {
        operation: GraphOpId {
            clock: 1,
            device: DEV_A,
        },
        slot: 0,
    });
    direct
        .apply_placement(
            OperationId::Graph(GraphOpId {
                clock: 1,
                device: DEV_A,
            }),
            &PlacementCommand::Place(Placement {
                id: p_direct,
                child: x,
                position: Position {
                    parent: Parent::Root,
                    after: None,
                    order: OrderKey::initial(),
                },
                lifecycle: Lifecycle::Live,
            }),
        )
        .unwrap();
    assert_eq!(direct.status(x), ItemStatus::Live);
    assert_eq!(direct.children(Parent::Root).len(), 1);
}

#[test]
fn two_node_cycle_falls_back_to_second_maximal_candidate() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);
    let mut c = Writer::new(DEV_C);

    let (r1, _, _, u0) = a.create_item(Parent::Root, None, "Root");
    let (na, pa, _, u1) = a.create_item(Parent::Root, None, "A");
    let (nb, pb, _, u2) = a.create_item(Parent::Root, None, "B");
    for u in [&u0, &u1, &u2] {
        b.import(u);
        c.import(u);
    }

    // Three concurrent moves at the same clock:
    // C (DEV_C=303): B under A  (highest -> admitted first)
    // B (DEV_B=202): A under B  (second -> rejected as Cycle!)
    // A (DEV_A=101): A under r1 (third -> valid fallback for pa, admitted!)
    let (_, _, uc) = c.move_placement(pb, Parent::Item(na), None);
    let (op_cycle, _, ub) = b.move_placement(pa, Parent::Item(nb), None);
    let (_, _, ua) = a.move_placement(pa, Parent::Item(r1), None);

    a.import(&ub);
    a.import(&uc);
    b.import(&ua);
    b.import(&uc);
    c.import(&ua);
    c.import(&ub);

    let ga = a.graph();
    assert_eq!(ga, b.graph());
    assert_eq!(ga, c.graph());

    assert_eq!(ga.placement(pb).unwrap().position.parent, Parent::Item(na));
    assert_eq!(ga.placement(pa).unwrap().position.parent, Parent::Item(r1));
    assert_eq!(ga.status(na), ItemStatus::Live);
    assert_eq!(ga.status(nb), ItemStatus::Live);
    assert!(ga.placement_conflicts().iter().any(|conflict| {
        conflict.placement == pa
            && conflict.origin == OperationId::Graph(op_cycle)
            && conflict.destination.parent == Parent::Item(nb)
            && conflict.reason == PlacementConflictReason::Cycle
    }));
}

#[test]
fn undo_of_place_preserves_concurrent_move_and_undo_of_delete_restores_item() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);

    let (r1, _, _, u1) = a.create_item(Parent::Root, None, "R1");
    let (r2, _, _, u2) = a.create_item(Parent::Root, None, "R2");
    let (x, _p1, _, u3) = a.create_item(Parent::Item(r1), None, "X");
    let (p2, place_op, u4) = a.place_existing(x, Parent::Item(r2), None);
    for u in [&u1, &u2, &u3, &u4] {
        b.import(u);
    }

    // A undoes p2 creation concurrently with B moving p2 to Root.
    let (undo_op, ua) = a.undo(OperationId::Graph(place_op));
    let (move_op, _, ub) = b.move_placement(p2, Parent::Root, None);
    a.import(&ub);
    b.import(&ua);

    let ga = a.graph();
    assert_eq!(ga, b.graph());
    assert_eq!(ga.placement(p2).unwrap().lifecycle, Lifecycle::Removed);
    assert!(ga.is_explicitly_removed(p2));
    assert!(ga.placement_conflicts().iter().any(|conflict| {
        conflict.placement == p2
            && conflict.origin == OperationId::Graph(move_op)
            && conflict.reason
                == PlacementConflictReason::ConcurrentMoveWithRemoval {
                    removal: OperationId::Graph(undo_op),
                }
    }));

    // Undo of DeleteItem restores the item.
    let (del_op, _) = a.delete_item(x);
    assert_eq!(a.graph().status(x), ItemStatus::Deleted);
    a.undo(OperationId::Graph(del_op));
    assert_eq!(a.graph().status(x), ItemStatus::Live);
}

#[test]
fn pending_v1_creation_reports_pending_status() {
    let mut a = Writer::new(DEV_A);
    let mut b = Writer::new(DEV_B);
    let mut c = Writer::new(DEV_C);

    // C creates op1, A imports op1 and creates op2 depending on op1.
    // Because A's Loro update depends on C's Loro op, we test application-level
    // pending by inserting op2 into an empty History's legacy map via Loro
    // snapshot/update? Even simpler: mutate a History copy returned by b.
    let (op1, u1) = c.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "From C".into(),
        tag: None,
    });
    a.import(&u1);
    let (op2, u2) = a.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "Waiting on C".into(),
        tag: None,
    });
    let mut history = b.history();
    let edit2 = a.history().legacy[&op2].clone();
    history.legacy.insert(op2, edit2);
    history.legacy_pending.insert(op2);
    let g = ItemGraph::replay(&history).unwrap();
    assert_eq!(g.status(NodeId::Note(op2)), ItemStatus::Pending);
    assert_eq!(g.status(NodeId::Note(op1)), ItemStatus::Missing);

    // Once both updates arrive in B, both items are Live.
    b.import(&u2);
    b.import(&u1);
    assert_eq!(b.graph().status(NodeId::Note(op1)), ItemStatus::Live);
    assert_eq!(b.graph().status(NodeId::Note(op2)), ItemStatus::Live);
}

/// The v1 order the actual v1 reader shows under `parent`.
fn v1_order(store: &Store, parent: NodeId) -> Vec<NodeId> {
    store.project().unwrap().children(Some(parent))
}

/// The graph order under `parent`, as legacy note ids.
fn graph_order(writer: &Writer, parent: NodeId) -> Vec<NodeId> {
    writer
        .graph()
        .children(Parent::Item(parent))
        .iter()
        .map(|placement| placement.child)
        .collect()
}

#[test]
fn go_back_sees_graph_first_for_create_move_and_restore() {
    // Round 109: v1 `after: None` appends where the graph means first.
    let mut a = Writer::new(DEV_A);
    let (op_page, _) = a.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "Page".into(),
        tag: None,
    });
    let page = NodeId::Note(op_page);
    let mut v1_notes = Vec::new();
    for text in ["a", "b", "c"] {
        let (op, _) = a.append_v1(Change::CreateWithText {
            place: Place {
                parent: Some(page),
                after: v1_notes.last().copied(),
            },
            text: text.into(),
            tag: None,
        });
        v1_notes.push(NodeId::Note(op));
    }
    let [na, nb, nc] = v1_notes[..] else {
        unreachable!()
    };

    // Created first through the graph: first for Go back too.
    let (first, _, _, _) = a.create_item(Parent::Item(page), None, "first");
    assert_eq!(graph_order(&a, page), [first, na, nb, nc]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));

    // Created after a sibling v1 shows: the same order.
    let (after_a, _, _, _) =
        a.create_item(Parent::Item(page), Some(PlacementId::Legacy(na)), "after a");
    assert_eq!(graph_order(&a, page), [first, na, after_a, nb, nc]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));

    // Created first under an empty parent and under a parent v1 shows.
    let (inner, _, _, _) = a.create_item(Parent::Item(nb), None, "inner");
    assert_eq!(v1_order(&a.store, nb), [inner]);

    // Moved first.
    a.move_placement(PlacementId::Legacy(nc), Parent::Item(page), None);
    assert_eq!(graph_order(&a, page), [nc, first, na, after_a, nb]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));

    // Moved first from another parent.
    a.move_placement(PlacementId::Legacy(inner), Parent::Item(page), None);
    assert_eq!(graph_order(&a, page), [inner, nc, first, na, after_a, nb]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));
    assert!(v1_order(&a.store, nb).is_empty());

    // Moved after a created sibling.
    a.move_placement(
        PlacementId::Legacy(nb),
        Parent::Item(page),
        Some(PlacementId::Legacy(first)),
    );
    assert_eq!(graph_order(&a, page), [inner, nc, first, nb, na, after_a]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));

    // Removed, then restored to first.
    let (removal, _) = a.remove_placement(PlacementId::Legacy(after_a));
    a.restore_placement(
        PlacementId::Legacy(after_a),
        OperationId::Graph(removal),
        Some((Parent::Item(page), None)),
    );
    assert_eq!(graph_order(&a, page), [after_a, inner, nc, first, nb, na]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));

    // The actual v1 reader opens the library, edits and checkpoints it, and
    // the order holds after it reopens.
    let expected = graph_order(&a, page);
    let Writer {
        _dir: dir, store, ..
    } = a;
    drop(store);
    let mut v1 = Store::open(dir.path(), DEV_B).unwrap();
    assert_eq!(v1_order(&v1, page), expected);
    let history = v1.graph_history().unwrap();
    let (id, dependencies) = history.next_legacy(DEV_B).unwrap();
    v1.append(Edit {
        id,
        dependencies,
        change: Change::EditText {
            token: op_page,
            text: "Page, edited by Go back".into(),
        },
    })
    .unwrap();
    v1.checkpoint().unwrap();
    drop(v1);
    let reopened = Store::open(dir.path(), DEV_A).unwrap();
    assert_eq!(v1_order(&reopened, page), expected);
    let graph = ItemGraph::replay(&reopened.graph_history().unwrap()).unwrap();
    assert_eq!(
        graph
            .children(Parent::Item(page))
            .iter()
            .map(|placement| placement.child)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn go_back_sees_graph_first_for_move_and_restore_alone() {
    let mut a = Writer::new(DEV_A);
    let (op_page, _) = a.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "Page".into(),
        tag: None,
    });
    let page = NodeId::Note(op_page);
    let mut notes = Vec::new();
    for text in ["a", "b", "c"] {
        let (op, _) = a.append_v1(Change::CreateWithText {
            place: Place {
                parent: Some(page),
                after: notes.last().copied(),
            },
            text: text.into(),
            tag: None,
        });
        notes.push(NodeId::Note(op));
    }
    let [na, nb, nc] = notes[..] else {
        unreachable!()
    };
    // Activate the graph with an append, which v1 already agreed with.
    let (last, _, _, _) = a.create_item(Parent::Item(page), Some(PlacementId::Legacy(nc)), "last");
    assert_eq!(v1_order(&a.store, page), [na, nb, nc, last]);

    a.move_placement(PlacementId::Legacy(nc), Parent::Item(page), None);
    assert_eq!(graph_order(&a, page), [nc, na, nb, last]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));

    let (removal, _) = a.remove_placement(PlacementId::Legacy(nb));
    a.restore_placement(
        PlacementId::Legacy(nb),
        OperationId::Graph(removal),
        Some((Parent::Item(page), None)),
    );
    assert_eq!(graph_order(&a, page), [nb, nc, na, last]);
    assert_eq!(v1_order(&a.store, page), graph_order(&a, page));
}

/// Round 109: a local command applied as a delta must give the same graph as
/// a full replay, and the common commands must take the delta path.
#[test]
fn advancing_by_one_local_command_matches_a_full_replay() {
    let mut a = Writer::new(DEV_A);
    let (op_page, _) = a.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "Page".into(),
        tag: None,
    });
    let page = NodeId::Note(op_page);
    let mut notes = Vec::new();
    for index in 0..6 {
        let (op, _) = a.append_v1(Change::CreateWithText {
            place: Place {
                parent: Some(page),
                after: notes.last().copied(),
            },
            text: format!("v1 note {index}"),
            tag: None,
        });
        notes.push(NodeId::Note(op));
    }

    let mut fast = 0;
    let mut graph = a.graph();
    let mut check = |a: &Writer, graph: &mut ItemGraph, command: GraphOpId, expect_delta: bool| {
        let history = a.history();
        let full = ItemGraph::replay(&history).unwrap();
        let before = graph.clone();
        let took_delta = graph.advance(&history, command).unwrap();
        assert_eq!(
            took_delta, expect_delta,
            "unexpected delta/full-replay path for {command:?}"
        );
        if took_delta {
            fast += 1;
            assert_eq!(*graph, full, "delta differs from replay for {command:?}");
        } else {
            assert_eq!(
                *graph, before,
                "a refused delta must leave the graph as it was"
            );
            *graph = full;
        }
    };

    let (first, p_first, cmd, _) = a.create_item(Parent::Item(page), None, "first");
    check(&a, &mut graph, cmd, true);
    let (_, p_tail, cmd, _) = a.create_item(
        Parent::Item(page),
        Some(PlacementId::Legacy(notes[5])),
        "tail",
    );
    check(&a, &mut graph, cmd, true);
    let (child, p_child, cmd, _) = a.create_item(Parent::Item(first), None, "child");
    check(&a, &mut graph, cmd, true);
    let (shared, cmd, _) = a.place_existing(child, Parent::Item(notes[2]), None);
    check(&a, &mut graph, cmd, true);
    let (cmd, _, _) = a.move_placement(PlacementId::Legacy(notes[4]), Parent::Item(page), None);
    check(&a, &mut graph, cmd, true);
    let (cmd, _, _) = a.move_placement(
        PlacementId::Legacy(notes[1]),
        Parent::Item(first),
        Some(p_child),
    );
    check(&a, &mut graph, cmd, true);
    let (cmd, _, _) = a.move_placement(p_tail, Parent::Item(page), Some(p_first));
    check(&a, &mut graph, cmd, true);
    let (cmd, _) = a.remove_placement(shared);
    check(&a, &mut graph, cmd, true);
    let (cmd, _) = a.remove_placement(PlacementId::Legacy(notes[3]));
    check(&a, &mut graph, cmd, true);
    // A create after an anchor that v1 shows still appends its canonical v1
    // member, so the old forest is not renumbered and the delta applies.
    let (_, _, cmd, _) = a.create_item(
        Parent::Item(page),
        Some(PlacementId::Legacy(notes[0])),
        "middle",
    );
    check(&a, &mut graph, cmd, true);
    // Deletion, restore and undo replay in full.
    let (cmd, _) = a.delete_item(child);
    check(&a, &mut graph, cmd, false);
    let (cmd, _) = a.undo(OperationId::Graph(cmd));
    check(&a, &mut graph, cmd, false);

    assert_eq!(graph, a.graph());
    assert_eq!(
        fast, 10,
        "expected exactly 10 commands on the delta path, got {fast}"
    );
}

/// 4906653562: restoring one member of an old two-note deletion must not
/// show the other member again in Go back.
#[test]
fn restoring_one_member_keeps_the_rest_deleted_in_go_back_r112() {
    let mut writer = Writer::new(DEV_A);
    let parent = writer.note(None, None, "Parent");
    let child = writer.note(Some(parent), None, "Child");
    let members: BTreeSet<_> = [parent, child].into();
    let (deletion, _) = writer.append_v1(Change::Delete { members });
    assert!(!writer.visible_in_go_back(parent));

    let prepared = restore_item_command(
        &writer.history(),
        LIB,
        DEV_A,
        child,
        OperationId::Legacy(deletion),
    )
    .unwrap();
    writer
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    let graph = writer.graph();
    assert_eq!(graph.status(parent), ItemStatus::Deleted);
    assert_ne!(graph.status(child), ItemStatus::Deleted);
    // This build still hides the parent, so Go back must too.
    assert!(
        !writer.visible_in_go_back(parent),
        "Go back showed a note this build keeps deleted"
    );

    // Restoring the last member mirrors the whole v1 restore.
    let prepared = restore_item_command(
        &writer.history(),
        LIB,
        DEV_A,
        parent,
        OperationId::Legacy(deletion),
    )
    .unwrap();
    writer
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    assert_eq!(writer.graph().status(parent), ItemStatus::Live);
    assert!(writer.visible_in_go_back(parent));
    assert!(writer.visible_in_go_back(child));
}

/// 4906653562: a deletion of one note still mirrors its restore.
#[test]
fn restoring_a_single_note_deletion_still_mirrors_r112() {
    let mut writer = Writer::new(DEV_A);
    let note = writer.note(None, None, "Alone");
    let (deletion, _) = writer.append_v1(Change::Delete {
        members: [note].into(),
    });
    let prepared = restore_item_command(
        &writer.history(),
        LIB,
        DEV_A,
        note,
        OperationId::Legacy(deletion),
    )
    .unwrap();
    assert!(!prepared.legacy.is_empty());
    writer
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    assert!(writer.visible_in_go_back(note));
}

/// 4906675959: a retarget of a v1 link fails edge replay, so publishing it
/// must fail and leave the journal as it was.
#[test]
fn retargeting_a_v1_link_is_refused_before_the_journal_r112() {
    let mut writer = Writer::new(DEV_A);
    let a = writer.note(None, None, "A");
    let b = writer.note(None, None, "B");
    let c = writer.note(None, None, "C");
    writer.append_v1(Change::SetLink {
        node: a,
        target: b,
        present: true,
    });
    let before = writer.history();
    let (id, dependencies) = before.next_graph(DEV_A).unwrap();
    let command = Command {
        version: ENVELOPE_VERSION,
        library: LIB,
        id,
        dependencies,
        changes: vec![
            EdgeCommand::SetTo {
                id: EdgeId::Legacy { from: a, to: b },
                to: c,
                resolves: BTreeSet::new(),
            }
            .to_subchange()
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    assert!(
        writer.store.append_graph(&command, &[]).is_err(),
        "a command edge replay rejects reached the journal"
    );
    let after = writer.history();
    assert_eq!(after.commands.len(), before.commands.len());
    // The library still rebuilds from disk.
    let Writer {
        _dir: dir, store, ..
    } = writer;
    drop(store);
    let reopened = Store::open(dir.path(), DEV_B).unwrap();
    EdgeState::replay_history(&reopened.graph_history().unwrap()).unwrap();
}

/// 4906653571: a note an older build files after a note this build created
/// and reordered keeps its place.
#[test]
fn old_build_insert_after_mirrored_reorder_keeps_its_place_r112() {
    let mut old = Writer::new(DEV_A);
    let mut new = Writer::new(DEV_B);
    let (a, ua) = old.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let (b, ub) = old.append_v1(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(NodeId::Note(a)),
        },
        text: "B".into(),
        tag: None,
    });
    let (a, b) = (NodeId::Note(a), NodeId::Note(b));
    new.import(&ua);
    new.import(&ub);
    let after_a = root_placement(&new.graph(), a);
    let prepared = create_item_command(
        &new.history(),
        LIB,
        DEV_B,
        Parent::Root,
        Some(after_a),
        "C".into(),
        None,
    )
    .unwrap();
    let c = prepared.created_item.unwrap();
    let uc = new
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    old.import(&uc);
    assert_eq!(old.store.project().unwrap().children(None), vec![a, c, b]);
    let (d, ud) = old.append_v1(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(c),
        },
        text: "D".into(),
        tag: None,
    });
    let d = NodeId::Note(d);
    assert_eq!(
        old.store.project().unwrap().children(None),
        vec![a, c, d, b]
    );
    new.import(&ud);
    let order: Vec<_> = new
        .graph()
        .children(Parent::Root)
        .iter()
        .map(|placement| placement.child)
        .collect();
    assert_eq!(order, vec![a, c, d, b]);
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
    let (c, c_place, _, uc) = new.create_item(Parent::Root, Some(after_a), "C");
    let e_place = root_placement(&new.graph(), e);
    let (_, _, ue_move) = new.move_placement(e_place, Parent::Root, Some(c_place));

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
    let (c, _c_place, _, uc) = new_b.create_item(Parent::Root, Some(after_x), "C");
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
    let (f, _, _, uf) = new_b.create_item(Parent::Root, Some(after_x), "F");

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
    let (c, _, _, uc) = new_b.create_item(Parent::Root, Some(after_x), "C");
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
