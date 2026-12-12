//! Placement actions for the terminal Outline (Brain session 10).
//!
//! A library that has never published a graph command keeps its v1 reads
//! and moves. The first placement command publishes through the session 1
//! envelope with its v1 mirror members, and from then on the Outline reads
//! child lists from the session 2 placement replay, so a child placed under
//! a shared parent appears wherever that parent is unfolded.

use std::collections::BTreeSet;

use rusqlite::OptionalExtension;

use crate::graph::items::{
    ItemGraph, ItemStatus, Parent, Placement, PlacementId, PreparedCommand, Route, RouteRefresh,
    create_item_command, delete_item_command, move_placement_command, place_existing_command,
    remove_placement_command, restore_item_command, undo_command,
};
use crate::graph::publication::History;
use crate::graph::{GraphOpId, LibraryId, Lifecycle, OperationId};
use crate::model::{Change, NodeId, Place};
use crate::projection::{OutlineRow, Result, read_children, read_note};
use crate::review::cards_for_text;

use super::PagedBrain;

/// The replayed placement graph for one journal revision.
pub(super) struct GraphCache {
    stamp: Vec<u8>,
    history: History,
    items: ItemGraph,
}

/// One row of an outline child list and the placement it is shown through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEntry {
    pub placement: PlacementId,
    pub row: OutlineRow,
}

/// What a placement action published. `command` is `None` when a library
/// with no graph commands kept its v1 move. Pass `command` to
/// [`PagedBrain::undo_placement_change`] to undo it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementChange {
    pub command: Option<GraphOpId>,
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
    pub routes: Vec<Vec<RouteStep>>,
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

    fn with_graph<T>(
        &mut self,
        read: impl FnOnce(&mut Self, &GraphCache) -> Result<T>,
    ) -> Result<T> {
        self.journal.require_healthy()?;
        let stamp = self.journal.replica().projection_stamp();
        let cache = match self.graph.take() {
            Some(cache) if cache.stamp == stamp => cache,
            _ => {
                let history = self.journal.graph_history()?;
                let items = ItemGraph::replay(&history)?;
                GraphCache {
                    stamp,
                    history,
                    items,
                }
            }
        };
        let result = read(self, &cache);
        self.graph = Some(cache);
        result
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
        self.with_graph(|brain, cache| {
            let mut prepared = create_item_command(
                &cache.history,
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
            brain.publish(prepared)?;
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
        self.with_graph(|brain, cache| {
            let prepared = place_existing_command(
                &cache.history,
                library(&cache.history),
                brain.device,
                item,
                parent.map_or(Parent::Root, Parent::Item),
                after,
            )?;
            brain.publish(prepared)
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
            if let Some(moving) = moving {
                self.move_legacy_note(moving, place)?;
            }
            return Ok(PlacementChange {
                command: None,
                placement: Some(placement),
                item: Some(node),
                stale_anchor: false,
            });
        }
        self.with_graph(|brain, cache| {
            let prepared = move_placement_command(
                &cache.history,
                library(&cache.history),
                brain.device,
                placement,
                parent.map_or(Parent::Root, Parent::Item),
                after,
            )?;
            let mut change = brain.publish(prepared)?;
            change.placement = Some(placement);
            Ok(change)
        })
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
                .map(|placement| placement.id)
                .filter(|id| *id != moving)
                .last())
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
                Parent::Item(parent) => (
                    Some(parent),
                    brain.title(cache, parent)?,
                    cache.items.routes_to(parent).len(),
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
        self.with_graph(|brain, cache| {
            let item = live_placement(&cache.items, placement).map(|found| found.child);
            let prepared = remove_placement_command(
                &cache.history,
                library(&cache.history),
                brain.device,
                placement,
            )?;
            let mut change = brain.publish(prepared)?;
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
        self.with_graph(|brain, cache| {
            let prepared =
                delete_item_command(&cache.history, library(&cache.history), brain.device, item)?;
            let mut change = brain.publish(prepared)?;
            change.item = Some(item);
            Ok(change)
        })
    }

    /// Restore the newest deletion of an item. A concurrent deletion by
    /// another writer stays for review.
    pub fn restore_item(&mut self, item: NodeId) -> Result<PlacementChange> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let deletion = cache
                .items
                .active_item_deletions(item)
                .into_iter()
                .max()
                .ok_or("This note is not deleted")?;
            let prepared = restore_item_command(
                &cache.history,
                library(&cache.history),
                brain.device,
                item,
                deletion,
            )?;
            let mut change = brain.publish(prepared)?;
            change.item = Some(item);
            Ok(change)
        })
    }

    /// Undo one of this device's placement commands, including a removal or
    /// a deletion. Newer edits by others stay available.
    pub fn undo_placement_change(&mut self, command: GraphOpId) -> Result<()> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let prepared = undo_command(
                &cache.history,
                library(&cache.history),
                brain.device,
                OperationId::Graph(command),
            )?;
            brain.publish(prepared).map(|_| ())
        })
    }

    /// Every placement of an item and the routes back to each.
    pub fn locations(&mut self, item: NodeId) -> Result<Vec<ItemLocation>> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let routes = cache.items.routes_to(item);
            let mut locations = Vec::new();
            for placement in cache.items.placements_of(item) {
                let (parent, parent_title) = match placement.position.parent {
                    Parent::Root => (None, "Pages".to_owned()),
                    Parent::Item(parent) => (Some(parent), brain.title(cache, parent)?),
                };
                let mut steps = Vec::new();
                for route in routes
                    .iter()
                    .filter(|route| route.last() == Some(&placement.id))
                {
                    steps.push(brain.route_steps(cache, route)?);
                }
                locations.push(ItemLocation {
                    placement: placement.id,
                    parent,
                    parent_title,
                    routes: steps,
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

    fn title(&self, cache: &GraphCache, item: NodeId) -> Result<String> {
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

    /// One user command, published once with its v1 members.
    fn publish(&mut self, prepared: PreparedCommand) -> Result<PlacementChange> {
        self.journal
            .append_graph(&prepared.command, &prepared.legacy)?;
        // The derived view is stamped with the previous revision, so the next
        // read rebuilds it from the journal, mirror members included.
        self.graph = None;
        self.wake_readable();
        Ok(PlacementChange {
            command: Some(prepared.command.id),
            placement: prepared.created_placement,
            item: prepared.created_item,
            stale_anchor: prepared.stale_anchor,
        })
    }
}

fn live_placement(items: &ItemGraph, placement: PlacementId) -> Option<&Placement> {
    let found = items.placement(placement)?;
    items
        .placements_of(found.child)
        .into_iter()
        .find(|live| live.id == placement && live.lifecycle == Lifecycle::Live)
}

fn library(history: &History) -> LibraryId {
    history.library.unwrap_or_else(LibraryId::generate)
}
