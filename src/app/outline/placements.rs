//! Placement actions in the terminal Outline: Place existing item…, item
//! locations, removing one placement with Undo, Delete item everywhere…,
//! Unfiled, moves, and the checks a draft makes before it writes.

use std::collections::BTreeSet;

use anyhow::Context;
use chrono::{Local, NaiveDate};
use grimoire_brain::bounded_store::{DeletePreview, PagedBrain, RouteStep};
use grimoire_brain::graph::items::PlacementId;
use grimoire_brain::model::{NodeId, Place};
use grimoire_core::editor::Editor;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{
    App, CommonplaceDesk, DeskView, Draft, Location, Outline, PAGE_SIZE, Prompt, commands,
    note_title,
};

/// The Outline's rows in the menu and in Find anything (Ctrl-K).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineAction {
    PlaceExisting,
    NewChild,
    MakeCard,
    Locations,
    RemovePlacement,
    DeleteEverywhere,
    Unfiled,
}

impl OutlineAction {
    pub const ALL: [Self; 7] = [
        Self::PlaceExisting,
        Self::NewChild,
        Self::MakeCard,
        Self::Locations,
        Self::RemovePlacement,
        Self::DeleteEverywhere,
        Self::Unfiled,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlaceExisting => "Place existing item…",
            Self::NewChild => "New child…",
            Self::MakeCard => "Make card…",
            Self::Locations => "Item locations",
            Self::RemovePlacement => "Remove this placement",
            Self::DeleteEverywhere => "Delete item everywhere…",
            Self::Unfiled => "Unfiled",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::MakeCard => "Shift-C",
            Self::Locations => "i",
            Self::RemovePlacement => "Del",
            Self::DeleteEverywhere => "Shift-Del",
            Self::PlaceExisting | Self::NewChild | Self::Unfiled => "",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::PlaceExisting => {
                "Puts a note you already have in a second place. Its words and children are shared."
            }
            Self::NewChild => "Starts a new note under the selected one.",
            Self::MakeCard => {
                "Starts a study card linked to the selected note without changing the note."
            }
            Self::Locations => {
                "Shows every place the selected note sits, with the way back to each."
            }
            Self::RemovePlacement => {
                "Takes the note out of this place only. Its other places stay. Ctrl-Z undoes it."
            }
            Self::DeleteEverywhere => "Asks first, then deletes the note from every place it sits.",
            Self::Unfiled => "Lists notes that have no place in the outline yet.",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Placing {
    item: NodeId,
    pub(super) title: String,
}

/// The box **Delete item everywhere…** opens.
pub(super) struct Confirm {
    preview: DeletePreview,
}

impl Confirm {
    pub(super) fn lines(&self) -> Vec<String> {
        let preview = &self.preview;
        let mut lines = vec![
            "Delete item everywhere?".to_owned(),
            String::new(),
            format!("“{}”", preview.title),
            match preview.placements {
                0 => "It has no place in the outline. It leaves Unfiled.".to_owned(),
                1 => "It has 1 place in the outline. It goes from there.".to_owned(),
                count => format!("It has {count} places in the outline. It goes from every one."),
            },
        ];
        match preview.children {
            0 => {}
            1 => {
                lines.push("Its child note stays. With no other place, it goes to Unfiled.".into())
            }
            count => lines.push(format!(
                "Its {count} child notes stay. Any with no other place go to Unfiled."
            )),
        }
        lines.push("Ctrl-Z undoes it afterwards.".into());
        lines
    }
}

/// What changed under a draft since it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DraftWarning {
    Deleted,
    Changed,
    Moved,
    ParentGone,
}

impl DraftWarning {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Deleted => {
                "This note was deleted while you edited. Enter saves your words as a new note here. Esc keeps editing."
            }
            Self::Changed => {
                "This note changed while you edited. Enter saves your version over it. Esc keeps editing."
            }
            Self::Moved => {
                "This note moved or lost this place while you edited. Enter saves it where it is now. Esc keeps editing."
            }
            Self::ParentGone => {
                "The page for this draft was deleted. Enter saves it in Today. Esc keeps editing."
            }
        }
    }

    pub(super) fn short(self) -> &'static str {
        match self {
            Self::Deleted => "This note was deleted elsewhere.",
            Self::Changed => "This note changed elsewhere.",
            Self::Moved => "This note moved elsewhere.",
            Self::ParentGone => "The page for this draft was deleted.",
        }
    }
}

type BrainResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn brain<T>(result: BrainResult<T>) -> anyhow::Result<T> {
    result.map_err(anyhow::Error::msg)
}

/// Whether the draft's target moved, changed or went since it started.
pub(super) fn draft_warning(
    store: &mut PagedBrain,
    draft: &Draft,
) -> anyhow::Result<(Option<DraftWarning>, DraftSeen)> {
    let mut seen = DraftSeen::default();
    if let Some(node) = draft.node {
        let current = brain(store.note(node))?;
        seen.note = Some(current.clone());
        let Some(current) = current else {
            return Ok((Some(DraftWarning::Deleted), seen));
        };
        if draft.base.as_ref().is_some_and(|base| *base != current) {
            return Ok((Some(DraftWarning::Changed), seen));
        }
        if let Some(placement) = draft.placement {
            let state = brain(store.placement_state(placement))?;
            seen.placement = Some(state);
            if state != Some((node, draft.parent)) {
                return Ok((Some(DraftWarning::Moved), seen));
            }
        }
    } else if let Some(parent) = draft.parent {
        let exists = brain(store.note(parent))?.is_some();
        seen.parent = Some(exists);
        if !exists {
            return Ok((Some(DraftWarning::ParentGone), seen));
        }
    }
    Ok((None, seen))
}

/// What [`draft_warning`] read from the library. **Save anyway** holds
/// only for the exact state the writer was warned about: if it changes
/// again before the second Enter, the writer is asked again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DraftSeen {
    note: Option<Option<String>>,
    placement: Option<Option<(NodeId, Option<NodeId>)>>,
    parent: Option<bool>,
}

/// Write the draft where it was started, or where the writer agreed.
pub(super) fn write_draft(
    store: &mut PagedBrain,
    draft: &Draft,
    body: &str,
    links: BTreeSet<NodeId>,
    date: NaiveDate,
) -> anyhow::Result<NodeId> {
    match (draft.node, draft.warning) {
        (Some(_), Some(DraftWarning::Deleted)) => {
            let parent = match draft.parent {
                Some(parent) if brain(store.note(parent))?.is_some() => parent,
                _ => brain(store.ensure_today(date))?,
            };
            brain(store.create_tagged_note_with_links(
                Place {
                    parent: Some(parent),
                    after: None,
                },
                body,
                None,
                links,
            ))
        }
        (Some(node), _) => {
            brain(store.set_note_with_links(node, body, links))?;
            Ok(node)
        }
        (None, Some(DraftWarning::ParentGone)) => {
            let today = brain(store.ensure_today(date))?;
            brain(store.create_tagged_note_with_links(
                Place {
                    parent: Some(today),
                    after: None,
                },
                body,
                draft.create_tag,
                links,
            ))
        }
        (None, _) if draft.from_search => brain(store.create_tagged_note_with_links(
            Place {
                parent: draft.parent,
                after: draft.after_row,
            },
            body,
            draft.create_tag,
            links,
        )),
        (None, _) => {
            let after = match (draft.append, draft.parent) {
                (true, Some(parent)) => last_child(store, parent)?,
                _ => draft.after,
            };
            let (node, _) = brain(store.create_placed_note(
                draft.parent,
                after,
                body,
                draft.create_tag,
                links,
            ))?;
            Ok(node)
        }
    }
}

fn last_child(store: &mut PagedBrain, parent: NodeId) -> anyhow::Result<Option<PlacementId>> {
    let mut offset = 0;
    let mut last = None;
    loop {
        let page = brain(store.outline_children(Some(parent), offset, 120))?;
        let Some(entry) = page.last() else {
            return Ok(last);
        };
        last = Some(entry.placement);
        if page.len() < 120 {
            return Ok(last);
        }
        offset += 120;
    }
}

/// Where a placement sits in a list, as a page offset and a row.
fn find_row(
    store: &mut PagedBrain,
    parent: Option<NodeId>,
    placement: PlacementId,
) -> anyhow::Result<Option<(u32, usize)>> {
    let mut offset = 0u32;
    loop {
        let page = brain(store.outline_children(parent, offset, 120))?;
        if let Some(index) = page.iter().position(|entry| entry.placement == placement) {
            let index = offset + u32::try_from(index).unwrap_or(u32::MAX);
            let page_size = u32::from(PAGE_SIZE);
            let start = index / page_size * page_size;
            return Ok(Some((start, usize::try_from(index - start).unwrap_or(0))));
        }
        if page.len() < 120 {
            return Ok(None);
        }
        offset += 120;
    }
}

/// Routes shown per page in **Item locations**, matching keys `1` to `9`
/// so every route on any page opens the same way.
const LOCATION_ROUTES: usize = 9;

/// Cap on individual off-page location lines, so a note in thousands of
/// places still draws quickly; the rest are summed up in one line.
const OFF_PAGE_LOCATION_LINES: usize = 24;

/// One page of **Item locations**: the lines to draw, the routes `1` to `9`
/// open, which page it is after clamping, and whether a later page exists.
pub(super) struct LocationPage {
    pub(super) lines: Vec<String>,
    pub(super) routes: Vec<Vec<RouteStep>>,
    pub(super) page: u64,
    pub(super) has_more: bool,
}

fn route_text(route: &[RouteStep]) -> String {
    let parents = &route[..route.len().saturating_sub(1)];
    let mut text = match parents.first().map(|step| step.item) {
        Some(NodeId::Today(_)) | None => String::new(),
        Some(_) => "Pages › ".to_owned(),
    };
    if parents.is_empty() {
        text.push_str("Pages");
    }
    text.push_str(
        &parents
            .iter()
            .map(|step| step.title.as_str())
            .collect::<Vec<_>>()
            .join(" › "),
    );
    text
}

/// The first page of the details `i` shows, with the note's locations.
pub(super) fn describe_with_locations(
    store: &mut PagedBrain,
    node: NodeId,
) -> anyhow::Result<(Vec<String>, Vec<Vec<RouteStep>>)> {
    let mut page = describe_with_locations_page(store, node, 0)?;
    if page.has_more {
        // Panels show the first page only; the details page through the rest.
        page.lines
            .push("   More routes: press I on the note, then Page Down.".into());
    }
    Ok((page.lines, page.routes))
}

/// One page of the details `i` shows. Only that page's routes are built;
/// the rest are counted.
pub(super) fn describe_with_locations_page(
    store: &mut PagedBrain,
    node: NodeId,
    mut page: u64,
) -> anyhow::Result<LocationPage> {
    let mut lines = commands::describe(store, node)?;
    let page_size = u64::try_from(LOCATION_ROUTES).unwrap_or(9);
    let mut offset = page.saturating_mul(page_size);
    let mut locations = brain(store.locations_page_from(node, offset, LOCATION_ROUTES))?;
    let total_routes = locations.iter().fold(0u64, |total, location| {
        total.saturating_add(location.route_count)
    });
    if total_routes > 0 && total_routes < u64::MAX {
        let total_pages = total_routes.div_ceil(page_size);
        if page >= total_pages {
            page = total_pages - 1;
            offset = page.saturating_mul(page_size);
            locations = brain(store.locations_page_from(node, offset, LOCATION_ROUTES))?;
        }
    }
    let mut routes = Vec::new();
    lines.push(String::new());
    let has_more = if locations.is_empty() {
        lines.push("Unfiled · no place in the outline yet.".into());
        lines.push("Place existing item… gives it one.".into());
        false
    } else {
        let places = match locations.len() {
            1 => "1 place".to_owned(),
            count => format!("{count} places"),
        };
        if total_routes == u64::MAX {
            lines.push(format!(
                "Locations · {places} · Page {} (more routes)",
                page.saturating_add(1)
            ));
        } else {
            let route_label = match total_routes {
                1 => "1 route".to_owned(),
                count => format!("{count} routes"),
            };
            let total_pages = total_routes.div_ceil(page_size).max(1);
            if total_pages > 1 {
                lines.push(format!(
                    "Locations · {places} · {route_label} · Page {} of {total_pages}",
                    page + 1
                ));
            } else {
                lines.push(format!("Locations · {places} · {route_label}"));
            }
        }
        let mut off_page_shown = 0usize;
        let mut off_page_hidden = 0usize;
        for location in &locations {
            if location.route_count == 0 {
                lines.push(format!("   Under {}, in Unfiled", location.parent_title));
                continue;
            }
            if location.routes.is_empty() {
                if off_page_shown < OFF_PAGE_LOCATION_LINES {
                    off_page_shown += 1;
                    lines.push(match location.route_count {
                        1 => format!("   Under {}, route on another page", location.parent_title),
                        u64::MAX => {
                            format!("   Under {}, routes on other pages", location.parent_title)
                        }
                        count => format!(
                            "   Under {}, {count} routes on other pages",
                            location.parent_title
                        ),
                    });
                } else {
                    off_page_hidden += 1;
                }
                continue;
            }
            for route in &location.routes {
                routes.push(route.clone());
                lines.push(format!("{}  {}", routes.len(), route_text(route)));
            }
            let shown = u64::try_from(location.routes.len()).unwrap_or(u64::MAX);
            match location.route_count.saturating_sub(shown) {
                0 => {}
                1 => lines.push(format!(
                    "   …and 1 more way in under {} (another page)",
                    location.parent_title
                )),
                more => lines.push(format!(
                    "   …and {more} more ways in under {} (other pages)",
                    location.parent_title
                )),
            }
        }
        match off_page_hidden {
            0 => {}
            1 => lines.push("   …and 1 more place on another page".into()),
            more => lines.push(format!("   …and {more} more places on other pages")),
        }
        if total_routes == u64::MAX {
            routes.len() == LOCATION_ROUTES
        } else {
            offset.saturating_add(page_size) < total_routes
        }
    };
    Ok(LocationPage {
        lines,
        routes,
        page,
        has_more,
    })
}

fn friendly(error: Box<dyn std::error::Error + Send + Sync>) -> anyhow::Error {
    let text = error.to_string();
    if text.contains("cycle") {
        anyhow::anyhow!("That spot is inside the note itself. Choose another place")
    } else {
        anyhow::Error::msg(text)
    }
}

impl Outline {
    /// Reload the list and check the route to it. A route that a graph
    /// change broke falls back to its closest surviving ancestor.
    pub(super) fn revalidate(&mut self, store: &mut PagedBrain) -> anyhow::Result<Option<String>> {
        let mut chain = self.ancestors.clone();
        chain.push(self.location.clone());
        let route: Vec<PlacementId> = chain.iter().filter_map(|location| location.via).collect();
        let checkable = chain.iter().all(Location::is_outline)
            && !route.is_empty()
            && route.len()
                == chain
                    .iter()
                    .filter(|location| location.parent.is_some())
                    .count();
        if let (true, Some(item)) = (checkable, self.location.parent) {
            // Only validity and the surviving prefix matter here, so the
            // item's other routes are never listed.
            let refresh = brain(store.check_route(&route, item))?;
            if !refresh.valid {
                let keep = refresh.surviving_ancestor.len();
                let mut target = None;
                let mut depth = 0;
                for (index, location) in chain.iter().enumerate() {
                    if location.parent.is_none() {
                        target = Some(index);
                        continue;
                    }
                    if depth < keep {
                        target = Some(index);
                    }
                    depth += 1;
                }
                let location = match target {
                    Some(index) => {
                        self.ancestors.truncate(index);
                        chain.swap_remove(index)
                    }
                    None => {
                        self.ancestors.clear();
                        Location::today(self.date)
                    }
                };
                self.load(store, location)?;
                return Ok(Some(
                    "That place changed elsewhere. Showing the closest page that's still there."
                        .into(),
                ));
            }
        }
        let details = self.details.take();
        let (details_node, details_page, details_has_more) =
            (self.details_node, self.details_page, self.details_has_more);
        let location = self.location.clone();
        self.load(store, location)?;
        self.details = details;
        self.details_node = details_node;
        self.details_page = details_page;
        self.details_has_more = details_has_more;
        Ok(None)
    }

    /// Show one page of a note's details and locations. A page past the end
    /// shows the last page.
    pub(super) fn show_details_page(
        &mut self,
        store: &mut PagedBrain,
        node: NodeId,
        page: u64,
    ) -> anyhow::Result<()> {
        let page = describe_with_locations_page(store, node, page)?;
        self.details = Some(page.lines);
        self.routes = page.routes;
        self.details_node = Some(node);
        self.details_page = page.page;
        self.details_has_more = page.has_more;
        Ok(())
    }

    /// Forget which note and page the details showed.
    pub(super) fn clear_details_page(&mut self) {
        self.details_node = None;
        self.details_page = 0;
        self.details_has_more = false;
    }

    pub(super) fn open_selected(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        if let Some(row) = self.selected() {
            let previous = self.location.clone();
            let mut next = Location::new(Some(row.id), note_title(&row.body).to_owned());
            next.via = self.selected_placement();
            self.load(store, next)?;
            self.ancestors.push(previous);
        }
        Ok(())
    }

    pub(super) fn go_back(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        if let Some(previous) = self.ancestors.last().cloned() {
            self.load(store, previous)?;
            self.ancestors.pop();
        }
        Ok(())
    }

    /// `p` opens Pages and `t` opens Today.
    pub(super) fn open_root(
        &mut self,
        store: &mut PagedBrain,
        code: KeyCode,
    ) -> anyhow::Result<()> {
        let (date, location) = if code == KeyCode::Char('p') {
            (self.date, Location::new(None, "Pages".into()))
        } else {
            let date = Local::now().date_naive();
            brain(store.ensure_today(date))?;
            (date, Location::today(date))
        };
        self.load(store, location)?;
        self.date = date;
        self.ancestors.clear();
        Ok(())
    }

    pub(super) fn open_unfiled(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        let previous = self.location.clone();
        let mut next = Location::new(None, "Unfiled".into());
        next.unfiled = true;
        self.load(store, next)?;
        self.ancestors.push(previous);
        Ok(())
    }

    /// Open the list that holds the last step of a route from `i`, with that
    /// row selected and the route's pages behind it for `←`.
    pub(super) fn open_route(
        &mut self,
        store: &mut PagedBrain,
        route: &[RouteStep],
    ) -> anyhow::Result<Option<String>> {
        let Some(first) = route.first() else {
            return Ok(None);
        };
        let mut chain = Vec::new();
        let mut date = self.date;
        let rest = if let NodeId::Today(day) = first.item {
            date = day;
            chain.push(Location::today(day));
            &route[1..]
        } else {
            chain.push(Location::new(None, "Pages".into()));
            route
        };
        for step in &rest[..rest.len().saturating_sub(1)] {
            let mut location = Location::new(Some(step.item), step.title.clone());
            location.via = Some(step.placement);
            chain.push(location);
        }
        for (location, step) in chain.iter_mut().zip(rest) {
            let Some((offset, selected)) = find_row(store, location.parent, step.placement)? else {
                if let Some(node) = self.details_node {
                    self.show_details_page(store, node, self.details_page)?;
                }
                return Ok(Some(
                    "That placement is no longer there. Locations refreshed.".into(),
                ));
            };
            location.offset = offset;
            location.selected = selected;
        }
        let Some(last) = chain.pop() else {
            return Ok(None);
        };
        self.load(store, last)?;
        self.ancestors = chain;
        self.date = date;
        Ok(None)
    }

    pub(super) fn start_placing(
        &mut self,
        store: &mut PagedBrain,
        input: &str,
    ) -> anyhow::Result<String> {
        let item = if input.trim().is_empty() {
            self.selected()
                .map(|row| row.id)
                .context("Type a title or ID, or select a note first")?
        } else {
            commands::find_note(store, input)?
        };
        anyhow::ensure!(
            matches!(item, NodeId::Note(_)),
            "Choose a note. Today and built-in tags stay where they are"
        );
        let title = brain(store.delete_preview(item))?.title;
        self.details = None;
        self.placing = Some(Placing {
            item,
            title: title.clone(),
        });
        Ok(format!(
            "Choose where {title} goes: open a page, select the note it goes below, then Enter."
        ))
    }

    pub(super) fn placing_key(
        &mut self,
        store: &mut PagedBrain,
        code: KeyCode,
    ) -> anyhow::Result<Option<String>> {
        match code {
            KeyCode::Up => self.step(store, false)?,
            KeyCode::Down => self.step(store, true)?,
            KeyCode::Right => self.open_selected(store)?,
            KeyCode::Left => self.go_back(store)?,
            KeyCode::Char('p' | 't') => self.open_root(store, code)?,
            KeyCode::Enter => return self.place_here(store).map(Some),
            _ => {
                return Ok(Some(
                    "Choose a spot with the arrows, then Enter. Esc cancels.".into(),
                ));
            }
        }
        Ok(None)
    }

    fn place_here(&mut self, store: &mut PagedBrain) -> anyhow::Result<String> {
        let Some(placing) = self.placing.clone() else {
            return Ok(String::new());
        };
        if !self.location.is_outline() {
            return Ok(
                "Open a page or Today to place it there. Search results and Unfiled can't hold a place."
                    .into(),
            );
        }
        let after = self.selected_placement();
        let change = match store.place_existing(placing.item, self.location.parent, after) {
            Ok(change) => change,
            Err(error) => return Ok(format!("{}.", friendly(error))),
        };
        if let Some(undo) = change.undo {
            self.last_change = Some((undo, format!("placing {}", placing.title)));
        }
        self.placing = None;
        let location = self.location.clone();
        self.reload_after_place(store, location)?;
        if let Some(index) = self
            .placements
            .iter()
            .position(|placement| *placement == change.placement)
        {
            self.location.selected = index;
        }
        let count = brain(store.delete_preview(placing.item))?.placements;
        Ok(format!(
            "Placed {} here. It's in {count} places now, and editing one changes them all. Ctrl-Z undoes it.",
            placing.title
        ))
    }

    fn reload_after_place(
        &mut self,
        store: &mut PagedBrain,
        location: Location,
    ) -> anyhow::Result<()> {
        #[cfg(test)]
        if r142_tests::take_fail_reload_after_place() {
            anyhow::bail!("simulated reload failure");
        }
        self.load(store, location)
    }

    /// `Delete`: take the selected row out of this place only.
    pub(super) fn remove_selected(&mut self, store: &mut PagedBrain) -> anyhow::Result<String> {
        let Some(placement) = self.selected_placement() else {
            return Ok(if self.location.unfiled {
                "This note has no place to remove. Shift-Delete deletes it everywhere.".into()
            } else if self.rows.is_empty() {
                String::new()
            } else {
                "Search results have no place here. Open the note where it sits to remove that place."
                    .into()
            });
        };
        let preview = brain(store.removal_preview(placement))?;
        let change = brain(store.remove_placement(placement))?;
        if let Some(undo) = change.undo {
            self.last_change = Some((undo, format!("removing {}", preview.title)));
        }
        let location = self.location.clone();
        self.load(store, location)?;
        let parent = if preview.parent.is_none() {
            "Pages".to_owned()
        } else {
            preview.parent_title
        };
        let title = preview.title;
        Ok(if preview.parent_routes > 1 {
            format!(
                "Removed {title} from {parent}. {parent} appears in {} places, so the row is gone from each. Ctrl-Z undoes it.",
                preview.parent_routes
            )
        } else if preview.other_locations == 0 {
            format!(
                "Removed {title} from {parent}. It has no other place, so it's in Unfiled now. Ctrl-Z undoes it."
            )
        } else if preview.other_locations == 1 {
            format!("Removed {title} from {parent}. It's still in 1 other place. Ctrl-Z undoes it.")
        } else {
            format!(
                "Removed {title} from {parent}. It's still in {} other places. Ctrl-Z undoes it.",
                preview.other_locations
            )
        })
    }

    /// `Shift-Delete`: open **Delete item everywhere…** for the selected note.
    pub(super) fn confirm_delete(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        let Some(row) = self.selected() else {
            return Ok(());
        };
        anyhow::ensure!(
            matches!(row.id, NodeId::Note(_)),
            "Today and built-in tags can't be deleted"
        );
        let preview = brain(store.delete_preview(row.id))?;
        self.details = None;
        self.confirm = Some(Confirm { preview });
        Ok(())
    }

    pub(super) fn undo_change(&mut self, store: &mut PagedBrain) -> anyhow::Result<String> {
        let Some((target, what)) = self.last_change.take() else {
            return Ok("Nothing to undo in the list.".into());
        };
        if let Err(error) = store.undo_change(target) {
            self.last_change = Some((target, what));
            return Err(anyhow::Error::msg(error));
        }
        let notice = self.revalidate(store)?;
        Ok(notice.unwrap_or_else(|| format!("Undid {what}.")))
    }

    /// Tab, Shift-Tab and Shift-↑/↓ move the selected placement.
    pub(super) fn move_selection(
        &mut self,
        store: &mut PagedBrain,
        code: KeyCode,
    ) -> anyhow::Result<Option<String>> {
        let Some(row) = self.selected() else {
            return Ok(None);
        };
        let (node, title) = (row.id, note_title(&row.body).to_owned());
        let Some(placement) = self.selected_placement() else {
            anyhow::bail!("Open the note's page to change its place");
        };
        let parent = self.location.parent;
        let current = self
            .location
            .offset
            .saturating_add(u32::try_from(self.location.selected).unwrap_or(u32::MAX));
        let sibling = |store: &mut PagedBrain, at: u32| {
            brain(store.outline_children(parent, at, 1)).map(|page| page.into_iter().next())
        };
        // (placement that moves, new parent, sibling it goes after, the
        // page to show when the parent changes)
        let (moving, target, after, above) = match code {
            KeyCode::Tab if current > 0 => {
                let Some(previous) = sibling(store, current - 1)? else {
                    return Ok(None);
                };
                let after = last_child(store, previous.row.id)?;
                (placement, Some(previous.row.id), after, None)
            }
            KeyCode::BackTab => {
                let (Some(_), Some(via)) = (parent, self.location.via) else {
                    return Ok(None);
                };
                let Some(above) = self.ancestors.last().cloned() else {
                    return Ok(None);
                };
                if !above.is_outline() {
                    return Ok(None);
                }
                (placement, above.parent, Some(via), Some(above))
            }
            KeyCode::Up if current > 0 => {
                // The row above moves below this one, as it always has.
                let Some(previous) = sibling(store, current - 1)? else {
                    return Ok(None);
                };
                (previous.placement, parent, Some(placement), None)
            }
            KeyCode::Down => {
                let Some(following) = sibling(store, current + 1)? else {
                    return Ok(None);
                };
                (placement, parent, Some(following.placement), None)
            }
            _ => return Ok(None),
        };
        let shared = if store.graph_active() && parent.is_some() {
            store
                .removal_preview(placement)
                .ok()
                .map(|preview| preview.parent_routes)
                .filter(|routes| *routes > 1)
        } else {
            None
        };
        let change = store
            .move_placement(moving, target, after)
            .map_err(friendly)?;
        // A library still on v1 returns its v1 move, which Ctrl-Z takes
        // back the same way.
        if let Some(undo) = change.undo {
            self.last_change = Some((undo, format!("moving {title}")));
        }
        let changing_parent = above.is_some();
        let mut location = above.unwrap_or_else(|| self.location.clone());
        if code == KeyCode::Up && current < location.offset + 1 {
            location.offset = location.offset.saturating_sub(u32::from(PAGE_SIZE));
        } else if code == KeyCode::Down && self.location.selected + 1 == usize::from(PAGE_SIZE) {
            location.offset += u32::from(PAGE_SIZE);
        }
        self.load(store, location)?;
        if changing_parent {
            self.ancestors.pop();
        }
        if let Some(index) = self
            .placements
            .iter()
            .position(|at| *at == Some(placement))
            .or_else(|| self.rows.iter().position(|row| row.id == node))
        {
            self.location.selected = index;
        }
        Ok(shared.map(|routes| {
            format!("This list appears in {routes} places, so the change shows in each of them.")
        }))
    }

    pub(super) fn new_child(&mut self) -> anyhow::Result<()> {
        let row = self.selected().context("Select a note first")?;
        let mut draft = Draft::blank(Editor::from_text(""));
        draft.parent = Some(row.id);
        draft.append = true;
        draft.label = Some(note_title(&row.body).to_owned());
        self.details = None;
        self.draft = Some(draft);
        Ok(())
    }
}

impl CommonplaceDesk {
    /// Keys in **Delete item everywhere…**. Modal focus stays here. Only a
    /// plain Enter or `y` deletes: with Ctrl, Alt or Super held they do
    /// nothing, so a chord never confirms by accident.
    pub(super) fn confirm_key(&mut self, key: KeyEvent) -> anyhow::Result<Option<String>> {
        self.reopen_failed_store();
        if self.store.is_none() && self.outline.is_some() {
            self.open_store()?;
        }
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return Ok(None);
        };
        let plain = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        match key.code {
            KeyCode::Esc | KeyCode::Char('n') => {
                outline.confirm = None;
                Ok(Some("Nothing was deleted.".into()))
            }
            KeyCode::Enter | KeyCode::Char('y') if plain => {
                let Some(confirm) = outline.confirm.take() else {
                    return Ok(None);
                };
                let preview = confirm.preview;
                let change = brain(store.delete_everywhere(preview.item))?;
                if let Some(undo) = change.undo {
                    outline.last_change = Some((undo, format!("deleting {}", preview.title)));
                }
                let moved = outline.revalidate(store)?;
                Ok(Some(match moved {
                    Some(notice) => format!("Deleted {} everywhere. {notice}", preview.title),
                    None => format!("Deleted {} everywhere. Ctrl-Z undoes it.", preview.title),
                }))
            }
            _ => Ok(None),
        }
    }
}

impl App {
    /// The Outline's own rows show in the menu and Find anything while the
    /// Outline has the keyboard.
    pub(crate) fn outline_actions_available(&self) -> bool {
        self.desk_view == DeskView::Outline
            || (self.desk_view == DeskView::Write && self.commonplace.active_side)
    }

    pub(crate) fn outline_is_placing(&self) -> bool {
        self.commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.placing.is_some())
    }

    pub(crate) fn run_outline_action(&mut self, action: OutlineAction) {
        if !self.outline_actions_available() {
            self.msg = "Open Outline first (Super+3 or the O tile).".into();
            return;
        }
        let desk = &mut self.commonplace;
        let Some(outline) = desk.outline.as_mut() else {
            self.msg = "Open Outline first (Super+3 or the O tile).".into();
            return;
        };
        if outline.draft.is_some()
            || outline.card_draft.is_some()
            || outline.prompt.is_some()
            || outline.confirm.is_some()
            || outline.panel.is_some()
            || outline.has_source_edit()
        {
            self.msg = "Save or cancel what's open first.".into();
            return;
        }
        if outline.placing.is_some()
            && matches!(
                action,
                OutlineAction::Locations
                    | OutlineAction::RemovePlacement
                    | OutlineAction::DeleteEverywhere
            )
        {
            self.msg = "Finish or cancel placing first.".into();
            return;
        }
        let result = match action {
            OutlineAction::PlaceExisting => {
                outline.placing = None;
                outline.details = None;
                outline.prompt = Some(Prompt {
                    command: commands::Command::Place,
                    editor: Editor::from_text(""),
                });
                Ok(())
            }
            OutlineAction::NewChild => outline.new_child(),
            OutlineAction::MakeCard => {
                outline.placing = None;
                outline.details = None;
                super::cards::CardDraftBox::from_outline(outline).map(|draft| {
                    outline.card_draft = Some(draft);
                })
            }
            OutlineAction::Locations => {
                outline.details = None;
                desk.browse(KeyCode::Char('i'), false)
            }
            OutlineAction::RemovePlacement => desk.browse(KeyCode::Delete, false),
            OutlineAction::DeleteEverywhere => desk.browse(KeyCode::Delete, true),
            OutlineAction::Unfiled => match desk.store.as_mut() {
                Some(store) => outline.open_unfiled(store),
                None => Ok(()),
            },
        };
        match result {
            Ok(()) => {
                if let Some(notice) = self.commonplace.notice.take() {
                    self.msg = notice;
                } else {
                    self.msg.clear();
                }
            }
            Err(error) => self.msg = format!("Could not open Outline notes · {error}"),
        }
    }
}

#[cfg(test)]
impl App {
    /// The Outline's store, for tests that change the graph the way another
    /// pane would while a draft or a route is open.
    pub(crate) fn outline_store_for_test(&mut self) -> Option<&mut PagedBrain> {
        self.commonplace.store.as_mut()
    }

    /// As after a write that failed.
    pub(crate) fn outline_store_is_gone_for_test(&mut self) {
        self.commonplace.store = None;
    }

    pub(crate) fn details_cant_be_read_for_test(&mut self, cant: bool) {
        super::inspector::CANT_READ.set(cant);
    }
}

#[cfg(test)]
mod r142_tests {
    use super::*;
    use crate::app::outline::connections::ConnectionAction;
    use grimoire_brain::model::Place;

    #[test]
    fn rc36_cr252_005_run_outline_action_blocked_while_panel_is_open() {
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::new(project).unwrap();
        app.commonplace
            .set_paths(dir.path().join("Commonplace"), dir.path().join("cache"));
        app.switch_desk_view(DeskView::Outline);
        let date = chrono::Local::now().date_naive();
        let today = NodeId::Today(date);
        {
            let store = app.commonplace.store.as_mut().unwrap();
            store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "Alpha note",
                )
                .unwrap();
        }
        app.commonplace.open_today(date).unwrap();
        app.run_connection_action(ConnectionAction::Connections);
        assert!(app.commonplace.outline.as_ref().unwrap().panel.is_some());

        app.run_outline_action(OutlineAction::MakeCard);
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .card_draft
                .is_none(),
            "run_outline_action must not open card_draft while Connections panel is open"
        );
        assert!(
            app.msg.contains("Save or cancel"),
            "expected busy-guard message, got: {}",
            app.msg
        );
    }

    #[test]
    fn rc36_cr250_080_open_route_rejects_removed_placement_and_refreshes_locations() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut store =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let today = store.ensure_today(date).unwrap();
        let alpha = store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Alpha",
            )
            .unwrap();
        let beta = store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Beta",
            )
            .unwrap();
        let placed = store.place_existing(alpha, Some(beta), None).unwrap();

        let mut outline = Outline::open(&mut store, date, Location::today(date), None).unwrap();
        outline.show_details_page(&mut store, alpha, 0).unwrap();
        let beta_route = outline
            .routes
            .iter()
            .find(|r| r.iter().any(|step| step.item == beta))
            .cloned()
            .expect("expected route through Beta");

        // Remove the placement under Beta before trying to open the stale route.
        store
            .remove_placement(placed.placement.expect("placement"))
            .unwrap();

        let notice = outline.open_route(&mut store, &beta_route).unwrap();
        assert!(
            notice.is_some(),
            "open_route must explain when the target placement is gone"
        );
        assert_eq!(
            outline.location.parent,
            Some(today),
            "open_route must not navigate into a stale route"
        );
        assert!(
            outline
                .routes
                .iter()
                .all(|r| r.iter().all(|step| step.item != beta)),
            "open_route must refresh the open locations list"
        );
    }

    std::thread_local! {
        static FAIL_RELOAD_AFTER_PLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(super) fn take_fail_reload_after_place() -> bool {
        FAIL_RELOAD_AFTER_PLACE.with(|flag| flag.replace(false))
    }

    #[test]
    fn rc36_cr250_081_place_here_records_undo_even_if_reload_fails() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut store =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .unwrap();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let today = store.ensure_today(date).unwrap();
        let alpha = store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Alpha",
            )
            .unwrap();
        let beta = store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Beta",
            )
            .unwrap();

        let mut outline = Outline::open(&mut store, date, Location::today(date), None).unwrap();
        outline.placing = Some(Placing {
            item: alpha,
            title: "Alpha".into(),
        });
        outline.location = Location::new(Some(beta), "Beta".into());

        FAIL_RELOAD_AFTER_PLACE.with(|flag| flag.set(true));
        let result = outline.place_here(&mut store);
        assert!(result.is_err(), "expected simulated reload error");
        assert!(
            outline.last_change.is_some(),
            "place_here must record undo handle as soon as store.place_existing commits, before reload"
        );
    }
}
