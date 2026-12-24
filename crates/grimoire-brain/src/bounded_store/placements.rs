//! Placement actions for the terminal Outline (Brain session 10).
//!
//! A library that has never published a graph command keeps its v1 reads
//! and moves. The first placement command publishes through the session 1
//! envelope with its v1 mirror members, and from then on the Outline reads
//! child lists from the session 2 placement replay, so a child placed under
//! a shared parent appears wherever that parent is unfolded.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, TransactionBehavior};

use crate::graph::items::{
    ItemGraph, ItemStatus, Parent, Placement, PlacementId, PreparedCommand, Route, RouteRefresh,
};
use crate::graph::publication::History;
use crate::graph::{GraphOpId, LibraryId, Lifecycle, OperationId};
use crate::model::{Change, Edit, NodeId, OpId, Place};
use crate::projection::{
    OutlineRow, Result, apply_paged_edit, has_stamp, read_children, read_note, stamp_view,
};
use crate::readable;
use crate::review::cards_for_text;

use super::PagedBrain;

thread_local! {
    /// How publication refreshed the derived state on this thread. Tests use
    /// it to check that a command applies its delta.
    static HISTORY_LOADS: Cell<u64> = const { Cell::new(0) };
    static VIEW_ADVANCES: Cell<u64> = const { Cell::new(0) };
    static VIEW_LEFT_STALE: Cell<u64> = const { Cell::new(0) };
    static GRAPH_ADVANCES: Cell<u64> = const { Cell::new(0) };
    static GRAPH_REPLAYS_IN_MEMORY: Cell<u64> = const { Cell::new(0) };
    /// Plain v1 edits (typing) applied to the cached graph as a delta, and
    /// those that left it for the next read to replay.
    static GRAPH_EDIT_ADVANCES: Cell<u64> = const { Cell::new(0) };
    static GRAPH_EDITS_LEFT_STALE: Cell<u64> = const { Cell::new(0) };
}

fn count(counter: &'static std::thread::LocalKey<Cell<u64>>) {
    counter.with(|value| value.set(value.get() + 1));
}

/// The replayed placement graph for one journal revision.
pub(super) struct GraphCache {
    stamp: Vec<u8>,
    pub(super) history: History,
    pub(super) items: ItemGraph,
}

/// One row of an outline child list and the placement it is shown through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEntry {
    pub placement: PlacementId,
    pub row: OutlineRow,
}

/// What a placement action published. `command` is `None` when a library
/// with no graph commands kept its v1 move. Pass `undo` to
/// [`PagedBrain::undo_change`] to undo it, in either kind of library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementChange {
    pub command: Option<GraphOpId>,
    /// The edit Ctrl-Z takes back: the graph command, or the v1 move a
    /// library with no graph commands kept. `None` when nothing changed.
    pub undo: Option<OperationId>,
    pub placement: Option<PlacementId>,
    pub item: Option<NodeId>,
    /// The requested sibling anchor had gone, so the change appended.
    pub stale_anchor: bool,
}

/// What **Delete item everywhere…** confirms before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletePreview {
    pub item: NodeId,
    pub title: String,
    pub placements: usize,
    pub children: usize,
}

/// What removing one placement does. When the parent appears in more than
/// one route, the same row vanishes from each of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalPreview {
    pub placement: PlacementId,
    pub item: NodeId,
    pub title: String,
    pub parent: Option<NodeId>,
    pub parent_title: String,
    /// Routes from the outline root to the parent. Above one, the parent is
    /// shared and the row vanishes from every one of them.
    pub parent_routes: usize,
    pub other_locations: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteStep {
    pub placement: PlacementId,
    pub item: NodeId,
    pub title: String,
}

/// One placement of an item and the routes back to it from the outline
/// root. A placement under an Unfiled item has no route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemLocation {
    pub placement: PlacementId,
    pub parent: Option<NodeId>,
    pub parent_title: String,
    /// The first routes, in sibling order. [`PagedBrain::locations_page`]
    /// lists only as many as it was asked for.
    pub routes: Vec<Vec<RouteStep>>,
    /// Every route to this placement, counted without building them.
    pub route_count: u64,
}

/// Whether a cursor route still leads to its item, and the longest part of
/// it that is still there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteCheck {
    pub valid: bool,
    pub surviving_ancestor: Route,
}

impl PagedBrain {
    /// True once any graph command has been published. Until then the
    /// Outline keeps its v1 reads and moves.
    pub fn graph_active(&self) -> bool {
        self.journal.replica().has_graph_commands()
    }

    pub(super) fn graph_clock_floor(&mut self) -> Result<u64> {
        if !self.graph_active() {
            return Ok(0);
        }
        self.with_graph(|_, cache| Ok(cache.history.next_legacy(0)?.0.clock.saturating_sub(1)))
    }

    pub(super) fn with_graph<T>(
        &mut self,
        read: impl FnOnce(&mut Self, &GraphCache) -> Result<T>,
    ) -> Result<T> {
        self.with_graph_mut(|brain, cache| read(brain, cache))
    }

    /// As [`Self::with_graph`], for a command that publishes and then
    /// advances the cache to the new revision.
    pub(super) fn with_graph_mut<T>(
        &mut self,
        read: impl FnOnce(&mut Self, &mut GraphCache) -> Result<T>,
    ) -> Result<T> {
        self.journal.require_healthy()?;
        let stamp = self.journal.replica().projection_stamp();
        let mut cache = match self.graph.take() {
            Some(cache) if cache.stamp == stamp => cache,
            _ => {
                count(&HISTORY_LOADS);
                let history = self.journal.graph_history()?;
                let items = ItemGraph::replay(&history)?;
                GraphCache {
                    stamp,
                    history,
                    items,
                }
            }
        };
        let result = read(self, &mut cache);
        self.graph = Some(cache);
        result
    }

    /// How this thread's Brains refreshed after publishing, and how many full
    /// placement replays ran. Tests only.
    #[doc(hidden)]
    pub fn refresh_counts() -> BTreeMap<&'static str, u64> {
        let get = |counter: &'static std::thread::LocalKey<Cell<u64>>| counter.with(Cell::get);
        BTreeMap::from([
            ("history_loads", get(&HISTORY_LOADS)),
            ("view_advances", get(&VIEW_ADVANCES)),
            ("view_left_stale", get(&VIEW_LEFT_STALE)),
            ("graph_advances", get(&GRAPH_ADVANCES)),
            ("graph_replays_in_memory", get(&GRAPH_REPLAYS_IN_MEMORY)),
            ("graph_edit_advances", get(&GRAPH_EDIT_ADVANCES)),
            ("graph_edits_left_stale", get(&GRAPH_EDITS_LEFT_STALE)),
            (
                "graph_full_replays",
                ItemGraph::full_replays_on_this_thread(),
            ),
        ])
    }

    /// True when the derived outline view is stamped with the journal's
    /// current revision, so the next read needs no rebuild. Tests only.
    #[doc(hidden)]
    pub fn view_is_current(&mut self) -> Result<bool> {
        let stamp = self.projection_stamp();
        has_stamp(&self.view, &stamp)
    }

    /// The child list the Outline shows under `parent`, with the placement
    /// of each row. With `parent` `None` this lists named pages.
    pub fn outline_children(
        &mut self,
        parent: Option<NodeId>,
        offset: u32,
        count: u16,
    ) -> Result<Vec<OutlineEntry>> {
        self.refresh_view()?;
        let pages = parent.is_none();
        if !self.graph_active() {
            return Ok(read_children(&self.view, parent, offset, count, pages)?
                .into_iter()
                .map(|row| OutlineEntry {
                    placement: PlacementId::Legacy(row.id),
                    row,
                })
                .collect());
        }
        self.with_graph(|brain, cache| {
            let mut entries = Vec::new();
            for placement in cache
                .items
                .children(parent.map_or(Parent::Root, Parent::Item))
                .into_iter()
                .filter(|placement| !pages || matches!(placement.child, NodeId::Note(_)))
                .skip(usize::try_from(offset).unwrap_or(usize::MAX))
                .take(usize::from(count.min(120)))
            {
                entries.push(OutlineEntry {
                    placement: placement.id,
                    row: brain.graph_row(cache, placement.child)?,
                });
            }
            Ok(entries)
        })
    }

    fn graph_row(&self, cache: &GraphCache, item: NodeId) -> Result<OutlineRow> {
        let body = match read_note(&self.view, item)? {
            Some(body) => body,
            None => cache
                .items
                .item(item)
                .map(|record| record.body.clone())
                .unwrap_or_default(),
        };
        Ok(OutlineRow {
            id: item,
            body,
            has_children: !cache.items.children(Parent::Item(item)).is_empty(),
        })
    }

    /// Live items with no placement, which **Unfiled** lists. Their own
    /// children open through [`PagedBrain::outline_children`].
    pub fn unfiled(&mut self, offset: u32, count: u16) -> Result<Vec<OutlineRow>> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let mut rows = Vec::new();
            for &item in cache
                .items
                .unfiled_roots()
                .iter()
                .filter(|item| matches!(item, NodeId::Note(_)))
                .skip(usize::try_from(offset).unwrap_or(usize::MAX))
                .take(usize::from(count.min(120)))
            {
                rows.push(brain.graph_row(cache, item)?);
            }
            Ok(rows)
        })
    }

    /// Where a live placement sits now: its item and parent (`None` for the
    /// outline root). Removed, hidden or unknown placements return `None`.
    pub fn placement_state(
        &mut self,
        placement: PlacementId,
    ) -> Result<Option<(NodeId, Option<NodeId>)>> {
        self.refresh_view()?;
        if !self.graph_active() {
            let PlacementId::Legacy(node) = placement else {
                return Ok(None);
            };
            let parent: Option<String> = self
                .view
                .prepare_cached("SELECT parent FROM live_outline WHERE node=?1")?
                .query_row([serde_json::to_string(&node)?], |row| row.get(0))
                .optional()?;
            return Ok(match parent {
                None => None,
                Some(parent) if parent.is_empty() => Some((node, None)),
                Some(parent) => Some((node, Some(serde_json::from_str(&parent)?))),
            });
        }
        self.with_graph(|_, cache| {
            Ok(live_placement(&cache.items, placement).map(|found| {
                (
                    found.child,
                    match found.position.parent {
                        Parent::Root => None,
                        Parent::Item(parent) => Some(parent),
                    },
                )
            }))
        })
    }

    pub fn item_status(&mut self, item: NodeId) -> Result<ItemStatus> {
        self.refresh_view()?;
        self.with_graph(|_, cache| Ok(cache.items.status(item)))
    }

    /// True when a save could not be confirmed and the store must be opened
    /// again from disk before it takes another edit.
    pub fn needs_reopen(&self) -> bool {
        self.journal.require_healthy().is_err()
    }

    /// Check a cursor route without listing the item's other routes, for a
    /// caller that only needs to know whether it still holds.
    pub fn check_route(&mut self, route: &[PlacementId], item: NodeId) -> Result<RouteCheck> {
        self.refresh_view()?;
        self.with_graph(|_, cache| {
            let (valid, surviving_ancestor) = cache.items.check_route(route, item);
            Ok(RouteCheck {
                valid,
                surviving_ancestor,
            })
        })
    }

    /// Check a cursor route from the outline root against the current
    /// graph. A stale route falls back to its closest surviving ancestor.
    pub fn refresh_route(&mut self, route: &[PlacementId], item: NodeId) -> Result<RouteRefresh> {
        self.refresh_view()?;
        self.with_graph(|_, cache| Ok(cache.items.refresh_route(route, item)))
    }

    /// Create a note at a placement position. Until the first graph command,
    /// this is the ordinary v1 create.
    pub fn create_placed_note(
        &mut self,
        parent: Option<NodeId>,
        after: Option<PlacementId>,
        text: &str,
        tag: Option<NodeId>,
        added_links: BTreeSet<NodeId>,
    ) -> Result<(NodeId, PlacementId)> {
        self.refresh_view()?;
        if !self.graph_active() {
            // v1 appends where the graph says "first", so only an anchor or an
            // empty parent keeps the ordinary v1 create.
            let v1_after = match after {
                Some(PlacementId::Legacy(node)) => Some(Some(node)),
                Some(PlacementId::Created(_)) => None,
                None => read_children(&self.view, parent, 0, 1, false)?
                    .is_empty()
                    .then_some(None),
            };
            if let Some(after) = v1_after {
                let node = self.create_tagged_note_with_links(
                    Place { parent, after },
                    text,
                    tag,
                    added_links,
                )?;
                return Ok((node, PlacementId::Legacy(node)));
            }
        }
        for target in &added_links {
            self.require_visible(*target)?;
        }
        self.with_graph_mut(|brain, cache| {
            let mut prepared = cache.items.prepare_create(
                &cache.history,
                &brain.view,
                library(&cache.history),
                brain.device,
                parent.map_or(Parent::Root, Parent::Item),
                after,
                text.to_owned(),
                tag,
            )?;
            let node = prepared
                .created_item
                .ok_or("The new note has no identity")?;
            let placement = prepared
                .created_placement
                .ok_or("The new note has no placement")?;
            if let Some(edit) = prepared.legacy.first_mut() {
                let cards = cards_for_text(text, &[], edit.id);
                if !cards.is_empty() || !added_links.is_empty() {
                    let content = std::mem::replace(
                        &mut edit.change,
                        Change::Delete {
                            members: BTreeSet::new(),
                        },
                    );
                    edit.change = Change::NoteCards {
                        node,
                        content: Box::new(content),
                        cards,
                        added_links,
                    };
                }
            }
            brain.publish(cache, prepared)?;
            Ok((node, placement))
        })
    }

    /// Place an existing item under `parent` (`None` for the outline root)
    /// after a sibling placement, sharing its body, fields and children.
    pub fn place_existing(
        &mut self,
        item: NodeId,
        parent: Option<NodeId>,
        after: Option<PlacementId>,
    ) -> Result<PlacementChange> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let prepared = cache.items.prepare_place_existing(
                &cache.history,
                library(&cache.history),
                brain.device,
                item,
                parent.map_or(Parent::Root, Parent::Item),
                after,
            )?;
            brain.publish(cache, prepared)
        })
    }

    /// Indent, outdent or reorder one placement. A library with no graph
    /// commands keeps its v1 move.
    pub fn move_placement(
        &mut self,
        placement: PlacementId,
        parent: Option<NodeId>,
        after: Option<PlacementId>,
    ) -> Result<PlacementChange> {
        self.refresh_view()?;
        if !self.graph_active()
            && let PlacementId::Legacy(node) = placement
            && let Some((moving, place)) = self.v1_move(node, parent, after)?
        {
            let stale_anchor = match after {
                Some(anchor) => self.placement_state(anchor)?.map(|(_, at)| at) != Some(parent),
                None => false,
            };
            let undo = match moving {
                Some(moving) => Some(OperationId::Legacy(self.v1_move_edit(moving, place)?)),
                None => None,
            };
            return Ok(PlacementChange {
                command: None,
                undo,
                placement: Some(placement),
                item: Some(node),
                stale_anchor,
            });
        }
        self.with_graph_mut(|brain, cache| {
            let prepared = cache.items.prepare_move(
                &cache.history,
                &brain.view,
                library(&cache.history),
                brain.device,
                placement,
                parent.map_or(Parent::Root, Parent::Item),
                after,
            )?;
            let mut change = brain.publish(cache, prepared)?;
            change.placement = Some(placement);
            Ok(change)
        })
    }

    /// The ordinary v1 move, returning its edit so Ctrl-Z can take it back.
    fn v1_move_edit(&mut self, node: NodeId, place: Place) -> Result<OpId> {
        if !matches!(node, NodeId::Note(_))
            || !crate::projection::move_allowed(&self.view, node, place)?
        {
            return Err("Choose a destination outside this note and its children".into());
        }
        let edit = self.local_edit(Change::Move { node, place })?;
        let id = edit.id;
        self.require_visible(node)?;
        self.append(edit)?;
        Ok(id)
    }

    /// The last placement under `parent` other than `moving`, so a move
    /// without an anchor can append as v1 did.
    pub(super) fn last_child_placement(
        &mut self,
        parent: Option<NodeId>,
        moving: PlacementId,
    ) -> Result<Option<PlacementId>> {
        self.with_graph(|_, cache| {
            Ok(cache
                .items
                .children(parent.map_or(Parent::Root, Parent::Item))
                .into_iter()
                .rev()
                .map(|placement| placement.id)
                .find(|id| *id != moving))
        })
    }

    /// The v1 move that has the same result as a graph move, if one exists:
    /// the note to move (none when it is already in place) and where.
    fn v1_move(
        &self,
        node: NodeId,
        parent: Option<NodeId>,
        after: Option<PlacementId>,
    ) -> Result<Option<(Option<NodeId>, Place)>> {
        match after {
            Some(PlacementId::Legacy(anchor)) => Ok(Some((
                Some(node),
                Place {
                    parent,
                    after: Some(anchor),
                },
            ))),
            Some(PlacementId::Created(_)) => Ok(None),
            None => {
                let first: Vec<_> = read_children(&self.view, parent, 0, 2, false)?
                    .into_iter()
                    .map(|row| row.id)
                    .collect();
                Ok(match first.as_slice() {
                    [] => Some((
                        Some(node),
                        Place {
                            parent,
                            after: None,
                        },
                    )),
                    [only] if *only == node => Some((None, Place::default())),
                    [first, ..] if *first == node => Some((None, Place::default())),
                    // Second to first: move the first after it, as v1 did.
                    [first, second] if *second == node => Some((
                        Some(*first),
                        Place {
                            parent,
                            after: Some(node),
                        },
                    )),
                    _ => None,
                })
            }
        }
    }

    /// What removing this placement does, before the writer presses Delete.
    pub fn removal_preview(&mut self, placement: PlacementId) -> Result<RemovalPreview> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let found = live_placement(&cache.items, placement)
                .ok_or("This place for the note is gone. Refresh the outline")?;
            let (parent, parent_title, parent_routes) = match found.position.parent {
                Parent::Root => (None, "the outline".to_owned(), 1),
                // Counted over the placement graph: no route is built.
                Parent::Item(parent) => (
                    Some(parent),
                    brain.title(cache, parent)?,
                    usize::try_from(cache.items.route_count_to(parent)).unwrap_or(usize::MAX),
                ),
            };
            Ok(RemovalPreview {
                placement,
                item: found.child,
                title: brain.title(cache, found.child)?,
                parent,
                parent_title,
                parent_routes,
                other_locations: cache
                    .items
                    .placements_of(found.child)
                    .len()
                    .saturating_sub(1),
            })
        })
    }

    /// Remove this placement only. The item and its other placements stay.
    /// An item left without a placement is listed in Unfiled.
    pub fn remove_placement(&mut self, placement: PlacementId) -> Result<PlacementChange> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let item = live_placement(&cache.items, placement).map(|found| found.child);
            let prepared = cache.items.prepare_remove(
                &cache.history,
                library(&cache.history),
                brain.device,
                placement,
            )?;
            let mut change = brain.publish(cache, prepared)?;
            change.placement = Some(placement);
            change.item = item;
            Ok(change)
        })
    }

    /// The item and its placement count, for **Delete item everywhere…**.
    pub fn delete_preview(&mut self, item: NodeId) -> Result<DeletePreview> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            if cache
                .items
                .item(item)
                .is_none_or(|record| record.lifecycle != Lifecycle::Live)
            {
                return Err("This Brain note is hidden or missing".into());
            }
            Ok(DeletePreview {
                item,
                title: brain.title(cache, item)?,
                placements: cache.items.placements_of(item).len(),
                children: cache.items.children(Parent::Item(item)).len(),
            })
        })
    }

    /// Hide an item everywhere. Its children keep their identities and other
    /// placements; any left without one are listed in Unfiled.
    pub fn delete_everywhere(&mut self, item: NodeId) -> Result<PlacementChange> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let prepared = cache.items.prepare_delete(
                &cache.history,
                &brain.view,
                library(&cache.history),
                brain.device,
                item,
            )?;
            let mut change = brain.publish(cache, prepared)?;
            change.item = Some(item);
            Ok(change)
        })
    }

    /// Restore the newest deletion of an item. A concurrent deletion by
    /// another writer stays for review.
    pub fn restore_item(&mut self, item: NodeId) -> Result<PlacementChange> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let deletion = cache
                .items
                .active_item_deletions(item)
                .into_iter()
                .max()
                .ok_or("This note is not deleted")?;
            let prepared = cache.items.prepare_restore_item(
                &cache.history,
                library(&cache.history),
                brain.device,
                item,
                deletion,
            )?;
            let mut change = brain.publish(cache, prepared)?;
            change.item = Some(item);
            Ok(change)
        })
    }

    /// Undo one of this device's placement commands, including a removal or
    /// a deletion. Newer edits by others stay available.
    pub fn undo_placement_change(&mut self, command: GraphOpId) -> Result<()> {
        self.undo_change(OperationId::Graph(command))
    }

    /// Undo what a placement action published: a graph command, or the v1
    /// move a library with no graph commands kept. That v1 move is taken back
    /// with a v1 Undo, so the library stays on v1; once graph commands exist
    /// the graph undoes it as a legacy operation.
    pub fn undo_change(&mut self, target: OperationId) -> Result<()> {
        self.refresh_view()?;
        if let OperationId::Legacy(op) = target
            && !self.graph_active()
        {
            if op.device != self.device {
                return Err("Only this device's own changes can be undone here".into());
            }
            let mut edit = self.local_edit(Change::Undo { target: op })?;
            edit.dependencies.insert(op);
            self.append(edit)?;
            return Ok(());
        }
        self.with_graph_mut(|brain, cache| {
            let prepared = cache.items.prepare_undo(
                &cache.history,
                library(&cache.history),
                brain.device,
                target,
            )?;
            brain.publish(cache, prepared).map(|_| ())
        })
    }

    /// Every placement of an item and every route back to each. A heavily
    /// shared item can have very many: [`Self::locations_page`] bounds them.
    pub fn locations(&mut self, item: NodeId) -> Result<Vec<ItemLocation>> {
        self.locations_page(item, usize::MAX)
    }

    /// Every placement of an item with its route count, and at most `limit`
    /// routes in all, in sibling order. Routes past the limit are counted,
    /// not built, and their steps are not titled.
    pub fn locations_page(&mut self, item: NodeId, limit: usize) -> Result<Vec<ItemLocation>> {
        self.locations_page_from(item, 0, limit)
    }

    /// Every placement of an item with its route count, and at most `limit`
    /// routes starting at zero-based route `offset`, in sibling order. Routes
    /// outside `[offset, offset + limit)` are counted, not built, and their
    /// steps are not titled.
    pub fn locations_page_from(
        &mut self,
        item: NodeId,
        offset: u64,
        limit: usize,
    ) -> Result<Vec<ItemLocation>> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let mut skip = offset;
            let mut left = limit;
            let mut locations = Vec::new();
            for placement in cache.items.placements_of(item) {
                let (parent, parent_title, route_count) = match placement.position.parent {
                    Parent::Root => (None, "Pages".to_owned(), 1),
                    Parent::Item(parent) => (
                        Some(parent),
                        brain.title(cache, parent)?,
                        cache.items.route_count_to(parent),
                    ),
                };
                let mut steps = Vec::new();
                if route_count > 0 {
                    if route_count < u64::MAX && skip >= route_count {
                        skip -= route_count;
                    } else if left > 0 {
                        let local_offset = skip;
                        skip = 0;
                        let prefixes = match placement.position.parent {
                            Parent::Root => {
                                if local_offset == 0 {
                                    vec![Route::new()]
                                } else {
                                    Vec::new()
                                }
                            }
                            Parent::Item(parent) => {
                                cache.items.routes_to_slice(parent, local_offset, left)
                            }
                        };
                        for mut route in prefixes.into_iter().take(left) {
                            route.push(placement.id);
                            steps.push(brain.route_steps(cache, &route)?);
                        }
                        left -= steps.len();
                    } else {
                        skip = 0;
                    }
                }
                locations.push(ItemLocation {
                    placement: placement.id,
                    parent,
                    parent_title,
                    routes: steps,
                    route_count,
                });
            }
            Ok(locations)
        })
    }

    fn route_steps(&self, cache: &GraphCache, route: &Route) -> Result<Vec<RouteStep>> {
        let mut steps = Vec::new();
        for &placement in route {
            let item = cache
                .items
                .placement(placement)
                .map(|found| found.child)
                .ok_or("A route names a missing placement")?;
            steps.push(RouteStep {
                placement,
                item,
                title: self.title(cache, item)?,
            });
        }
        Ok(steps)
    }

    pub(super) fn title(&self, cache: &GraphCache, item: NodeId) -> Result<String> {
        Ok(match item {
            NodeId::Today(date) => format!("Today {}", date.format("%Y-%m-%d")),
            NodeId::Builtin(tag) => tag.name().to_owned(),
            _ => {
                let body = match read_note(&self.view, item)? {
                    Some(body) => body,
                    None => cache
                        .items
                        .item(item)
                        .map(|record| record.body.clone())
                        .unwrap_or_default(),
                };
                body.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("Untitled note")
                    .to_owned()
            }
        })
    }

    /// One user command, published once with its v1 members. The journal
    /// save comes first and alone makes the command durable. The outline view
    /// and the placement graph then take its delta; if either cannot, it keeps
    /// the old revision's stamp and the next read rebuilds it from the
    /// journal, so a failure here never loses or rewrites saved data.
    pub(super) fn publish(
        &mut self,
        cache: &mut GraphCache,
        prepared: PreparedCommand,
    ) -> Result<PlacementChange> {
        let view_before = self.projection_stamp();
        self.journal
            .append_graph_with(&cache.history, &prepared.command, &prepared.legacy)?;
        if self
            .advance_view(&view_before, &prepared.legacy)
            .unwrap_or(false)
        {
            count(&VIEW_ADVANCES);
        } else {
            count(&VIEW_LEFT_STALE);
        }
        let stamp = self.journal.replica().projection_stamp();
        if advance_graph(cache, &prepared, stamp).is_err() {
            // An empty stamp never matches, so the next read replays.
            cache.stamp.clear();
        } else {
            #[cfg(debug_assertions)]
            {
                let full = self.journal.replica().read_graph_history_raw()?;
                debug_assert_eq!(
                    cache.history, full,
                    "cached History diverged from full journal read after publish"
                );
            }
        }
        self.wake_readable();
        Ok(PlacementChange {
            command: Some(prepared.command.id),
            undo: Some(OperationId::Graph(prepared.command.id)),
            placement: prepared.created_placement,
            item: prepared.created_item,
            stale_anchor: prepared.stale_anchor,
        })
    }
}

impl PagedBrain {
    /// Apply a published command's v1 members to the outline view in one
    /// transaction, as an ordinary v1 append does. Returns `false`, leaving
    /// the view at its old stamp, when the view was not current or a member
    /// needs the full rebuild.
    fn advance_view(&mut self, before: &[u8], edits: &[crate::model::Edit]) -> Result<bool> {
        let after = self.projection_stamp();
        let transaction = self
            .view
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !has_stamp(&transaction, before)? {
            return Ok(false);
        }
        for edit in edits {
            let old = if matches!(edit.change, Change::Move { .. }) {
                readable::affected_root(&transaction, &edit.change)?
            } else {
                None
            };
            if !apply_paged_edit(&transaction, edit)? {
                return Ok(false);
            }
            readable::mark_edit(
                &transaction,
                edit.content(),
                NodeId::Note(edit.id),
                old,
                &after,
            )?;
        }
        stamp_view(&transaction, &after)?;
        transaction.commit()?;
        Ok(true)
    }
}

/// Move the cached graph to the revision a command just published: the same
/// history plus the command, applied as a delta where the replay allows it
/// and otherwise replayed in memory without reading the journal again.
fn advance_graph(cache: &mut GraphCache, prepared: &PreparedCommand, stamp: Vec<u8>) -> Result<()> {
    cache.stamp.clear();
    cache
        .history
        .advance_graph(prepared.command.clone(), prepared.legacy.clone())?;
    if cache.items.advance(&cache.history, prepared.command.id)? {
        count(&GRAPH_ADVANCES);
    } else {
        count(&GRAPH_REPLAYS_IN_MEMORY);
        cache.items = ItemGraph::replay(&cache.history)?;
    }
    cache.stamp = stamp;
    Ok(())
}

impl GraphCache {
    /// Move the cache past a plain v1 edit that was just appended, as
    /// [`advance_graph`] does for a command. `before` is the journal stamp the
    /// append started from. When the cache was not at that revision, or the
    /// edit needs a full replay (a create, move, delete and the like), the
    /// stamp is cleared and the next read replays the journal as before.
    pub(super) fn advance_edit(&mut self, before: &[u8], edit: &Edit, stamp: Vec<u8>) {
        if self.stamp == before && self.try_advance_edit(edit, stamp).is_ok() {
            count(&GRAPH_EDIT_ADVANCES);
        } else {
            count(&GRAPH_EDITS_LEFT_STALE);
            // An empty stamp never matches, so the next read replays.
            self.stamp.clear();
        }
    }

    fn try_advance_edit(&mut self, edit: &Edit, stamp: Vec<u8>) -> Result<()> {
        self.stamp.clear();
        self.history.advance_legacy(edit.clone())?;
        if !self.items.advance_legacy(&self.history, edit.id)? {
            return Err("The edit needs a full replay".into());
        }
        self.stamp = stamp;
        Ok(())
    }
}

fn live_placement(items: &ItemGraph, placement: PlacementId) -> Option<&Placement> {
    let found = items.placement(placement)?;
    items
        .placements_of(found.child)
        .into_iter()
        .find(|live| live.id == placement && live.lifecycle == Lifecycle::Live)
}

/// The library identity for the next command; see
/// [`History::library_or_derived`]. Only an empty library gets a new one.
pub(super) fn library(history: &History) -> LibraryId {
    history
        .library_or_derived()
        .unwrap_or_else(LibraryId::generate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    const DEVICE: u64 = 1;

    #[test]
    fn rc36_cr250_063_legacy_move_reports_missing_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let mut brain = PagedBrain::open(dir.path(), DEVICE).unwrap();
        let page = brain.create_note(Place::default()).unwrap();
        let other = brain.create_note(Place::default()).unwrap();
        let moving = brain.create_note(Place::default()).unwrap();
        let anchor = brain
            .create_note(Place {
                parent: Some(other),
                after: None,
            })
            .unwrap();
        let outcome = brain
            .move_placement(
                PlacementId::Legacy(moving),
                Some(page),
                Some(PlacementId::Legacy(anchor)),
            )
            .unwrap();
        assert!(outcome.stale_anchor);
        assert_eq!(
            brain.placement_state(PlacementId::Legacy(moving)).unwrap(),
            Some((moving, Some(page)))
        );
    }

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()
    }

    /// A chain of `depth` diamonds under Today: each level has a left and a
    /// right note, and one join note placed under both, so the last join is
    /// reached by 2^depth routes.
    fn layered(depth: usize) -> (tempfile::TempDir, PagedBrain, NodeId) {
        let dir = tempfile::tempdir().unwrap();
        let mut brain = PagedBrain::open(dir.path(), DEVICE).unwrap();
        let mut parent = brain.ensure_today(date()).unwrap();
        for level in 1..=depth {
            let (left, _) = brain
                .create_placed_note(
                    Some(parent),
                    None,
                    &format!("L{level} left"),
                    None,
                    BTreeSet::new(),
                )
                .unwrap();
            let (right, _) = brain
                .create_placed_note(
                    Some(parent),
                    None,
                    &format!("L{level} right"),
                    None,
                    BTreeSet::new(),
                )
                .unwrap();
            let (join, _) = brain
                .create_placed_note(
                    Some(left),
                    None,
                    &format!("L{level} join"),
                    None,
                    BTreeSet::new(),
                )
                .unwrap();
            brain.place_existing(join, Some(right), None).unwrap();
            parent = join;
        }
        (dir, brain, parent)
    }

    fn placements_of(page: Vec<ItemLocation>) -> Vec<Vec<PlacementId>> {
        page.into_iter()
            .flat_map(|location| location.routes)
            .map(|route| route.into_iter().map(|step| step.placement).collect())
            .collect()
    }

    #[test]
    fn locations_page_from_concatenates_to_exact_all_routes() {
        let (_dir, mut brain, leaf) = layered(5);
        let all = placements_of(brain.locations(leaf).unwrap());
        assert_eq!(all.len(), 32);

        let mut paged = Vec::new();
        let mut offset = 0u64;
        loop {
            let routes = placements_of(brain.locations_page_from(leaf, offset, 9).unwrap());
            if routes.is_empty() {
                break;
            }
            paged.extend(routes);
            offset += 9;
            assert!(offset < 64, "paging did not stop");
        }
        assert_eq!(paged, all);
    }

    #[test]
    fn locations_page_from_skips_millions_of_routes_in_bounded_visits() {
        let (_dir, mut brain, leaf) = layered(23);
        let before = ItemGraph::route_visits_on_this_thread();
        let page = brain.locations_page_from(leaf, 4_000_000, 9).unwrap();
        let visited = ItemGraph::route_visits_on_this_thread() - before;

        let total: u64 = page.iter().map(|location| location.route_count).sum();
        assert_eq!(total, 1 << 23);
        let listed: usize = page.iter().map(|location| location.routes.len()).sum();
        assert_eq!(listed, 9);
        assert!(visited < 10_000, "visited {visited} placements");
        for location in &page {
            for route in &location.routes {
                assert_eq!(route.last().unwrap().item, leaf);
            }
        }
    }
}
