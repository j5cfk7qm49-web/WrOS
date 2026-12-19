//! Brain notes saved on this EPUB, drawn as marks in the text and listed with `m`.
//!
//! A mark is drawn only where **Open source** would land: the exact saved
//! words, or one unique match of the quote and its context. Anything else is
//! left undrawn, and the list offers the saved quote instead.

use std::ops::RangeInclusive;

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::model::NodeId;

use super::capture::{MarkPlace, Recovery, SavedMark, SourceRecovery, place_mark};
use super::*;

/// The margin bar beside a line with a Brain mark, a cue that needs no colour.
pub(super) const MARK: &str = "▌";

impl Reader {
    /// Read the saved notes again when Brain has changed. A failed read keeps
    /// the marks already shown.
    pub(in crate::app::read) fn sync_marks(&mut self, store: &mut PagedBrain) {
        let version = store.version_id();
        if version.is_some() && version == self.marks_version {
            return;
        }
        let Ok(rows) = store.epub_references_for_media(&self.record.hash) else {
            return;
        };
        let marks: Vec<SavedMark> = rows
            .into_iter()
            .filter(|row| {
                row.reference.target.edition == self.edition
                    && row.reference.target.media_sha256 == self.record.hash
            })
            .map(|row| SavedMark {
                node: row.node,
                user_note: row.user_note,
                reference: row.reference,
            })
            .collect();
        if marks != self.marks {
            self.marks = marks;
            self.placed = None;
        }
        self.marks_version = version;
    }

    /// Find each mark in the open chapter, once per chapter text.
    pub(super) fn place_marks(&mut self) {
        let Some(chapter) = &self.chapter else {
            return;
        };
        if self
            .placed
            .as_ref()
            .is_some_and(|(model, _)| Arc::ptr_eq(model, &chapter.model))
        {
            return;
        }
        let places = self
            .marks
            .iter()
            .map(|mark| {
                if chapter.note
                    || self.find_href(&mark.reference.locator.start.href) != Some(self.index)
                {
                    MarkPlace::Elsewhere
                } else {
                    place_mark(&chapter.model, &mark.reference.locator)
                }
            })
            .collect();
        self.placed = Some((Arc::clone(&chapter.model), places));
    }

    /// Where each mark is in the chapter on screen. Empty until it is placed.
    fn places(&self) -> &[MarkPlace] {
        match (&self.placed, &self.chapter) {
            (Some((model, places)), Some(chapter)) if Arc::ptr_eq(model, &chapter.model) => places,
            _ => &[],
        }
    }

    pub(super) fn shown_marks(&self) -> Vec<RangeInclusive<capture::SpanPoint>> {
        self.places()
            .iter()
            .filter_map(|place| match place {
                MarkPlace::Shown(first, last) => Some(*first..=*last),
                _ => None,
            })
            .collect()
    }

    /// The note of the mark under the caret or overlapping the selection.
    pub(super) fn mark_at_caret(&self) -> Option<NodeId> {
        let model = &self.chapter.as_ref()?.model;
        let range = match (&self.caret, &self.selection) {
            (Some(a), Some(b)) => {
                let pa = capture::point(model, a);
                let pb = capture::point(model, b);
                if pa <= pb { (pa, pb) } else { (pb, pa) }
            }
            (Some(a), None) | (None, Some(a)) => {
                let pa = capture::point(model, a);
                (pa, pa)
            }
            (None, None) => return None,
        };
        let (sel_start, sel_end) = range;
        self.places()
            .iter()
            .zip(&self.marks)
            .find_map(|(place, mark)| match place {
                MarkPlace::Shown(first, last) if sel_start <= *last && *first <= sel_end => {
                    Some(mark.node)
                }
                _ => None,
            })
    }

    pub(in crate::app::read) fn take_open_note(&mut self) -> Option<NodeId> {
        self.open_note.take()
    }

    /// The status line's word on marks: what is drawn in this section, and
    /// what was saved here but is not found.
    pub(super) fn mark_status(&self) -> Option<String> {
        let places = self.places();
        let shown = places
            .iter()
            .filter(|place| matches!(place, MarkPlace::Shown(..)))
            .count();
        let lost = places
            .iter()
            .filter(|place| matches!(place, MarkPlace::Lost))
            .count();
        let plural = |count: usize| {
            if count == 1 {
                "1 Brain mark".to_owned()
            } else {
                format!("{count} Brain marks")
            }
        };
        Some(match (shown, lost) {
            (0, 0) if self.marks.is_empty() => return None,
            (0, 0) => format!("{} in this book (m)", plural(self.marks.len())),
            (shown, 0) => format!("{} (m)", plural(shown)),
            (0, lost) => format!("{} not found here (m)", plural(lost)),
            (shown, lost) => format!("{}, {lost} not found here (m)", plural(shown)),
        })
    }

    /// The marks in reading order: by section, then by place in it.
    fn mark_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.marks.len()).collect();
        order.sort_by_key(|&index| {
            let start = &self.marks[index].reference.locator.start;
            (
                self.find_href(&start.href).unwrap_or(usize::MAX),
                start.block,
                start.grapheme,
            )
        });
        order
    }

    pub(super) fn open_marks(&mut self, msg: &mut String) {
        if self.retarget {
            *msg = "Finish choosing the new target first. Enter saves it, Esc keeps the old one."
                .into();
        } else if self.marks.is_empty() {
            *msg = "No Brain marks in this book yet. Select words, then Ctrl-K › Save highlight to Brain.".into();
        } else {
            self.panel = Some(Panel::Marks(0));
        }
    }

    pub(super) fn marks_key(&mut self, key: KeyCode, selected: usize, msg: &mut String) {
        let order = self.mark_order();
        let Some(mark) = order
            .get(selected)
            .and_then(|&index| self.marks.get(index))
            .cloned()
        else {
            self.panel = None;
            return;
        };
        match key {
            KeyCode::Enter => {
                self.panel = None;
                *msg = String::new();
                // The same path as Open source: exact words, one unique
                // match, or the recovery panel. Never a guess.
                self.begin_source(SourceRecovery {
                    node: mark.node,
                    reference: mark.reference,
                    reason: Recovery::Open,
                });
            }
            KeyCode::Char('o') => {
                self.panel = None;
                self.open_note = Some(mark.node);
            }
            _ => {
                self.panel = Some(Panel::Marks(move_row(
                    key,
                    selected,
                    order.len(),
                    self.rows,
                )));
            }
        }
    }

    fn mark_label(&self, index: usize) -> String {
        let mark = &self.marks[index];
        let start = &mark.reference.locator.start;
        let section = match self.find_href(&start.href) {
            Some(spine) => self.section(spine),
            None => mark
                .reference
                .display
                .section
                .clone()
                .unwrap_or_else(|| "Missing section".into()),
        };
        let words = mark
            .reference
            .saved_quote()
            .unwrap_or(start.excerpt.as_str())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let lost = matches!(self.places().get(index), Some(MarkPlace::Lost));
        let mut label = format!("{section} · {words}");
        if lost {
            label.push_str(" · not found here");
        }
        label
    }

    pub(super) fn draw_marks(
        &self,
        frame: &mut Frame,
        body: Rect,
        foot: Rect,
        theme: &Theme,
        selected: usize,
    ) {
        let order = self.mark_order();
        let half = usize::from(body.height / 2).max(1);
        let [list, detail] = Layout::vertical([
            Constraint::Length(to_u16(order.len().min(half))),
            Constraint::Min(0),
        ])
        .areas(body);
        let room = usize::from(list.height.max(1));
        let first = selected.saturating_add(1).saturating_sub(room);
        let lines: Vec<_> = order
            .iter()
            .enumerate()
            .skip(first)
            .take(room)
            .map(|(row, &index)| {
                Line::styled(
                    self.mark_label(index),
                    if row == selected {
                        Style::default().fg(theme.accent).bg(theme.sel)
                    } else {
                        Style::default().fg(theme.text)
                    },
                )
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), list);
        if let Some(&index) = order.get(selected) {
            let mark = &self.marks[index];
            let start = &mark.reference.locator.start;
            let status = match self.places().get(index) {
                Some(MarkPlace::Shown(..)) => "Marked in this section.".to_owned(),
                Some(MarkPlace::Lost) => {
                    "Not found exactly once in this section, so it is not marked. The saved words are below.".to_owned()
                }
                _ => match self.find_href(&start.href) {
                    Some(spine) => format!("In {}.", self.section(spine)),
                    None => "Its section is not in this EPUB.".to_owned(),
                },
            };
            let mut text = vec![String::new(), status, String::new()];
            match mark.reference.saved_quote() {
                Some(quote) => {
                    text.push("The saved quote:".into());
                    text.extend(quote.lines().map(|line| format!("> {line}")));
                }
                None => text.push(format!("A note on a place near: {}", start.excerpt.trim())),
            }
            if !mark.user_note.trim().is_empty() {
                text.push(String::new());
                text.push(format!("Note: {}", mark.user_note.trim()));
            }
            frame.render_widget(
                Paragraph::new(text.join("\n"))
                    .wrap(Wrap { trim: false })
                    .style(Style::default().fg(theme.text)),
                detail,
            );
        }
        frame.render_widget(
            Paragraph::new("↑↓ Choose · Enter Go to passage · o Open note in Outline · Esc Back")
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(theme.dim)),
            foot,
        );
    }
}
