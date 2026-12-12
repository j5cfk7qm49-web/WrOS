//! PDF highlights, Brain capture form, saved page marks, and reattach workflow.

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, EditionKey};
use grimoire_brain::model::{NodeId, Place};
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, AnchorResolution, CharSpan, IndexedPdfReference, MAX_CONTEXT_BYTES,
    MAX_CREDITS_BYTES, MAX_EXACT_QUOTE_BYTES, MAX_HIGHLIGHT_RECTS, MAX_LABEL_BYTES,
    MAX_QUOTE_BYTES, MAX_TITLE_BYTES, PageChar, PdfHighlightAnchor, PdfRect, PdfSourceDisplay,
    PdfSourceReference, PdfSourceTarget, RECORD_VERSION, TEXT_LAYER_VERSION, resolve_anchor,
};
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::app::outline::draw_draft;
use crate::app::read::epub::edit;
use crate::pdf_reader::{Glyph, PageFacts, Rect as HelperRect};
use crate::theme::Theme;

/// One mapped character in the fitted text layer of a PDF page.
#[derive(Clone, Debug)]
pub(super) struct MappedChar {
    pub ch: char,
    pub offset: u32,
    pub bounds: Option<PdfRect>,
    pub discretionary_hyphen: bool,
}

/// Fitted text with character-level mapping back to unrotated PDF geometry.
#[derive(Clone, Debug)]
pub(super) struct MappedPage {
    pub crop: PdfRect,
    pub rotation: u32,
    pub chars: Vec<MappedChar>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextSelection {
    pub anchor: usize,
    pub focus: usize,
}

impl TextSelection {
    pub(super) fn range(self) -> (usize, usize) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SelectionSnapshot {
    pub range: (usize, usize),
    pub raw_quote: String,
    pub dehyphenated_quote: String,
    pub has_discretionary_hyphen: bool,
    pub exact_quote: String,
    pub prefix: String,
    pub suffix: String,
    pub char_span: Option<CharSpan>,
    pub rects: Vec<PdfRect>,
    pub crop: PdfRect,
    pub rotation: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PdfQuoteContext {
    pub edition: EditionKey,
    pub media_hash: String,
    pub page_index: u32,
    pub page_count: u32,
    pub page_label: Option<String>,
    pub selection: Option<SelectionSnapshot>,
}

impl MappedPage {
    pub(super) fn from_page(facts: &PageFacts, glyphs: &[Glyph]) -> (String, Self) {
        let crop = to_pdf_rect(facts.crop);
        let mut text = String::new();
        let mut chars = Vec::new();
        let mut hyphen = false;
        let mut carriage = false;
        for glyph in glyphs {
            match glyph.value {
                '\u{2}' => {
                    text.push('-');
                    chars.push(MappedChar {
                        ch: '-',
                        offset: glyph.offset,
                        bounds: glyph.bounds.map(to_pdf_rect),
                        discretionary_hyphen: true,
                    });
                    hyphen = true;
                }
                '\r' | '\n' if glyph.generated => {
                    if !hyphen && !(glyph.value == '\n' && carriage) {
                        text.push('\n');
                        chars.push(MappedChar {
                            ch: '\n',
                            offset: glyph.offset,
                            bounds: None,
                            discretionary_hyphen: false,
                        });
                    }
                }
                value if glyph.bounds.is_some() || glyph.generated => {
                    text.push(value);
                    chars.push(MappedChar {
                        ch: value,
                        offset: glyph.offset,
                        bounds: glyph.bounds.map(to_pdf_rect),
                        discretionary_hyphen: false,
                    });
                    hyphen = false;
                }
                _ => {}
            }
            carriage = glyph.value == '\r';
        }
        (
            text,
            Self {
                crop,
                rotation: facts.rotation % 360,
                chars,
            },
        )
    }

    pub(super) fn len(&self) -> usize {
        self.chars.len()
    }

    pub(super) fn page_chars(&self) -> Vec<PageChar> {
        self.chars
            .iter()
            .map(|c| PageChar {
                offset: c.offset,
                ch: c.ch,
                bounds: c.bounds,
            })
            .collect()
    }

    pub(super) fn selection_snapshot(&self, sel: TextSelection) -> Option<SelectionSnapshot> {
        let (start, end) = sel.range();
        if start >= end || end > self.chars.len() {
            return None;
        }
        let slice = &self.chars[start..end];
        let mut raw_quote = String::new();
        let mut dehyphenated_quote = String::new();
        let mut has_discretionary_hyphen = false;
        for item in slice {
            raw_quote.push(item.ch);
            if item.discretionary_hyphen {
                has_discretionary_hyphen = true;
            } else {
                dehyphenated_quote.push(item.ch);
            }
        }
        if raw_quote.trim().is_empty() {
            return None;
        }

        let exact_quote = truncate_utf8(&raw_quote, MAX_EXACT_QUOTE_BYTES);
        let prefix = collect_prefix(&self.chars[..start], MAX_CONTEXT_BYTES);
        let suffix = collect_suffix(&self.chars[end..], MAX_CONTEXT_BYTES);

        let start_offset = slice.first().map(|c| c.offset)?;
        let end_offset = slice.last().map(|c| c.offset.saturating_add(1))?;
        let char_span = (start_offset < end_offset).then_some(CharSpan {
            start: start_offset,
            end: end_offset,
        });

        let rects = build_crop_relative_rects(slice, self.crop);

        Some(SelectionSnapshot {
            range: (start, end),
            raw_quote,
            dehyphenated_quote,
            has_discretionary_hyphen,
            exact_quote,
            prefix,
            suffix,
            char_span,
            rects,
            crop: self.crop,
            rotation: self.rotation,
        })
    }

    pub(super) fn span_to_range(&self, span: CharSpan) -> Option<(usize, usize)> {
        let start = self
            .chars
            .iter()
            .position(|c| c.offset >= span.start && c.offset < span.end)?;
        let end_inclusive = self
            .chars
            .iter()
            .rposition(|c| c.offset >= span.start && c.offset < span.end)?;
        (start <= end_inclusive).then_some((start, end_inclusive + 1))
    }

    pub(super) fn resolve_mark_range(
        &self,
        reference: &PdfSourceReference,
    ) -> Option<(usize, usize)> {
        let anchor = reference.anchor.as_ref()?;
        let chars = self.page_chars();
        match resolve_anchor(anchor, self.crop, self.rotation, TEXT_LAYER_VERSION, &chars) {
            AnchorResolution::Restored {
                char_span: Some(span),
                ..
            }
            | AnchorResolution::Relocated {
                char_span: span, ..
            } => self.span_to_range(span),
            _ => None,
        }
    }
}

fn to_pdf_rect(rect: HelperRect) -> PdfRect {
    PdfRect {
        left: rect.left,
        bottom: rect.bottom,
        right: rect.right,
        top: rect.top,
    }
}

fn build_crop_relative_rects(chars: &[MappedChar], crop: PdfRect) -> Vec<PdfRect> {
    let mut merged: Vec<PdfRect> = Vec::new();
    for item in chars {
        let Some(bounds) = item.bounds else {
            continue;
        };
        if !bounds.valid() {
            continue;
        }
        let rel = bounds.relative_to(crop);
        if let Some(last) = merged.last_mut() {
            let same_line = (last.bottom - rel.bottom).abs() <= 4.0
                && (last.top - rel.top).abs() <= 4.0
                && rel.left <= last.right + 12.0
                && rel.right >= last.left - 12.0;
            if same_line {
                last.left = last.left.min(rel.left);
                last.bottom = last.bottom.min(rel.bottom);
                last.right = last.right.max(rel.right);
                last.top = last.top.max(rel.top);
                continue;
            }
        }
        if merged.len() < MAX_HIGHLIGHT_RECTS {
            merged.push(rel);
        } else if let Some(last) = merged.last_mut() {
            last.left = last.left.min(rel.left);
            last.bottom = last.bottom.min(rel.bottom);
            last.right = last.right.max(rel.right);
            last.top = last.top.max(rel.top);
        }
    }
    merged
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    for ch in input.chars() {
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }
    out
}

fn collect_prefix(before: &[MappedChar], max_bytes: usize) -> String {
    let mut rev = Vec::new();
    let mut bytes = 0usize;
    for item in before.iter().rev() {
        let len = item.ch.len_utf8();
        if bytes + len > max_bytes {
            break;
        }
        bytes += len;
        rev.push(item.ch);
    }
    rev.into_iter().rev().collect()
}

fn collect_suffix(after: &[MappedChar], max_bytes: usize) -> String {
    let mut out = String::new();
    for item in after {
        let len = item.ch.len_utf8();
        if out.len() + len > max_bytes {
            break;
        }
        out.push(item.ch);
    }
    out
}

/// Interactive capture / edit form for saving a PDF highlight or note into Brain.
pub(crate) struct CaptureForm {
    pub existing_node: Option<NodeId>,
    pub target: PdfSourceTarget,
    pub page_count: Option<u32>,
    pub anchor: Option<PdfHighlightAnchor>,
    pub heading: &'static str,
    pub field: usize,
    pub note: Editor,
    pub quote: Editor,
    pub title: Editor,
    pub credits: Editor,
    pub page_label: Editor,
    pub raw_quote: Option<String>,
    pub dehyphenated_quote: Option<String>,
    pub strip_discretionary_hyphens: bool,
}

impl CaptureForm {
    pub(crate) fn for_new_capture(
        edition_key: EditionKey,
        edition: Option<&Edition>,
        media_sha256: String,
        fallback_title: &str,
        page_index: u32,
        page_count: Option<u32>,
        page_label: Option<&str>,
        selection: Option<SelectionSnapshot>,
        highlight_only: bool,
    ) -> Self {
        let title_str = edition
            .map(Edition::title)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_title)
            .to_owned();
        let credits_str = edition.map(edition_credits).unwrap_or_default();

        let (quote_str, raw_quote, dehyphenated_quote, anchor) = match selection {
            Some(snap) => {
                let quote_str = truncate_utf8(&snap.raw_quote, MAX_QUOTE_BYTES);
                let raw = snap.has_discretionary_hyphen.then(|| quote_str.clone());
                let dehyph = snap
                    .has_discretionary_hyphen
                    .then(|| truncate_utf8(&snap.dehyphenated_quote, MAX_QUOTE_BYTES));
                let anchor = PdfHighlightAnchor {
                    anchor_version: ANCHOR_VERSION,
                    text_layer_version: TEXT_LAYER_VERSION,
                    crop: snap.crop,
                    rotation: snap.rotation,
                    rects: snap.rects,
                    char_span: snap.char_span,
                    exact_quote: snap.exact_quote,
                    prefix: snap.prefix,
                    suffix: snap.suffix,
                };
                (quote_str, raw, dehyph, Some(anchor))
            }
            None => (String::new(), None, None, None),
        };

        let mut note = Editor::from_text("");
        note.scene_end();
        let mut quote = Editor::from_text(&quote_str);
        quote.scene_end();
        let mut title = Editor::from_text(&truncate_utf8(&title_str, MAX_TITLE_BYTES));
        title.scene_end();
        let mut credits = Editor::from_text(&truncate_utf8(&credits_str, MAX_CREDITS_BYTES));
        credits.scene_end();
        let mut label_ed = Editor::from_text(
            &page_label
                .map(|s| truncate_utf8(s, MAX_LABEL_BYTES))
                .unwrap_or_default(),
        );
        label_ed.scene_end();

        Self {
            existing_node: None,
            target: PdfSourceTarget {
                edition: edition_key,
                media_sha256,
                page_index,
            },
            page_count,
            anchor,
            heading: if highlight_only {
                "Save highlight to Brain"
            } else {
                "Add note to Brain…"
            },
            field: 0,
            note,
            quote,
            title,
            credits,
            page_label: label_ed,
            raw_quote,
            dehyphenated_quote,
            strip_discretionary_hyphens: false,
        }
    }

    pub(crate) fn for_existing(
        node: NodeId,
        user_note: &str,
        reference: &PdfSourceReference,
    ) -> Self {
        let mut note = Editor::from_text(user_note);
        note.scene_end();
        let mut quote = Editor::from_text(reference.display.quote.as_deref().unwrap_or(""));
        quote.scene_end();
        let mut title = Editor::from_text(&reference.display.title);
        title.scene_end();
        let mut credits = Editor::from_text(&reference.display.credits);
        credits.scene_end();
        let mut page_label =
            Editor::from_text(reference.display.page_label.as_deref().unwrap_or(""));
        page_label.scene_end();
        Self {
            existing_node: Some(node),
            target: reference.target.clone(),
            page_count: reference.display.page_count,
            anchor: reference.anchor.clone(),
            heading: "Edit PDF source note",
            field: 0,
            note,
            quote,
            title,
            credits,
            page_label,
            raw_quote: None,
            dehyphenated_quote: None,
            strip_discretionary_hyphens: false,
        }
    }

    pub(crate) fn active_editor(&mut self) -> (&mut Editor, usize) {
        match self.field {
            0 => (&mut self.note, MAX_QUOTE_BYTES),
            1 => (&mut self.quote, MAX_QUOTE_BYTES),
            2 => (&mut self.title, MAX_TITLE_BYTES),
            3 => (&mut self.credits, MAX_CREDITS_BYTES),
            _ => (&mut self.page_label, MAX_LABEL_BYTES),
        }
    }

    pub(crate) fn paste(&mut self, text: &str) {
        let multiline = self.field <= 1;
        let (editor, limit) = self.active_editor();
        let used = editor.text().len();
        let mut clean = String::new();
        for ch in text.chars() {
            if ch.is_control() && !(multiline && ch == '\n') {
                continue;
            }
            if used + clean.len() + ch.len_utf8() > limit {
                break;
            }
            clean.push(ch);
        }
        if !clean.is_empty() {
            editor.insert_str(&clean);
        }
    }

    pub(crate) fn toggle_discretionary_hyphens(&mut self) -> bool {
        let (Some(raw), Some(dehyph)) = (&self.raw_quote, &self.dehyphenated_quote) else {
            return false;
        };
        self.strip_discretionary_hyphens = !self.strip_discretionary_hyphens;
        let next = if self.strip_discretionary_hyphens {
            dehyph
        } else {
            raw
        };
        self.quote = Editor::from_text(next);
        self.quote.scene_end();
        true
    }

    pub(crate) fn build_reference(&self) -> (String, PdfSourceReference) {
        let user_note = self.note.text();
        let quote_text = self.quote.text();
        let quote = (!quote_text.trim().is_empty()).then_some(quote_text);
        let label_text = self.page_label.text();
        let page_label = (!label_text.trim().is_empty()).then(|| label_text.trim().to_owned());
        let reference = PdfSourceReference {
            version: RECORD_VERSION,
            target: self.target.clone(),
            display: PdfSourceDisplay {
                title: self.title.text().trim().to_owned(),
                credits: self.credits.text().trim().to_owned(),
                page_label,
                page_count: self.page_count,
                quote,
            },
            anchor: self.anchor.clone(),
        };
        (user_note, reference)
    }

    pub(crate) fn save(&self, store: &mut PagedBrain, place: Place) -> anyhow::Result<NodeId> {
        let (user_note, reference) = self.build_reference();
        if let Some(node) = self.existing_node {
            store
                .update_pdf_capture(node, &user_note, &reference)
                .map_err(anyhow::Error::msg)?;
            Ok(node)
        } else {
            store
                .save_pdf_capture(place, &user_note, &reference)
                .map_err(anyhow::Error::msg)
        }
    }

    /// Returns `Some(true)` to save, `Some(false)` to cancel, `None` to stay open.
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<bool> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('s') | KeyCode::Char('S') => return Some(true),
                KeyCode::Char('h') | KeyCode::Char('H') => {
                    self.toggle_discretionary_hyphens();
                    return None;
                }
                _ => return None,
            }
        }
        match key.code {
            KeyCode::Esc => return Some(false),
            KeyCode::Tab => {
                self.field = (self.field + 1) % 5;
            }
            KeyCode::BackTab => {
                self.field = (self.field + 4) % 5;
            }
            KeyCode::Enter => return Some(true),
            code => {
                let (editor, limit) = self.active_editor();
                let current_len = editor.text().len();
                if !matches!(code, KeyCode::Char(_)) || current_len < limit {
                    edit(editor, code);
                }
            }
        }
        None
    }

    pub(crate) fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.is_empty() {
            return;
        }
        let accent = Style::default().fg(theme.accent);
        let text = Style::default().fg(theme.text);
        let dim = Style::default().fg(theme.dim);

        let page_num = self.target.page_index + 1;
        let page_ctx = match self.page_count {
            Some(count) => format!("File page {page_num} of {count}"),
            None => format!("File page {page_num}"),
        };
        let hyphen_hint = if self.raw_quote.is_some() {
            if self.strip_discretionary_hyphens {
                " · Ctrl-H Keep line-end hyphens"
            } else {
                " · Ctrl-H Remove line-end hyphens"
            }
        } else {
            ""
        };

        let [head, ctx, body, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .areas(area);

        frame.render_widget(Paragraph::new(self.heading).style(accent), head);
        frame.render_widget(Paragraph::new(page_ctx).style(dim), ctx);

        let fields: [Rect; 5] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Min(2),
        ])
        .areas(body);

        let specs: [(&str, usize); 5] = [
            ("Note", 0),
            ("Quote", 1),
            ("Title", 2),
            ("Author / credits", 3),
            ("PDF page label", 4),
        ];

        for ((label, idx), slot) in specs.into_iter().zip(fields) {
            let [lbl_area, ed_area] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(slot);
            let focused = self.field == idx;
            let lbl_style = if focused { accent } else { dim };
            frame.render_widget(Paragraph::new(label).style(lbl_style), lbl_area);
            let editor = match idx {
                0 => &mut self.note,
                1 => &mut self.quote,
                2 => &mut self.title,
                3 => &mut self.credits,
                _ => &mut self.page_label,
            };
            draw_draft(frame, editor, ed_area, text, focused);
        }

        frame.render_widget(
            Paragraph::new(format!(
                "Tab Next field · Enter/Ctrl-S Save{hyphen_hint} · Esc Cancel"
            ))
            .style(dim)
            .wrap(Wrap { trim: true }),
            foot,
        );
    }
}

/// Active explicit reattach session when a Brain note's PDF hash differs from
/// the edition's current PDF attachment. The old reference stays untouched
/// until the writer confirms.
#[derive(Clone, Debug)]
pub(crate) struct ReattachPending {
    pub node: NodeId,
    pub user_note: String,
    pub old_reference: PdfSourceReference,
}

/// Pending Brain **Open source** target while the PDF worker opens the page.
#[derive(Clone, Debug)]
pub(crate) struct PendingRestore {
    pub reference: PdfSourceReference,
}

/// Build styled lines for Fitted text showing active selection, caret, and saved
/// Brain highlight marks on the current page.
pub(super) fn styled_fitted_lines<'a>(
    mapped: &MappedPage,
    selection: Option<TextSelection>,
    mark_ranges: &[(usize, usize)],
    theme: &Theme,
) -> Vec<Line<'a>> {
    let normal = Style::default().fg(theme.text);
    let sel_style = Style::default().fg(theme.text).bg(theme.sel);
    let mark_style = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::UNDERLINED);
    let caret_style = Style::default()
        .fg(theme.text)
        .bg(theme.accent)
        .add_modifier(Modifier::BOLD);

    let sel_range = selection.map(TextSelection::range);
    let caret = selection.map(|s| s.focus);

    let mut lines = Vec::new();
    let mut spans: Vec<Span<'a>> = Vec::new();
    let mut run_text = String::new();
    let mut run_style = normal;

    let flush = |spans: &mut Vec<Span<'a>>, text: &mut String, style: Style| {
        if !text.is_empty() {
            spans.push(Span::styled(std::mem::take(text), style));
        }
    };

    for (idx, item) in mapped.chars.iter().enumerate() {
        if item.ch == '\n' {
            if caret == Some(idx) {
                flush(&mut spans, &mut run_text, run_style);
                spans.push(Span::styled(" ", caret_style));
            } else {
                flush(&mut spans, &mut run_text, run_style);
            }
            lines.push(Line::from(std::mem::take(&mut spans)));
            run_style = normal;
            continue;
        }
        let in_sel = sel_range.is_some_and(|(s, e)| idx >= s && idx < e);
        let in_mark = mark_ranges.iter().any(|&(s, e)| idx >= s && idx < e);
        let style = if caret == Some(idx) && sel_range.is_some_and(|(s, e)| s == e) {
            caret_style
        } else if in_sel {
            sel_style
        } else if in_mark {
            mark_style
        } else {
            normal
        };
        if style != run_style {
            flush(&mut spans, &mut run_text, run_style);
            run_style = style;
        }
        run_text.push(item.ch);
    }
    flush(&mut spans, &mut run_text, run_style);
    if caret == Some(mapped.chars.len()) {
        spans.push(Span::styled(" ", caret_style));
    }
    lines.push(Line::from(spans));
    lines
}

pub(super) fn edition_credits(edition: &Edition) -> String {
    let Some(authors) = edition.bibliography.get("author") else {
        return String::new();
    };
    match authors {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                if let Some(s) = item.as_str() {
                    return Some(s.to_owned());
                }
                let given = item.get("given").and_then(|v| v.as_str()).unwrap_or("");
                let family = item.get("family").and_then(|v| v.as_str()).unwrap_or("");
                let literal = item.get("literal").and_then(|v| v.as_str()).unwrap_or("");
                if !literal.is_empty() {
                    Some(literal.to_owned())
                } else {
                    let combined = format!("{given} {family}").trim().to_owned();
                    (!combined.is_empty()).then_some(combined)
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// Move a character index vertically by one line in `mapped.chars`.
pub(super) fn move_vertical(mapped: &MappedPage, pos: usize, down: bool) -> usize {
    let mut line_starts = vec![0usize];
    for (idx, item) in mapped.chars.iter().enumerate() {
        if item.ch == '\n' {
            line_starts.push(idx + 1);
        }
    }
    let cur_line = line_starts
        .partition_point(|&start| start <= pos)
        .saturating_sub(1);
    let col = pos.saturating_sub(line_starts[cur_line]);
    let next_line = if down {
        (cur_line + 1).min(line_starts.len().saturating_sub(1))
    } else {
        cur_line.saturating_sub(1)
    };
    let line_start = line_starts[next_line];
    let line_end = line_starts
        .get(next_line + 1)
        .map_or(mapped.chars.len(), |&next| next.saturating_sub(1));
    (line_start + col).min(line_end)
}

pub(super) fn mark_ranges_for_page(
    mapped: &MappedPage,
    marks: &[IndexedPdfReference],
) -> Vec<(usize, usize)> {
    marks
        .iter()
        .filter_map(|item| mapped.resolve_mark_range(&item.reference))
        .collect()
}
