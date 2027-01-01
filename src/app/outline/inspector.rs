//! The details beside the list: what the chosen note is, what it links to, what
//! links to it and where else it sits. The list stays where it is, and the pane
//! follows the row that's chosen. On a window too narrow for both, `i` shows
//! the details in place of the list, as it always did.

use super::commands::{describe, label};
use super::connections::connection_words;
use super::*;
use grimoire_brain::bounded_store::{Direction, RouteStep};
use ratatui::style::Modifier;
use ratatui::text::Span;
use ratatui::widgets::BorderType;
use std::time::{Duration, Instant};

/// The list keeps at least this much of the window.
const LIST: u16 = 60;
/// The pane, with its border.
const NARROWEST: u16 = 44;
const WIDEST: u16 = 66;
/// The numbers' column, and the one with what a row is.
const NUMBER: usize = 2;
const LABEL: usize = 13;
/// The ways to a note that are listed. *Item locations* has them all.
const PLACES: usize = 18;
/// How often another window's changes are looked for.
const LOOK: Duration = Duration::from_secs(1);

#[cfg(test)]
thread_local! {
    pub(super) static CANT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What a row opens.
#[derive(Clone)]
enum Opens {
    Note(NodeId, String),
    Place(Vec<RouteStep>),
}

enum Row {
    Heading(String),
    /// What it is, and what it says.
    Pair(String, String, Option<Opens>),
    Words(String),
}

/// Which note the pane is about, and in which place.
type About = (NodeId, Option<PlacementId>);

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) open: bool,
    /// There's room for it, as the window was drawn last.
    pub(super) room: bool,
    area: Rect,
    about: Option<About>,
    version: Option<String>,
    looked: Option<Instant>,
    stale: bool,
    rows: Vec<Row>,
    scroll: usize,
    /// The last line that can be the first one.
    last: usize,
    /// The rows that open something, by the lines they're drawn on.
    hits: Vec<(Rect, usize)>,
    /// The rows `1` to `9` open.
    numbered: Vec<usize>,
    /// The first line in view with something to open and no number left for it.
    next: Option<usize>,
}

impl Inspector {
    pub(super) fn shown(&self) -> bool {
        self.open && self.room
    }

    /// Something was done that the pane may have to show.
    pub(super) fn look_again(&mut self) {
        self.stale = true;
    }

    /// The window less the pane, and the pane.
    pub(super) fn split(&mut self, area: Rect, side: bool) -> (Rect, Option<Rect>) {
        self.room = !side && area.width >= LIST + NARROWEST;
        if !self.shown() {
            return (area, None);
        }
        let wide = (area.width * 3 / 8)
            .clamp(NARROWEST, WIDEST)
            .min(area.width - LIST);
        let [list, pane] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(wide)]).areas(area);
        (list, Some(pane))
    }

    /// Read what there is to say about `now`, if that isn't what's here.
    fn read(&mut self, store: &mut PagedBrain, now: Option<About>) {
        let new = self.about != now;
        if !new && !self.stale {
            if self.looked.is_some_and(|at| at.elapsed() < LOOK) {
                return;
            }
            self.looked = Some(Instant::now());
            if self.version == store.version_id() {
                return;
            }
        }
        if new {
            self.scroll = 0;
        }
        self.about = now;
        self.stale = false;
        self.looked = Some(Instant::now());
        self.version = store.version_id();
        self.rows = match now.map(|now| tell(store, now)) {
            None => Vec::new(),
            Some(Ok(rows)) => rows,
            Some(Err(error)) => {
                // It's tried again, also when nothing changes until then.
                self.version = None;
                vec![Row::Words(format!("Couldn't read the details: {error}"))]
            }
        };
    }

    fn scroll_by(&mut self, down: bool, lines: usize) {
        self.scroll = if down {
            (self.scroll + lines).min(self.last)
        } else {
            self.scroll.saturating_sub(lines)
        };
    }

    fn opens(&self, row: usize) -> Option<Opens> {
        match self.rows.get(row) {
            Some(Row::Pair(_, _, opens)) => opens.clone(),
            _ => None,
        }
    }

    fn draw(&mut self, f: &mut Frame, pane: Rect, title: &str, theme: &Theme) {
        self.area = pane;
        self.hits.clear();
        self.numbered.clear();
        let accent = Style::default().fg(theme.accent);
        let dim = Style::default().fg(theme.dim);
        let text = Style::default().fg(theme.text);
        let room = usize::from(pane.width.saturating_sub(6));
        let frame = Block::bordered()
            .border_type(BorderType::Plain)
            .border_style(Style::default().fg(theme.border))
            .title(Line::styled(
                format!(" {} ", crate::ui::truncate(title, room)),
                accent.add_modifier(Modifier::BOLD),
            ))
            .padding(ratatui::widgets::Padding::horizontal(1));
        let inner = frame.inner(pane);
        f.render_widget(frame, pane);
        if self.about.is_none() {
            let words = "Choose a note to see its details.";
            f.render_widget(Line::styled(words, dim), inner);
            return;
        }
        let wide = usize::from(inner.width);
        let high = usize::from(inner.height);
        // Each line, and the row it is the first line of.
        let mut lines: Vec<(Option<usize>, usize, Line<'static>)> = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            match row {
                Row::Heading(words) => {
                    if !lines.is_empty() {
                        lines.push((None, at, Line::default()));
                    }
                    let bold = dim.add_modifier(Modifier::BOLD);
                    lines.push((None, at, Line::styled(words.clone(), bold)));
                    let rule = "─".repeat(wide);
                    let rule = Line::styled(rule, Style::default().fg(theme.border));
                    lines.push((None, at, rule));
                }
                Row::Words(words) => {
                    for part in crate::ui::wrap_words(words, wide) {
                        lines.push((None, at, Line::styled(part, dim)));
                    }
                }
                Row::Pair(what, says, opens) => {
                    let style = if opens.is_some() { accent } else { text };
                    let room = wide.saturating_sub(NUMBER + LABEL).max(1);
                    let what = crate::ui::truncate(what, LABEL - 1);
                    let pad = LABEL - crate::text::width(&what);
                    let parts = crate::ui::wrap_words(says, room);
                    let parts = if parts.is_empty() {
                        vec![String::new()]
                    } else {
                        parts
                    };
                    for (n, part) in parts.into_iter().enumerate() {
                        let before = if n == 0 {
                            format!("{}{what}{}", " ".repeat(NUMBER), " ".repeat(pad))
                        } else {
                            " ".repeat(NUMBER + LABEL)
                        };
                        let line = vec![Span::styled(before, dim), Span::styled(part, style)];
                        lines.push(((n == 0).then_some(at), at, Line::from(line)));
                    }
                }
            }
        }
        // The lines where something to open begins. There are nine numbers, so
        // the last nine of them have to have a page of their own.
        let starts: Vec<usize> = (lines.iter().enumerate())
            .filter(|(_, (first, row, _))| first.is_some() && self.opens(*row).is_some())
            .map(|(n, _)| n)
            .collect();
        self.last = lines.len().saturating_sub(high);
        if starts.len() > 9 {
            self.last = self.last.max(starts[starts.len() - 9]);
        }
        self.scroll = self.scroll.min(self.last);
        let seen = self.scroll..self.scroll + high;
        self.next = starts.into_iter().filter(|n| seen.contains(n)).nth(9);
        for (n, (first, row, line)) in lines.iter().skip(self.scroll).take(high).enumerate() {
            let here = Rect::new(inner.x, inner.y + to_u16(n), inner.width, 1);
            f.render_widget(line.clone(), here);
            if self.opens(*row).is_none() {
                continue;
            }
            self.hits.push((here, *row));
            if first.is_some() && self.numbered.len() < 9 {
                self.numbered.push(*row);
                let number = self.numbered.len().to_string();
                let cell = Rect { width: 1, ..here };
                f.render_widget(Line::styled(number, dim), cell);
            }
        }
        if self.scroll < self.last {
            let more = Line::styled(" Page Down for more ", dim).right_aligned();
            let foot = Rect::new(pane.x + 1, pane.bottom() - 1, pane.width - 2, 1);
            f.render_widget(more, foot);
        }
    }
}

/// Everything about a note, a section at a time.
fn tell(store: &mut PagedBrain, (node, here): About) -> anyhow::Result<Vec<Row>> {
    #[cfg(test)]
    anyhow::ensure!(!CANT_READ.get(), "the disk is busy");
    let mut rows = Vec::new();
    let schema = store.item_schema(node).map_err(anyhow::Error::msg)?;
    let mut fields = Vec::new();
    if !schema.types.is_empty() {
        fields.push(("Type".to_owned(), schema.types.join(", ")));
    }
    for field in &schema.fields {
        // A hidden one shows once it has something in it.
        if !field.shown && field.values.is_empty() && !field.incomplete {
            continue;
        }
        let mut says = field.values.join(" · ");
        if field.incomplete {
            says = "needed".to_owned();
        }
        for problem in &field.problems {
            says.push_str(&format!(" ({problem})"));
        }
        fields.push((field.name.clone(), says));
    }
    // The details in place of the list have the source and the tags' own fields too.
    let (mut source, mut tags) = (Vec::new(), Vec::new());
    for line in describe(store, node)? {
        if let Some(tag) = line.strip_prefix('#') {
            tags.push(format!("#{tag}"));
        } else if line.starts_with(['→', '←']) || line.starts_with("Note ID") {
            continue;
        } else if let Some((what, says)) = line.split_once("  ") {
            let says = says.trim().to_owned();
            match what.trim() {
                "Source" | "Quote" => source.push((what.trim().to_owned(), says)),
                "Source status" => source.push(("Status".into(), says)),
                "Unresolved source" => source.push(("Unresolved".into(), says)),
                "Retained field" => fields.push(("Older value".into(), says)),
                name if fields.iter().any(|(known, _)| known == name) => {}
                name => fields.push((name.to_owned(), says)),
            }
        } else if let Some((what, says)) = line.split_once(" · ") {
            fields.push((what.to_owned(), says.to_owned()));
        }
    }
    for (heading, pairs) in [("SOURCE", source), ("NOTE", fields)] {
        if !pairs.is_empty() {
            rows.push(Row::Heading(heading.into()));
            rows.extend(pairs.into_iter().map(|(a, b)| Row::Pair(a, b, None)));
        }
    }
    if !tags.is_empty() {
        rows.push(Row::Heading("TAGS".into()));
        rows.push(Row::Words(tags.join("  ")));
    }
    for (heading, way) in [
        ("LINKS", Direction::Outgoing),
        ("BACKLINKS", Direction::Incoming),
    ] {
        let found = store.connections(node, way).map_err(anyhow::Error::msg)?;
        if found.is_empty() {
            continue;
        }
        rows.push(Row::Heading(format!("{heading}  {}", found.len())));
        for link in found {
            let opens = link
                .unavailable
                .is_none()
                .then(|| Opens::Note(link.other, link.other_title.clone()));
            rows.push(Row::Pair(link.kind.clone(), connection_words(&link), opens));
        }
    }
    let places = store
        .locations_page(node, PLACES)
        .map_err(anyhow::Error::msg)?;
    if places.is_empty() {
        rows.push(Row::Heading("PLACES".into()));
        rows.push(Row::Words(
            "None yet. Edit › Place existing item… gives it one.".into(),
        ));
        return Ok(rows);
    }
    let mut also = Vec::new();
    let mut left_out = 0u64;
    for place in places {
        if Some(place.placement) == here {
            continue;
        }
        let listed = place.routes.len() as u64;
        left_out = left_out.saturating_add(place.route_count.saturating_sub(listed));
        if place.route_count == 0 {
            let says = format!("{}, which is unfiled", place.parent_title);
            also.push(Row::Pair("under".into(), says, None));
        }
        for route in place.routes {
            // Its own title is on the pane already.
            let above = &route[..route.len().saturating_sub(1)];
            let mut says: Vec<&str> = above.iter().map(|step| step.title.as_str()).collect();
            if says.is_empty() {
                says.push("Pages");
            }
            also.push(Row::Pair(
                "under".into(),
                says.join(" › "),
                Some(Opens::Place(route)),
            ));
        }
    }
    if !also.is_empty() || left_out > 0 {
        rows.push(Row::Heading("ALSO IN".into()));
        rows.append(&mut also);
        if left_out > 0 {
            // Past counting, there is no number to give.
            let more = match left_out {
                0..=9_999 => format!("{left_out} more"),
                _ => "Many more".to_owned(),
            };
            rows.push(Row::Words(format!("{more} in Edit › Item locations.")));
        }
        if here.is_some() {
            rows.push(Row::Words(
                "Delete takes it out of this place only. Shift-Delete deletes it everywhere."
                    .into(),
            ));
        }
    }
    Ok(rows)
}

impl Outline {
    /// Draw the pane beside the list, about the row that's chosen.
    pub(super) fn draw_inspector(
        &mut self,
        f: &mut Frame,
        store: Option<&mut PagedBrain>,
        pane: Rect,
        theme: &Theme,
    ) {
        let now = self.selected().map(|row| row.id);
        let now = now.map(|node| (node, self.selected_placement()));
        let mut title = self
            .selected()
            .map(|row| super::shown_title(&row.body))
            .unwrap_or_default();
        if let Some(store) = store {
            self.inspector.read(store, now);
            if let Some((node @ (NodeId::Today(_) | NodeId::Builtin(_)), _)) = now
                && let Ok(name) = label(store, node)
            {
                title = name;
            }
        } else if self.inspector.about != now {
            // What's there is another note's.
            self.inspector.about = now;
            self.inspector.stale = true;
            let words = "The details can't be read just now.".into();
            self.inspector.rows = vec![Row::Words(words)];
        }
        self.inspector.draw(f, pane, &title, theme);
    }
}

impl CommonplaceDesk {
    /// `i` opens and closes the pane, `1` to `9` open what it lists, and the
    /// page keys move it. False: the key isn't for the pane.
    pub(super) fn inspector_key(&mut self, code: KeyCode) -> anyhow::Result<bool> {
        let Some(outline) = &mut self.outline else {
            return Ok(false);
        };
        let pane = &mut outline.inspector;
        if outline.details.is_some() || outline.placing.is_some() {
            return Ok(false);
        }
        match code {
            KeyCode::Char('i') if pane.room => pane.open = !pane.open,
            _ if !pane.shown() => return Ok(false),
            KeyCode::Esc => pane.open = false,
            KeyCode::PageUp | KeyCode::PageDown => {
                let down = code == KeyCode::PageDown;
                let page = usize::from(pane.area.height.saturating_sub(4)).max(1);
                let next = pane.next.filter(|_| down).map(|n| n - pane.scroll);
                pane.scroll_by(down, next.map_or(page, |n| n.min(page)));
            }
            KeyCode::Char(digit @ '1'..='9') => {
                let at = digit as usize - '1' as usize;
                if let Some(row) = pane.numbered.get(at).copied() {
                    self.open_from_inspector(row)?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn open_from_inspector(&mut self, row: usize) -> anyhow::Result<()> {
        self.reopen_failed_store();
        if self.store.is_none() {
            self.open_store()?;
        }
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return Ok(());
        };
        match outline.inspector.opens(row) {
            Some(Opens::Note(note, title)) => outline.open_item(store, note, &title)?,
            Some(Opens::Place(route)) => self.notice = outline.open_route(store, &route)?,
            None => {}
        }
        outline.inspector.look_again();
        Ok(())
    }

    /// A click on the pane. False: it was somewhere else.
    pub(super) fn inspector_click(&mut self, x: u16, y: u16) -> bool {
        let Some(outline) = &self.outline else {
            return false;
        };
        let pane = &outline.inspector;
        if !pane.shown() || !crate::app::hit(pane.area, x, y) {
            return false;
        }
        let busy = outline.draft.is_some()
            || outline.card_draft.is_some()
            || outline.prompt.is_some()
            || outline.confirm.is_some()
            || outline.panel.is_some()
            || outline.placing.is_some()
            || outline.has_source_edit();
        let on = pane.hits.iter().find(|(r, _)| crate::app::hit(*r, x, y));
        if let Some(row) = on.map(|(_, row)| *row).filter(|_| !busy)
            && let Err(error) = self.open_from_inspector(row)
        {
            self.notice = Some(format!("Could not open it · {error}"));
        }
        true
    }

    /// The wheel over the pane. False: the pointer was somewhere else.
    pub(in crate::app) fn inspector_wheel(&mut self, x: u16, y: u16, down: bool) -> bool {
        let Some(outline) = &mut self.outline else {
            return false;
        };
        let pane = &mut outline.inspector;
        let over = pane.shown() && crate::app::hit(pane.area, x, y);
        if over {
            pane.scroll_by(down, 3);
        }
        over
    }
}
