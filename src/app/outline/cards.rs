//! Make card… in the terminal Outline: editable `CardDraft` linked to the
//! selected note or reader capture, with live preview card count, saved
//! without mutating the source note.

use std::collections::BTreeSet;

use anyhow::Context;
use chrono::NaiveDate;
use grimoire_brain::bounded_store::{Direction, PagedBrain};
use grimoire_brain::graph::items::PlacementId;
use grimoire_brain::graph::study::CardDraft;
use grimoire_brain::model::{NodeId, OpId};
use grimoire_brain::pdf_reference::{ParsedNote, parse_note_body};
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use super::{Outline, Theme, draw_draft, note_title};

const PREVIEW_OP: OpId = OpId {
    clock: 0,
    device: 0,
};

pub(super) struct CardDraftBox {
    draft: CardDraft,
    editor: Editor,
    source_title: String,
    parent: Option<NodeId>,
    after: Option<PlacementId>,
    in_outline: bool,
    /// Set by the first try to save: the text it had, and the notes there that said the same before.
    tried: Option<(String, BTreeSet<NodeId>)>,
}

/// The notes under `parent` that say exactly this.
fn same_notes(
    store: &mut PagedBrain,
    parent: Option<NodeId>,
    text: &str,
) -> anyhow::Result<BTreeSet<NodeId>> {
    const PAGE: u16 = 100;
    let mut same = BTreeSet::new();
    let mut seen = 0;
    loop {
        let rows = store
            .outline_children(parent, seen, PAGE)
            .map_err(anyhow::Error::msg)?;
        for entry in &rows {
            if entry.row.body == text {
                same.insert(entry.row.id);
            }
        }
        if rows.len() < usize::from(PAGE) {
            break;
        }
        seen += u32::from(PAGE);
    }
    Ok(same)
}

/// Whether this note links to the one a card was made from.
fn links_to(store: &mut PagedBrain, node: NodeId, source: Option<NodeId>) -> anyhow::Result<bool> {
    let Some(source) = source else {
        return Ok(true);
    };
    Ok(store
        .connections(node, Direction::Outgoing)
        .map_err(anyhow::Error::msg)?
        .iter()
        .any(|link| link.other == source))
}

impl CardDraftBox {
    pub(super) fn from_outline(outline: &Outline) -> anyhow::Result<Self> {
        let selected = outline.selected().context("Select a note first")?;
        let source_node = selected.id;
        let source_title = clean_single_line(note_title(&selected.body));
        let prefill = prefill_for_note(&selected.body);
        let mut editor = Editor::from_text(&prefill);
        editor.scene_end();
        let draft = CardDraft::from_capture(
            source_node,
            prefill,
            outline.location.create_tag,
            PREVIEW_OP,
        );
        let in_outline = outline.location.is_outline();
        let (parent, after) = if in_outline {
            let placement = outline
                .placements
                .get(outline.location.selected)
                .copied()
                .flatten();
            (outline.location.parent, placement)
        } else {
            (None, None)
        };
        Ok(Self {
            draft,
            editor,
            source_title,
            parent,
            after,
            in_outline,
            tried: None,
        })
    }

    fn sync_preview(&mut self) {
        self.draft.set_text(self.editor.text(), PREVIEW_OP);
    }

    pub(super) fn unsaved(&self) -> Option<String> {
        (!self.is_blank()).then(|| self.editor.text())
    }

    pub(super) fn is_blank(&self) -> bool {
        self.editor.text().trim().is_empty()
    }

    pub(super) fn paste(&mut self, text: &str) {
        let clean: String = text
            .replace("\r\n", "\n")
            .chars()
            .filter_map(|c| match c {
                '\n' | '\r' | '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .collect();
        self.editor.insert_str(&clean);
        self.sync_preview();
    }

    pub(super) fn edit_history(&mut self, redo: bool) {
        if redo {
            self.editor.redo();
        } else {
            self.editor.undo();
        }
        self.sync_preview();
    }

    /// Handle a key in the card draft box.
    /// Returns `Some(true)` to save, `Some(false)` to cancel, `None` to keep editing.
    pub(super) fn handle_key(&mut self, key: KeyEvent, width: u16) -> Option<bool> {
        if key.modifiers == KeyModifiers::CONTROL {
            if key.code == KeyCode::Char('s') {
                return Some(true);
            }
            return None;
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return None;
        }
        match key.code {
            KeyCode::Enter => return Some(true),
            KeyCode::Esc => return Some(false),
            KeyCode::Char(c) if !c.is_control() => self.editor.insert(c),
            KeyCode::Backspace => self.editor.backspace(),
            KeyCode::Delete => self.editor.delete(),
            KeyCode::Left => self.editor.left(),
            KeyCode::Right => self.editor.right(),
            KeyCode::Home => self.editor.place(self.editor.cy, 0),
            KeyCode::End => {
                let len = self.editor.lines[self.editor.cy].chars().count();
                self.editor.place(self.editor.cy, len);
            }
            KeyCode::Up | KeyCode::Down => {
                let rows = self
                    .editor
                    .layout(usize::from(width.saturating_sub(2)).max(1));
                if key.code == KeyCode::Up {
                    self.editor.up(&rows);
                } else {
                    self.editor.down(&rows);
                }
            }
            _ => return None,
        }
        self.sync_preview();
        None
    }

    pub(super) fn save(
        &mut self,
        store: &mut PagedBrain,
        date: NaiveDate,
    ) -> anyhow::Result<(NodeId, usize)> {
        self.sync_preview();
        let (parent, after) = if self.in_outline {
            (self.parent, self.after)
        } else {
            let today = store.ensure_today(date).map_err(anyhow::Error::msg)?;
            (Some(today), None)
        };
        // A save can reach the disk and still fail, when the folder can't be synced say. Trying again
        // must not make a second card then.
        let text = self.draft.text.clone();
        let same = same_notes(store, parent, &text)?;
        match &self.tried {
            Some((tried, before)) if *tried == text => {
                for node in same.difference(before) {
                    // Another pane can have made the same card from another note meanwhile.
                    if links_to(store, *node, self.draft.source_capture)? {
                        return Ok((*node, self.draft.preview_cards.len()));
                    }
                }
            }
            _ => self.tried = Some((text, same)),
        }
        let (node, cards) = store
            .create_placed_card_note(parent, after, &self.draft)
            .map_err(anyhow::Error::msg)?;
        Ok((node, cards.len()))
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        body: Rect,
        keys: Rect,
        theme: &Theme,
        focused: bool,
    ) {
        let text = Style::default().fg(theme.text);
        let dim = Style::default().fg(theme.dim);
        let accent = Style::default().fg(theme.accent);
        let count = self.draft.preview_cards.len();
        let count_label = if count == 1 {
            "1 card".to_owned()
        } else {
            format!("{count} cards")
        };
        let [header, editor_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(body);
        frame.render_widget(
            Line::styled(
                format!(
                    " Make card · {} · linked to \"{}\"",
                    count_label, self.source_title
                ),
                accent,
            ),
            header,
        );
        draw_draft(frame, &mut self.editor, editor_area, text, focused);
        let preview_hint = if count == 0 {
            " Add ::, :::, or {{words}} to make a card".to_owned()
        } else {
            format!(" {count_label} ready · source note stays untouched")
        };
        let hint = vec![
            Line::styled(preview_hint, dim),
            Line::styled(" Enter/Ctrl-S Save card   Esc Cancel", dim),
        ];
        frame.render_widget(Paragraph::new(hint), keys);
    }
}

fn clean_single_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Keep quoted `::` and `:::` from splitting the prefilled prompt before the
/// separator appended by `Make card…`.
fn literal_quote_prompt(raw: &str) -> String {
    let single = clean_single_line(raw);
    let mut out = single;
    while out.contains("::") {
        out = out.replace("::", ": :");
    }
    out
}

fn prefill_for_note(body: &str) -> String {
    if let ParsedNote::Valid {
        user_note,
        reference,
        ..
    } = parse_note_body(body)
    {
        let quote = reference
            .display
            .quote
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .or_else(|| {
                reference
                    .anchor
                    .as_ref()
                    .map(|a| a.exact_quote.trim())
                    .filter(|q| !q.is_empty())
            })
            .or_else(|| {
                let note = user_note.trim();
                (!note.is_empty()).then_some(note)
            });
        if let Some(quote) = quote {
            return format!("{} :: ", literal_quote_prompt(quote));
        }
        return String::new();
    }

    // EPUB or markdown quote capture: lines starting with `>`.
    let quoted: Vec<&str> = body
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('>').map(str::trim))
        .filter(|line| !line.is_empty())
        .collect();
    if !quoted.is_empty() {
        return format!("{} :: ", literal_quote_prompt(&quoted.join(" ")));
    }

    String::new()
}

#[cfg(test)]
mod r142_tests {
    use super::*;

    #[test]
    fn rc36_cr252_003_paste_replaces_newlines_and_tabs_with_spaces() {
        let mut box_ = CardDraftBox {
            editor: Editor::from_text(""),
            draft: CardDraft::standalone("", None, PREVIEW_OP),
            source_title: String::new(),
            parent: None,
            after: None,
            in_outline: true,
            tried: None,
        };
        box_.paste("alpha\r\nbeta\tgamma\ndelta");
        assert_eq!(
            box_.editor.text(),
            "alpha beta gamma delta",
            "CardDraftBox::paste must turn line breaks and tabs into spaces instead of gluing words"
        );
    }

    #[test]
    fn rc36_cr252_004() {
        use grimoire_brain::library::EditionKey;
        use grimoire_brain::pdf_reference::{
            PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, compose_note_body,
        };
        let work = NodeId::Note(OpId {
            clock: 1,
            device: 7,
        });
        let edition = EditionKey {
            work,
            edition: OpId {
                clock: 2,
                device: 7,
            },
        };
        let pdf_body = compose_note_body(
            "",
            &PdfSourceReference {
                version: 1,
                target: PdfSourceTarget {
                    edition,
                    media_sha256: "a".repeat(64),
                    page_index: 11,
                },
                display: PdfSourceDisplay {
                    title: "Field Guide".into(),
                    credits: String::new(),
                    page_label: Some("12".into()),
                    page_count: Some(20),
                    quote: Some("Estuary :: tidal {{mouth}}".into()),
                },
                anchor: None,
            },
        )
        .expect("valid PDF capture body");
        let prefill = prefill_for_note(&pdf_body);
        let mut draft = CardDraft::standalone(prefill, None, PREVIEW_OP);
        let text = format!("{}Where river meets tide", draft.text);
        draft.set_text(text, PREVIEW_OP);
        assert_eq!(draft.preview_cards.len(), 1);
        let card = &draft.preview_cards[0];
        assert!(
            card.prompt.contains("Estuary") && card.prompt.contains("tidal {{mouth}}"),
            "full quote must stay in prompt, got: {:?}",
            card.prompt
        );
        assert_eq!(card.answer, "Where river meets tide");
    }

    #[test]
    fn rc36_cr253_005() {
        let prefill = prefill_for_note(
            "> A :: B
",
        );
        let mut draft = CardDraft::standalone(prefill, None, PREVIEW_OP);
        let text = format!("{}Answer", draft.text);
        draft.set_text(text, PREVIEW_OP);
        assert_eq!(draft.preview_cards.len(), 1);
        let card = &draft.preview_cards[0];
        assert!(
            card.prompt.contains('A') && card.prompt.contains('B'),
            "full blockquote must stay in prompt, got: {:?}",
            card.prompt
        );
        assert_eq!(card.answer, "Answer");
        assert_eq!(
            prefill_for_note(
                "> Plain quote
"
            ),
            "Plain quote :: "
        );
    }
}
