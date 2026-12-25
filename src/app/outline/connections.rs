//! Connections, types and fields, conflicts and queries in the terminal
//! Outline (Brain session 11).
//!
//! Each of these opens a panel over the Outline's list. A panel has its own
//! rows, keys and, where it asks for something, a one-line box. `Esc` backs
//! out one step at a time and leaves the Outline as it was.

use grimoire_brain::bounded_store::{
    ConnectionChange, Direction, OutlineConnection, PagedBrain, RelationshipDetails, edge_id_text,
};
use grimoire_brain::graph::edges::{EdgeId, UnavailableEndpoint};
use grimoire_brain::model::NodeId;
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use super::query_editor::QueryEditor;
use super::schema::{SchemaView, field_kind};
use super::{App, CommonplaceDesk, DeskView, Location, Outline, commands, draw_draft, note_title};
use crate::theme::Theme;

/// The Outline's connection, schema and query rows in the menu and in Find
/// anything (Ctrl-K).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionAction {
    Connections,
    AddRelationship,
    AddType,
    TypesAndFields,
    IncompleteItems,
    Conflicts,
    EditQuery,
    ShowPlacements,
}

impl ConnectionAction {
    pub const ALL: [Self; 8] = [
        Self::Connections,
        Self::AddRelationship,
        Self::AddType,
        Self::TypesAndFields,
        Self::IncompleteItems,
        Self::Conflicts,
        Self::EditQuery,
        Self::ShowPlacements,
    ];

    /// The rows the Edit menu has room for. The rest are in Ctrl-K.
    pub const IN_MENU: [Self; 1] = [Self::Connections];

    pub fn label(self) -> &'static str {
        match self {
            Self::Connections => "Connections",
            Self::AddRelationship => "Add relationship…",
            Self::AddType => "Add type…",
            Self::TypesAndFields => "Types and fields",
            Self::IncompleteItems => "Incomplete items",
            Self::Conflicts => "Conflicts",
            Self::EditQuery => "Edit query…",
            Self::ShowPlacements => "Show placements",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Connections => "c",
            _ => "",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Connections => {
                "Lists the selected note's links and relationships, both ways. Enter opens the other note."
            }
            Self::AddRelationship => {
                "Records how the selected note relates to another, like supports or cites, with a note on why."
            }
            Self::AddType => {
                "Gives the selected note a type, like Interview. A note can have several."
            }
            Self::TypesAndFields => {
                "Shows the selected note's types and fields, and lets you fill a value in."
            }
            Self::IncompleteItems => {
                "Lists notes still missing a value their type calls essential."
            }
            Self::Conflicts => {
                "Shows values two devices changed at once, so you can choose which to keep."
            }
            Self::EditQuery => {
                "Opens a box for a query that joins fields and relationships. Esc stops a long one."
            }
            Self::ShowPlacements => "Shows where a query result sits in the outline.",
        }
    }
}

/// A panel open over the Outline's list.
pub(super) struct Panel {
    pub(super) title: String,
    pub(super) view: View,
    pub(super) selected: usize,
    pub(super) scroll: usize,
    /// A one-line box the panel is asking with.
    pub(super) ask: Option<Ask>,
    /// The panel to go back to on `Esc`.
    pub(super) back: Option<Box<Panel>>,
}

pub(super) enum View {
    Connections {
        item: NodeId,
        rows: Vec<OutlineConnection>,
    },
    /// Lines to read; `has_routes` when 1-9 open the locations listed.
    Text {
        lines: Vec<String>,
        has_routes: bool,
    },
    Schema(SchemaView),
    Query(Box<QueryEditor>),
}

pub(super) struct Ask {
    pub(super) purpose: Purpose,
    pub(super) editor: Editor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    Relationship(NodeId),
    Type(NodeId),
    Field(NodeId),
    Value(NodeId, grimoire_brain::model::FieldId),
    Permitted(grimoire_brain::model::FieldId),
}

impl Purpose {
    fn hint(self) -> &'static str {
        match self {
            Self::Relationship(_) => {
                "supports > note title (this note supports it) · supports < title (it supports this) · | why"
            }
            Self::Type(_) => "Type name, like Interview · a new name makes a new type page",
            Self::Field(_) => {
                "Type / field = kind · kinds: text, number, date, url · end with ! for essential"
            }
            Self::Value(_, _) => "The value · leave it empty to clear it",
            Self::Permitted(_) => "Permitted values, separated by commas · empty allows any",
        }
    }
}

/// What the last change made in the Connections panel was, for Ctrl-Z.
#[derive(Clone, Copy, Debug)]
pub(super) enum LastConnection {
    Graph(ConnectionChange),
    /// An old link taken away the old way; Ctrl-Z links it again.
    OldLink {
        from: NodeId,
        to: NodeId,
    },
}

impl Panel {
    pub(super) fn new(title: impl Into<String>, view: View) -> Self {
        Self {
            title: title.into(),
            view,
            selected: 0,
            scroll: 0,
            ask: None,
            back: None,
        }
    }

    fn rows(&self) -> usize {
        match &self.view {
            View::Connections { rows, .. } => rows.len(),
            View::Text { lines, .. } => lines.len(),
            View::Schema(schema) => schema.rows(),
            View::Query(query) => query.rows(),
        }
    }

    pub(super) fn ask(&mut self, purpose: Purpose, text: &str) {
        let mut editor = Editor::from_text(text);
        editor.scene_end();
        self.ask = Some(Ask { purpose, editor });
    }

    /// `Ctrl-Z` inside the panel's box undoes typing there.
    pub(super) fn editor(&mut self) -> Option<&mut Editor> {
        if let Some(ask) = &mut self.ask {
            return Some(&mut ask.editor);
        }
        match &mut self.view {
            View::Query(query) if query.editing && !query.is_running() => Some(&mut query.editor),
            _ => None,
        }
    }

    pub(super) fn has_editor(&self) -> bool {
        self.ask.is_some()
            || matches!(&self.view, View::Query(query) if query.editing && !query.is_running())
    }
}

/// Connections of `item`, incoming first, as panel rows.
pub(super) fn connections_panel(
    store: &mut PagedBrain,
    item: NodeId,
    title: &str,
) -> anyhow::Result<Panel> {
    let mut rows = store
        .connections(item, Direction::Incoming)
        .map_err(anyhow::Error::msg)?;
    rows.extend(
        store
            .connections(item, Direction::Outgoing)
            .map_err(anyhow::Error::msg)?,
    );
    Ok(Panel::new(
        format!("Connections · {title}"),
        View::Connections { item, rows },
    ))
}

fn connection_line(row: &OutlineConnection) -> String {
    let arrow = match row.direction {
        Direction::Incoming => "←",
        Direction::Outgoing => "→",
    };
    format!("{arrow} {} {}", row.kind, connection_words(row))
}

/// The other end of a connection, with what there is to say about it.
pub(super) fn connection_words(row: &OutlineConnection) -> String {
    let mut line = row.other_title.clone();
    match row.unavailable {
        Some(UnavailableEndpoint::Deleted) => line.push_str(" · deleted"),
        Some(UnavailableEndpoint::Pending) => line.push_str(" · waiting to arrive"),
        Some(UnavailableEndpoint::Missing) => {
            line.push_str(&format!(" · missing {}", row.other.external_id()));
        }
        None => {}
    }
    if row.conflicted {
        line.push_str(" · two versions");
    }
    if let Some(details) = &row.details {
        line.push_str(&format!(" · {details}"));
    }
    line
}

/// What `i` shows for one connection.
pub(super) fn details_lines(details: &RelationshipDetails) -> Vec<String> {
    let mut lines = vec![
        format!(
            "{} {} {}",
            details.from.title, details.kind, details.to.title
        ),
        format!("Connection {}", edge_id_text(details.edge)),
        String::new(),
    ];
    for (label, end) in [("From", &details.from), ("To", &details.to)] {
        lines.push(format!(
            "{label}: {} ({})",
            end.title,
            end.item.external_id()
        ));
        if let Some(recovery) = &end.recovery {
            lines.push(format!("  {recovery}"));
        }
    }
    if let Some(why) = &details.details {
        lines.push(format!("Why: {why}"));
    }
    if !details.live {
        lines.push("This connection was removed. Ctrl-Z in Connections brings it back.".into());
    }
    if !details.alternatives.is_empty() {
        lines.push(String::new());
        lines.push("Two devices changed this at once:".into());
        lines.extend(details.alternatives.iter().map(|line| format!("  {line}")));
    }
    lines
}

impl Outline {
    fn selected_title(&self) -> String {
        self.selected()
            .map(|row| note_title(&row.body).to_owned())
            .unwrap_or_default()
    }

    pub(super) fn open_panel(&mut self, panel: Panel) {
        self.details = None;
        self.prompt = None;
        self.panel = Some(panel);
    }

    /// Swap the top panel for a fresh one, keeping where `Esc` goes back to.
    fn replace_panel(&mut self, mut panel: Panel) {
        if let Some(current) = self.panel.take() {
            panel.back = current.back;
        }
        self.panel = Some(panel);
    }

    /// Open the panel's next layer, keeping this one for `Esc`.
    fn push_panel(&mut self, mut panel: Panel) {
        if let Some(current) = self.panel.take() {
            panel.back = Some(Box::new(current));
        }
        self.panel = Some(panel);
    }

    fn reload_connections(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        let Some(panel) = &mut self.panel else {
            return Ok(());
        };
        if let View::Connections { item, .. } = panel.view {
            let title = panel.title.trim_start_matches("Connections · ").to_owned();
            let mut fresh = connections_panel(store, item, &title)?;
            fresh.selected = panel.selected.min(fresh.rows().saturating_sub(1));
            fresh.back = panel.back.take();
            *panel = fresh;
        }
        Ok(())
    }

    /// Open the note `item` in the Outline, from a panel or the details.
    pub(super) fn open_item(
        &mut self,
        store: &mut PagedBrain,
        item: NodeId,
        title: &str,
    ) -> anyhow::Result<()> {
        let previous = self.location.clone();
        self.panel = None;
        self.load(store, Location::new(Some(item), title.to_owned()))?;
        self.ancestors.push(previous);
        Ok(())
    }
}

impl CommonplaceDesk {
    /// Keys while a panel is open. Returns a line for the status bar.
    pub(super) fn panel_key(&mut self, key: KeyEvent) -> anyhow::Result<Option<String>> {
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return Ok(None);
        };
        let Some(panel) = &mut outline.panel else {
            return Ok(None);
        };
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return Ok(None);
        }
        if let Some(ask) = &mut panel.ask {
            match key.code {
                KeyCode::Esc => panel.ask = None,
                KeyCode::Enter => {
                    let purpose = ask.purpose;
                    let input = ask.editor.text();
                    let notice = answer(outline, store, purpose, &input)?;
                    if let Some(panel) = &mut outline.panel
                        && panel.ask.as_ref().is_some_and(|ask| ask.purpose == purpose)
                    {
                        panel.ask = None;
                    }
                    return Ok(notice);
                }
                KeyCode::Left => ask.editor.left(),
                KeyCode::Right => ask.editor.right(),
                KeyCode::Home => ask.editor.scene_start(),
                KeyCode::End => ask.editor.scene_end(),
                KeyCode::Backspace => ask.editor.backspace(),
                KeyCode::Delete => ask.editor.delete(),
                KeyCode::Char(c) if !c.is_control() => ask.editor.insert(c),
                _ => {}
            }
            return Ok(None);
        }
        if let View::Query(query) = &mut panel.view {
            match query.key(store, key.code)? {
                super::query_editor::Step::Stay(notice) => return Ok(notice),
                super::query_editor::Step::Close => {
                    // Esc says the query is kept: Edit query… reopens with it.
                    if let Some(panel) = outline.panel.take()
                        && let View::Query(editor) = panel.view
                    {
                        outline.last_query = Some(editor.text());
                    }
                    return Ok(None);
                }
                super::query_editor::Step::Open(item, title) => {
                    let mut query = outline.panel.take();
                    outline.open_item(store, item, &title)?;
                    // Esc on the opened page doesn't lose the query: `←` goes
                    // back and Edit query… reopens it with its text.
                    if let Some(panel) = query.take()
                        && let View::Query(editor) = panel.view
                    {
                        outline.last_query = Some(editor.text());
                    }
                    return Ok(None);
                }
                super::query_editor::Step::Placements(item) => {
                    let (lines, routes) = super::placements::describe_with_locations(store, item)?;
                    let mut text = Panel::new(
                        "Show placements",
                        View::Text {
                            lines,
                            has_routes: true,
                        },
                    );
                    text.scroll = 0;
                    outline.routes = routes;
                    outline.push_panel(text);
                    return Ok(None);
                }
            }
        }
        let rows = panel.rows();
        // The key lines show capitals; take either case.
        let code = match key.code {
            KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
            code => code,
        };
        match code {
            KeyCode::Esc => {
                let mut back = panel.back.take().map(|back| *back);
                if let Some(Panel {
                    view: View::Schema(SchemaView::Incomplete(rows)),
                    selected,
                    ..
                }) = &mut back
                {
                    *rows = store.incomplete_items().map_err(anyhow::Error::msg)?;
                    *selected = (*selected).min(rows.len().saturating_sub(1));
                }
                outline.panel = back;
                return Ok(None);
            }
            KeyCode::Up => {
                if matches!(panel.view, View::Text { .. }) {
                    panel.scroll = panel.scroll.saturating_sub(1);
                } else {
                    panel.selected = panel.selected.saturating_sub(1);
                }
                return Ok(None);
            }
            KeyCode::Down => {
                if matches!(panel.view, View::Text { .. }) {
                    panel.scroll = (panel.scroll + 1).min(rows.saturating_sub(1));
                } else {
                    panel.selected = (panel.selected + 1).min(rows.saturating_sub(1));
                }
                return Ok(None);
            }
            _ => {}
        }
        let selected = panel.selected;
        match &mut panel.view {
            View::Connections { item, rows } => {
                let item = *item;
                let row = rows.get(selected).cloned();
                match (code, row) {
                    (KeyCode::Char('a'), _) => panel.ask(Purpose::Relationship(item), ""),
                    (KeyCode::Enter, Some(row)) if row.unavailable.is_none() => {
                        let title = row.other_title.clone();
                        outline.open_item(store, row.other, &title)?;
                    }
                    (KeyCode::Enter | KeyCode::Char('i'), Some(row)) => {
                        let details = store
                            .relationship_details(row.edge)
                            .map_err(anyhow::Error::msg)?;
                        outline.routes.clear();
                        outline.push_panel(Panel::new(
                            "Relationship details",
                            View::Text {
                                lines: details_lines(&details),
                                has_routes: false,
                            },
                        ));
                    }
                    (KeyCode::Delete, Some(row)) => {
                        let change = match row.edge {
                            EdgeId::Legacy { from, to } => {
                                store
                                    .set_link(from, to, false)
                                    .map_err(anyhow::Error::msg)?;
                                LastConnection::OldLink { from, to }
                            }
                            EdgeId::Created(_) => LastConnection::Graph(
                                store
                                    .remove_connection(row.edge)
                                    .map_err(anyhow::Error::msg)?,
                            ),
                        };
                        outline.last_connection = Some(change);
                        outline.reload_connections(store)?;
                        return Ok(Some(format!(
                            "Removed {} {}. Ctrl-Z brings it back.",
                            row.kind, row.other_title
                        )));
                    }
                    _ => {}
                }
            }
            View::Schema(schema) => {
                let step = schema.key(store, code, selected)?;
                return step.apply(outline, store);
            }
            View::Text {
                has_routes: true, ..
            } => {
                if let KeyCode::Char(digit @ '1'..='9') = code
                    && let Some(route) = outline.routes.get(digit as usize - '1' as usize).cloned()
                {
                    outline.panel = None;
                    return outline.open_route(store, &route);
                }
            }
            View::Text {
                has_routes: false, ..
            }
            | View::Query(_) => {}
        }
        Ok(None)
    }

    /// Ctrl-Z in the Connections panel takes back the last connection change.
    pub(super) fn undo_connection(&mut self) -> Option<String> {
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return None;
        };
        if !outline
            .panel
            .as_ref()
            .is_some_and(|panel| matches!(panel.view, View::Connections { .. }))
        {
            return None;
        }
        let Some(change) = outline.last_connection.take() else {
            return Some("Nothing to undo in Connections yet.".into());
        };
        let result = match change {
            LastConnection::Graph(change) => store
                .undo_connection_change(change)
                .map_err(anyhow::Error::msg),
            LastConnection::OldLink { from, to } => {
                store.set_link(from, to, true).map_err(anyhow::Error::msg)
            }
        };
        Some(
            match result.and_then(|()| outline.reload_connections(store)) {
                Ok(()) => "Undone. The connection is back as it was.".into(),
                Err(error) => format!("Could not undo · {error}"),
            },
        )
    }
}

/// Act on what the writer typed in a panel's box.
fn answer(
    outline: &mut Outline,
    store: &mut PagedBrain,
    purpose: Purpose,
    input: &str,
) -> anyhow::Result<Option<String>> {
    let input = input.trim();
    match purpose {
        Purpose::Relationship(item) => {
            let (relation, why) = input
                .split_once('|')
                .map_or((input, None), |(relation, why)| {
                    (relation, Some(why.trim()))
                });
            let (kind, direction, other) = if let Some((kind, other)) = relation.split_once('>') {
                (kind, Direction::Outgoing, other)
            } else if let Some((kind, other)) = relation.split_once('<') {
                (kind, Direction::Incoming, other)
            } else {
                anyhow::bail!("Type a relationship, > or <, and a note's title");
            };
            let other = commands::find_note(store, other.trim())?;
            let change = store
                .add_relationship(item, other, direction, kind.trim(), why)
                .map_err(anyhow::Error::msg)?;
            outline.last_connection = Some(LastConnection::Graph(change));
            if outline
                .panel
                .as_ref()
                .is_some_and(|panel| matches!(panel.view, View::Connections { .. }))
            {
                outline.reload_connections(store)?;
            } else {
                let title = outline.selected_title();
                outline.open_panel(connections_panel(store, item, &title)?);
            }
            Ok(Some(format!(
                "Added {}. Ctrl-Z in Connections takes it back.",
                kind.trim()
            )))
        }
        Purpose::Type(item) => {
            store.add_type(item, input).map_err(anyhow::Error::msg)?;
            outline.replace_panel(super::schema::types_panel(store, item)?);
            Ok(Some(format!("Added the type {input}.")))
        }
        Purpose::Field(item) => {
            let (owner, rest) = input
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("Type a type name, /, and a field"))?;
            let (name, kind) = rest.split_once('=').unwrap_or((rest, "text"));
            let kind = kind.trim();
            let (kind, essential) = kind
                .strip_suffix('!')
                .map_or((kind, false), |kind| (kind.trim(), true));
            store
                .add_field_to_type(owner, name, field_kind(kind)?, essential, true)
                .map_err(anyhow::Error::msg)?;
            outline.replace_panel(super::schema::types_panel(store, item)?);
            Ok(Some(format!("Added {} to {}.", name.trim(), owner.trim())))
        }
        Purpose::Value(item, field) => {
            store
                .set_field_text(item, field, input)
                .map_err(anyhow::Error::msg)?;
            outline.replace_panel(super::schema::types_panel(store, item)?);
            Ok(Some("Saved.".into()))
        }
        Purpose::Permitted(field) => {
            let values: Vec<&str> = input.split(',').collect();
            let preview = store
                .preview_permitted_values(field, &values)
                .map_err(anyhow::Error::msg)?;
            // The preview goes back to Types and fields, not to this prompt.
            if let Some(panel) = &mut outline.panel {
                panel.ask = None;
            }
            outline.push_panel(super::schema::permitted_panel(preview));
            Ok(None)
        }
    }
}

impl App {
    /// A connections, schema or query panel is open in the Outline.
    pub(crate) fn outline_panel_open(&self) -> bool {
        self.outline_actions_available()
            && self
                .commonplace
                .outline
                .as_ref()
                .is_some_and(|outline| outline.panel.is_some())
    }

    pub(crate) fn run_connection_action(&mut self, action: ConnectionAction) {
        if !self.outline_actions_available() {
            self.msg = "Open Outline first (Super+3 or the O tile).".into();
            return;
        }
        if self.commonplace.store.is_none()
            && let Err(error) = self.commonplace.open_store()
        {
            self.msg = format!("Could not open Outline notes · {error}");
            return;
        }
        let desk = &mut self.commonplace;
        let (Some(store), Some(outline)) = (&mut desk.store, &mut desk.outline) else {
            self.msg = "Open Outline first (Super+3 or the O tile).".into();
            return;
        };
        if outline.draft.is_some()
            || outline.card_draft.is_some()
            || outline.prompt.is_some()
            || outline.confirm.is_some()
            || outline.has_source_edit()
        {
            self.msg = "Save or cancel what's open first.".into();
            return;
        }
        if action != ConnectionAction::ShowPlacements
            && outline
                .panel
                .as_ref()
                .is_some_and(|panel| panel.ask.is_some() || matches!(panel.view, View::Query(_)))
        {
            self.msg = "Save or cancel what's open first.".into();
            return;
        }
        let selected = outline.selected().map(|row| row.id);
        let need = |selected: Option<NodeId>| {
            selected.ok_or_else(|| anyhow::anyhow!("Choose a note first"))
        };
        let result: anyhow::Result<()> = (|| {
            match action {
                ConnectionAction::Connections => {
                    let title = outline.selected_title();
                    outline.open_panel(connections_panel(store, need(selected)?, &title)?);
                }
                ConnectionAction::AddRelationship => {
                    let item = need(selected)?;
                    let title = outline.selected_title();
                    let mut panel = connections_panel(store, item, &title)?;
                    panel.ask(Purpose::Relationship(item), "");
                    outline.open_panel(panel);
                }
                ConnectionAction::AddType => {
                    let item = need(selected)?;
                    let mut panel = super::schema::types_panel(store, item)?;
                    panel.ask(Purpose::Type(item), "");
                    outline.open_panel(panel);
                }
                ConnectionAction::TypesAndFields => {
                    outline.open_panel(super::schema::types_panel(store, need(selected)?)?);
                }
                ConnectionAction::IncompleteItems => {
                    outline.open_panel(super::schema::incomplete_panel(store)?);
                }
                ConnectionAction::Conflicts => {
                    outline.open_panel(super::schema::conflicts_panel(store)?);
                }
                ConnectionAction::EditQuery => {
                    let text = outline.last_query.take().unwrap_or_default();
                    outline.open_panel(Panel::new(
                        "Edit query…",
                        View::Query(Box::new(QueryEditor::new(text))),
                    ));
                }
                ConnectionAction::ShowPlacements => {
                    let item = match &outline.panel {
                        Some(Panel {
                            view: View::Query(query),
                            ..
                        }) => query.selected_item(),
                        _ => None,
                    }
                    .or(selected);
                    let (lines, routes) =
                        super::placements::describe_with_locations(store, need(item)?)?;
                    outline.routes = routes;
                    outline.push_panel(Panel::new(
                        "Show placements",
                        View::Text {
                            lines,
                            has_routes: true,
                        },
                    ));
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.msg.clear(),
            Err(error) => self.msg = error.to_string(),
        }
    }

    /// Picks up a finished query while Edit query… is open.
    pub(super) fn tick_outline_query(&mut self) {
        if self.desk_view != DeskView::Outline && !self.commonplace.active_side {
            return;
        }
        if let Some(Panel {
            view: View::Query(query),
            ..
        }) = self
            .commonplace
            .outline
            .as_mut()
            .and_then(|outline| outline.panel.as_mut())
            && let Some(notice) = query.poll()
        {
            self.msg = notice;
        }
    }
}

/// Draw the open panel in the Outline's body and key lines.
pub(super) fn draw_panel(
    f: &mut Frame,
    panel: &mut Panel,
    body: Rect,
    keys: Rect,
    theme: &Theme,
    focused: bool,
) {
    let text = Style::default().fg(theme.text);
    let dim = Style::default().fg(theme.dim);
    let accent = Style::default().fg(theme.accent);
    let [title, list] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(body);
    f.render_widget(Line::styled(format!(" {}", panel.title), accent), title);
    if let Some(ask) = &mut panel.ask {
        let [hint, input] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(list);
        f.render_widget(Line::styled(ask.purpose.hint(), dim), hint);
        draw_draft(f, &mut ask.editor, input, text, focused);
        f.render_widget(Line::styled(" Enter Apply   Esc Cancel", dim), keys);
        return;
    }
    let (lines, hint): (Vec<String>, &str) = match &mut panel.view {
        View::Connections { rows, .. } => (
            if rows.is_empty() {
                vec!["No connections yet. A adds a relationship; @ adds a link.".into()]
            } else {
                rows.iter().map(connection_line).collect()
            },
            " Enter Open   I Details   A Add   Del Remove   Ctrl-Z Undo   Esc Back",
        ),
        View::Text { lines, has_routes } => (
            lines.iter().skip(panel.scroll).cloned().collect(),
            if *has_routes {
                " ↑↓ Scroll   1-9 Open a location   Esc Back"
            } else {
                " ↑↓ Scroll   Esc Back"
            },
        ),
        View::Schema(schema) => (schema.lines(), schema.hint()),
        View::Query(query) => {
            let [input, results] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(list);
            draw_draft(f, &mut query.editor, input, text, focused && query.editing);
            let rows = query.lines();
            draw_rows(
                f,
                &rows,
                query.selection(),
                results,
                text,
                accent.bg(theme.sel),
            );
            f.render_widget(Paragraph::new(Line::styled(query.hint(), dim)), keys);
            return;
        }
    };
    let selected = (!matches!(panel.view, View::Text { .. })).then_some(panel.selected);
    draw_rows(f, &lines, selected, list, text, accent.bg(theme.sel));
    f.render_widget(Paragraph::new(Line::styled(hint, dim)), keys);
}

fn draw_rows(
    f: &mut Frame,
    lines: &[String],
    selected: Option<usize>,
    area: Rect,
    text: Style,
    chosen: Style,
) {
    let height = usize::from(area.height);
    let first = selected
        .unwrap_or(0)
        .saturating_sub(height.saturating_sub(1));
    for (index, line) in lines.iter().enumerate().skip(first).take(height) {
        let y = area.y + crate::geometry::to_u16(index - first);
        let (marker, style) = if Some(index) == selected {
            ("› ", chosen)
        } else {
            ("  ", text)
        };
        f.render_widget(
            Line::styled(format!("{marker}{line}"), style),
            Rect::new(area.x, y, area.width, 1),
        );
    }
}

#[cfg(test)]
impl App {
    /// Wait for the query in Edit query… to finish, as the next tick would
    /// pick it up. Tests only.
    pub(crate) fn wait_outline_query_for_test(&mut self) {
        if let Some(Panel {
            view: View::Query(query),
            ..
        }) = self
            .commonplace
            .outline
            .as_mut()
            .and_then(|outline| outline.panel.as_mut())
            && let Some(notice) = query.wait()
        {
            self.msg = notice;
        }
    }
}

#[cfg(test)]
mod r142_tests {
    use super::*;
    use crate::app::outline::OutlineAction;
    use grimoire_brain::model::Place;

    #[test]
    fn rc36_n142_001_connection_action_blocked_while_card_draft_is_open() {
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
                    "Source note",
                )
                .unwrap();
        }
        app.commonplace.open_today(date).unwrap();
        app.run_outline_action(OutlineAction::MakeCard);
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .card_draft
                .is_some()
        );

        app.run_connection_action(ConnectionAction::Connections);
        assert!(
            app.commonplace.outline.as_ref().unwrap().panel.is_none(),
            "run_connection_action must not open panel while card_draft is open"
        );
        assert!(
            app.msg.contains("Save or cancel"),
            "expected busy-guard message, got: {}",
            app.msg
        );
    }
}
