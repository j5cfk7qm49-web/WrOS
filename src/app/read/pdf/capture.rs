//! PDF highlights, Brain capture form, saved page marks, and reattach workflow.

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, EditionKey};
use grimoire_brain::model::{NodeId, Place};
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, AnchorResolution, CharSpan, IndexedPdfReference, MAX_CHAR_SPANS,
    MAX_CONTEXT_BYTES, MAX_CREDITS_BYTES, MAX_EXACT_QUOTE_BYTES, MAX_HIGHLIGHT_RECTS,
    MAX_LABEL_BYTES, MAX_QUOTE_BYTES, MAX_TITLE_BYTES, PageChar, PdfHighlightAnchor, PdfRect,
    PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION, TEXT_LAYER_VERSION,
    compose_note_body, resolve_anchor,
};
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Paragraph, Wrap};

use crate::app::outline::draw_draft;
use crate::app::read::epub::edit;
use crate::pdf_reader::{FittedText, PageFacts, PageTextLayer, Rect as HelperRect, UnitKind};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SnapshotError {
    Empty,
    TooManySpans { count: usize, limit: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SelectionSnapshot {
    pub range: (usize, usize),
    pub raw_quote: String,
    pub dehyphenated_quote: String,
    pub has_discretionary_hyphen: bool,
    pub discretionary_offsets: Vec<usize>,
    pub exact_quote: String,
    pub prefix: String,
    pub suffix: String,
    pub char_span: Option<CharSpan>,
    pub char_spans: Vec<CharSpan>,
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
    pub(super) fn from_fitted(
        facts: &PageFacts,
        layer: &PageTextLayer,
        fitted: &FittedText,
    ) -> Self {
        let crop = to_pdf_rect(layer.crop);
        let chars = fitted
            .units
            .iter()
            .map(|unit| {
                let is_break = unit.kind == UnitKind::LineBreak;
                let bounds = if is_break {
                    None
                } else {
                    unit.glyph_index
                        .and_then(|idx| layer.glyphs.get(idx)?.bounds)
                        .map(to_pdf_rect)
                };
                MappedChar {
                    ch: unit.ch,
                    offset: unit.source_offset.unwrap_or(0),
                    bounds,
                    discretionary_hyphen: unit.kind == UnitKind::LineEndHyphen,
                }
            })
            .collect();
        Self {
            crop,
            rotation: (facts.rotation % 4) * 90,
            chars,
        }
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

    pub(super) fn selection_snapshot(
        &self,
        sel: TextSelection,
        source_spans: &[(u32, u32)],
    ) -> Result<SelectionSnapshot, SnapshotError> {
        let (start, end) = sel.range();
        if start >= end || end > self.chars.len() {
            return Err(SnapshotError::Empty);
        }
        let slice = &self.chars[start..end];
        let mut raw_quote = String::new();
        let mut dehyphenated_quote = String::new();
        let mut has_discretionary_hyphen = false;
        let mut discretionary_offsets = Vec::new();
        for item in slice {
            let offset = raw_quote.len();
            raw_quote.push(item.ch);
            if item.discretionary_hyphen {
                has_discretionary_hyphen = true;
                discretionary_offsets.push(offset);
            } else {
                dehyphenated_quote.push(item.ch);
            }
        }
        if raw_quote.trim().is_empty() {
            return Err(SnapshotError::Empty);
        }

        let exact_quote = truncate_utf8(&raw_quote, MAX_EXACT_QUOTE_BYTES);
        let prefix = collect_prefix(&self.chars[..start], MAX_CONTEXT_BYTES);
        let suffix = collect_suffix(&self.chars[end..], MAX_CONTEXT_BYTES);

        let resolved_spans: Vec<CharSpan> = source_spans
            .iter()
            .filter_map(|&(s, e)| {
                let end_off = e.checked_add(1)?;
                (s < end_off).then_some(CharSpan {
                    start: s,
                    end: end_off,
                })
            })
            .collect();
        if resolved_spans.len() > MAX_CHAR_SPANS {
            return Err(SnapshotError::TooManySpans {
                count: resolved_spans.len(),
                limit: MAX_CHAR_SPANS,
            });
        }
        let (char_span, char_spans) = match resolved_spans.as_slice() {
            [] => (None, Vec::new()),
            [single] => (Some(*single), Vec::new()),
            _ => (None, resolved_spans),
        };

        let rects = build_crop_relative_rects(slice, self.crop);

        Ok(SelectionSnapshot {
            range: (start, end),
            raw_quote,
            dehyphenated_quote,
            has_discretionary_hyphen,
            discretionary_offsets,
            exact_quote,
            prefix,
            suffix,
            char_span,
            char_spans,
            rects,
            crop: self.crop,
            rotation: self.rotation,
        })
    }

    pub(super) fn resolve_mark_spans(
        &self,
        reference: &PdfSourceReference,
    ) -> Option<Vec<(u32, u32)>> {
        let anchor = reference.anchor.as_ref()?;
        let chars = self.page_chars();
        match resolve_anchor(anchor, self.crop, self.rotation, TEXT_LAYER_VERSION, &chars) {
            AnchorResolution::Restored { char_spans, .. }
            | AnchorResolution::Relocated { char_spans, .. }
                if !char_spans.is_empty() =>
            {
                Some(
                    char_spans
                        .into_iter()
                        .filter(|s| s.valid())
                        .map(|s| (s.start, s.end.saturating_sub(1)))
                        .collect(),
                )
            }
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

fn merge_rect_pairs(rects: &mut Vec<PdfRect>) {
    if rects.len() <= 1 {
        return;
    }
    let mut next = Vec::with_capacity(rects.len().div_ceil(2));
    {
        let mut iter = rects.drain(..);
        while let Some(mut first) = iter.next() {
            if let Some(second) = iter.next() {
                first.left = first.left.min(second.left);
                first.bottom = first.bottom.min(second.bottom);
                first.right = first.right.max(second.right);
                first.top = first.top.max(second.top);
            }
            next.push(first);
        }
    }
    *rects = next;
}

fn dehyphenated_prefix(
    raw_prefix: &str,
    full_raw: &str,
    full_dehyph: &str,
    discretionary_offsets: &[usize],
) -> String {
    if !discretionary_offsets.is_empty() {
        let mut out = String::with_capacity(raw_prefix.len());
        for (idx, ch) in raw_prefix.char_indices() {
            if discretionary_offsets.binary_search(&idx).is_err() {
                out.push(ch);
            }
        }
        return out;
    }
    if raw_prefix == full_raw {
        return full_dehyph.to_owned();
    }
    let mut out = String::with_capacity(raw_prefix.len());
    let mut dehyph_chars = full_dehyph.chars().peekable();
    for ch in raw_prefix.chars() {
        if dehyph_chars.peek() == Some(&ch) {
            out.push(ch);
            dehyph_chars.next();
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn fit_reattach_highlight(
    reference: &mut PdfSourceReference,
    snap: SelectionSnapshot,
) -> bool {
    let original_len = snap.raw_quote.len();
    let mut quote_str = truncate_utf8(&snap.raw_quote, MAX_QUOTE_BYTES);
    let mut anchor = Some(PdfHighlightAnchor {
        anchor_version: ANCHOR_VERSION,
        text_layer_version: TEXT_LAYER_VERSION,
        crop: snap.crop,
        rotation: snap.rotation,
        rects: snap.rects,
        char_span: snap.char_span,
        char_spans: snap.char_spans,
        exact_quote: snap.exact_quote,
        prefix: snap.prefix,
        suffix: snap.suffix,
    });
    if let Some(label) = reference.display.page_label.as_mut() {
        *label = truncate_utf8(label, MAX_LABEL_BYTES);
    }
    let page_label = reference.display.page_label.as_deref().unwrap_or("");
    let mut raw_quote = None;
    let mut dehyphenated_quote = None;
    fit_capture_to_record_budget(
        &reference.target,
        &reference.display.title,
        &reference.display.credits,
        page_label,
        reference.display.page_count,
        &mut quote_str,
        &mut raw_quote,
        &mut dehyphenated_quote,
        &[],
        &mut anchor,
    );
    let shortened = quote_str.len() < original_len;
    reference.display.quote = (!quote_str.trim().is_empty()).then_some(quote_str);
    reference.anchor = anchor;
    shortened
}

#[allow(clippy::too_many_arguments)]
fn fit_capture_to_record_budget(
    target: &PdfSourceTarget,
    title: &str,
    credits: &str,
    page_label: &str,
    page_count: Option<u32>,
    quote_str: &mut String,
    raw_quote: &mut Option<String>,
    dehyphenated_quote: &mut Option<String>,
    discretionary_offsets: &[usize],
    anchor: &mut Option<PdfHighlightAnchor>,
) {
    let fits_one = |q: &str, anc: Option<&PdfHighlightAnchor>| -> bool {
        let reference = PdfSourceReference {
            version: RECORD_VERSION,
            target: target.clone(),
            display: PdfSourceDisplay {
                title: title.trim().to_owned(),
                credits: credits.trim().to_owned(),
                page_label: (!page_label.trim().is_empty()).then(|| page_label.trim().to_owned()),
                page_count,
                quote: (!q.trim().is_empty()).then(|| q.to_owned()),
            },
            anchor: anc.cloned(),
        };
        !matches!(
            compose_note_body("", &reference),
            Err("PDF source record exceeds size limit")
        )
    };
    let fits_both = |q: &str, dehyph: Option<&str>, anc: Option<&PdfHighlightAnchor>| -> bool {
        fits_one(q, anc) && dehyph.is_none_or(|d| fits_one(d, anc))
    };

    if fits_both(quote_str, dehyphenated_quote.as_deref(), anchor.as_ref()) {
        return;
    }

    if let Some(anc) = anchor.as_mut() {
        while anc.rects.len() > 1 {
            merge_rect_pairs(&mut anc.rects);
            if fits_both(quote_str, dehyphenated_quote.as_deref(), Some(&*anc)) {
                return;
            }
        }
        if !anc.prefix.is_empty() || !anc.suffix.is_empty() {
            anc.prefix.clear();
            anc.suffix.clear();
            if fits_both(quote_str, dehyphenated_quote.as_deref(), Some(&*anc)) {
                return;
            }
        }
        while !anc.exact_quote.is_empty()
            && !fits_both(quote_str, dehyphenated_quote.as_deref(), Some(&*anc))
        {
            let next_len = anc.exact_quote.len() / 2;
            anc.exact_quote = truncate_utf8(&anc.exact_quote, next_len);
        }
        if fits_both(quote_str, dehyphenated_quote.as_deref(), Some(&*anc)) {
            return;
        }
    }

    let orig_raw = raw_quote.clone();
    let orig_dehyph = dehyphenated_quote.clone();
    while !quote_str.is_empty()
        && !fits_both(quote_str, dehyphenated_quote.as_deref(), anchor.as_ref())
    {
        let next_len = quote_str.len().saturating_sub(256).min(quote_str.len() / 2);
        *quote_str = truncate_utf8(quote_str, next_len);
        if let Some(raw) = raw_quote.as_mut() {
            *raw = quote_str.clone();
        }
        if let (Some(dehyph), Some(full_raw), Some(full_dehyph)) = (
            dehyphenated_quote.as_mut(),
            orig_raw.as_deref(),
            orig_dehyph.as_deref(),
        ) {
            *dehyph = dehyphenated_prefix(quote_str, full_raw, full_dehyph, discretionary_offsets);
        }
    }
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

/// What a form's fields say now that they didn't when it opened.
pub(crate) fn typed_since(now: [String; 5], given: &[String; 5]) -> Option<String> {
    let typed = now.into_iter().zip(given);
    let typed: Vec<_> = typed
        .filter(|(now, given)| now != *given && !now.trim().is_empty())
        .map(|(now, _)| now)
        .collect();
    (!typed.is_empty()).then(|| typed.join("\n\n"))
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
    /// The fields as the form opened with them.
    given: [String; 5],
}

impl CaptureForm {
    pub(crate) fn for_new_capture(
        target: PdfSourceTarget,
        edition: Option<&Edition>,
        fallback_title: &str,
        page_count: Option<u32>,
        page_label: Option<&str>,
        selection: Option<SelectionSnapshot>,
        highlight_only: bool,
    ) -> Self {
        let title_str = truncate_utf8(
            edition
                .map(Edition::title)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(fallback_title),
            MAX_TITLE_BYTES,
        );
        let credits_str = truncate_utf8(
            &edition.map(edition_credits).unwrap_or_default(),
            MAX_CREDITS_BYTES,
        );
        let label_str = page_label
            .map(|s| truncate_utf8(s, MAX_LABEL_BYTES))
            .unwrap_or_default();

        let (
            mut quote_str,
            mut raw_quote,
            mut dehyphenated_quote,
            discretionary_offsets,
            mut anchor,
        ) = match selection {
            Some(snap) => {
                let quote_str = truncate_utf8(&snap.raw_quote, MAX_QUOTE_BYTES);
                let raw = snap.has_discretionary_hyphen.then(|| quote_str.clone());
                let dehyph = snap.has_discretionary_hyphen.then(|| {
                    dehyphenated_prefix(
                        &quote_str,
                        &snap.raw_quote,
                        &snap.dehyphenated_quote,
                        &snap.discretionary_offsets,
                    )
                });
                let anchor = PdfHighlightAnchor {
                    anchor_version: ANCHOR_VERSION,
                    text_layer_version: TEXT_LAYER_VERSION,
                    crop: snap.crop,
                    rotation: snap.rotation,
                    rects: snap.rects,
                    char_span: snap.char_span,
                    char_spans: snap.char_spans,
                    exact_quote: snap.exact_quote,
                    prefix: snap.prefix,
                    suffix: snap.suffix,
                };
                (
                    quote_str,
                    raw,
                    dehyph,
                    snap.discretionary_offsets,
                    Some(anchor),
                )
            }
            None => (String::new(), None, None, Vec::new(), None),
        };

        fit_capture_to_record_budget(
            &target,
            &title_str,
            &credits_str,
            &label_str,
            page_count,
            &mut quote_str,
            &mut raw_quote,
            &mut dehyphenated_quote,
            &discretionary_offsets,
            &mut anchor,
        );

        let mut note = Editor::from_text("");
        note.scene_end();
        let mut quote = Editor::from_text(&quote_str);
        quote.scene_end();
        let mut title = Editor::from_text(&title_str);
        title.scene_end();
        let mut credits = Editor::from_text(&credits_str);
        credits.scene_end();
        let mut label_ed = Editor::from_text(&label_str);
        label_ed.scene_end();

        let mut form = Self {
            existing_node: None,
            target,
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
            given: Default::default(),
        };
        form.given = form.texts();
        form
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
        let mut form = Self {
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
            given: Default::default(),
        };
        form.given = form.texts();
        form
    }

    fn texts(&self) -> [String; 5] {
        [
            &self.note,
            &self.quote,
            &self.title,
            &self.credits,
            &self.page_label,
        ]
        .map(Editor::text)
    }

    /// The words typed here that aren't saved.
    pub(crate) fn unsaved(&self) -> Option<String> {
        typed_since(self.texts(), &self.given)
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

    pub(crate) fn can_toggle_discretionary_hyphens(&self) -> bool {
        let (Some(raw), Some(dehyph)) = (&self.raw_quote, &self.dehyphenated_quote) else {
            return false;
        };
        let expected = if self.strip_discretionary_hyphens {
            dehyph
        } else {
            raw
        };
        self.quote.text() == *expected
    }

    pub(crate) fn toggle_discretionary_hyphens(&mut self) -> bool {
        if !self.can_toggle_discretionary_hyphens() {
            return false;
        }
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
                let allowed = match code {
                    KeyCode::Char(ch) => editor.text().len() + ch.len_utf8() <= limit,
                    _ => true,
                };
                if allowed {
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
        let hyphen_hint = if self.can_toggle_discretionary_hyphens() {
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
    #[allow(dead_code)]
    pub user_note: String,
    pub old_reference: PdfSourceReference,
}

/// Pending Brain **Open source** target while the PDF worker opens the page.
#[derive(Clone, Debug)]
pub(crate) struct PendingRestore {
    pub reference: PdfSourceReference,
}

pub(crate) fn edition_credits(edition: &Edition) -> String {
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

pub(super) fn mark_ranges_for_page(
    mapped: &MappedPage,
    fitted: &FittedText,
    marks: &[IndexedPdfReference],
) -> Vec<(usize, usize)> {
    marks
        .iter()
        .filter_map(|item| mapped.resolve_mark_spans(&item.reference))
        .flat_map(|spans| fitted.fitted_ranges_for_source_spans(&spans))
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use grimoire_brain::library::{Edition, bibliography_for_work};
    use grimoire_brain::model::Builtin;
    use grimoire_brain::pdf_reference::parse_note_body;

    use super::*;
    use crate::pdf_reader::{Glyph, Rect as PdfHelperRect};

    fn two_column_fixture() -> (PageFacts, PageTextLayer, FittedText) {
        let crop = PdfHelperRect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: Some("1".into()),
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        let mut push_line = |text: &str, x0: f32, y0: f32, newline: bool| {
            for (i, ch) in text.chars().enumerate() {
                let left = x0 + (i as f32) * 8.0;
                glyphs.push(Glyph {
                    offset,
                    value: ch,
                    bounds: Some(PdfHelperRect {
                        left,
                        bottom: y0,
                        right: left + 7.0,
                        top: y0 + 12.0,
                    }),
                    generated: false,
                });
                offset += 1;
            }
            if newline {
                glyphs.push(Glyph {
                    offset,
                    value: '\n',
                    bounds: None,
                    generated: true,
                });
                offset += 1;
            }
        };
        push_line("Left one.", 50.0, 700.0, true);
        push_line("Right one.", 350.0, 700.0, true);
        push_line("Left two.", 50.0, 680.0, true);
        push_line("Right two.", 350.0, 680.0, false);

        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        (facts, layer, fitted)
    }

    #[test]
    fn two_column_selection_quotes_saves_to_brain_and_highlights_only_left_column() {
        let (facts, layer, fitted) = two_column_fixture();
        assert_eq!(
            fitted.text,
            "Left one.\nLeft two.\n\nRight one.\nRight two."
        );
        let l1_l2_len = "Left one.\nLeft two.".chars().count();
        let spans = fitted.source_spans(0, l1_l2_len);
        assert_eq!(spans, vec![(0, 8), (21, 29)]);

        let mapped = MappedPage::from_fitted(&facts, &layer, &fitted);
        let snap = mapped
            .selection_snapshot(
                TextSelection {
                    anchor: 0,
                    focus: l1_l2_len,
                },
                &spans,
            )
            .expect("valid snapshot");
        assert_eq!(snap.raw_quote, "Left one.\nLeft two.");
        assert!(!snap.raw_quote.contains("Right one."));
        assert_eq!(snap.exact_quote, "Left one.\nLeft two.");
        assert_eq!(snap.char_span, None);
        assert_eq!(
            snap.char_spans,
            vec![
                CharSpan { start: 0, end: 9 },
                CharSpan { start: 21, end: 30 },
            ]
        );
        assert!(!snap.rects.is_empty());
        assert!(snap.rects.iter().all(|r| r.right < 200.0));

        // Save to Brain and verify persisted note and page marks exclude R1.
        let dir = tempfile::tempdir().expect("tempdir");
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .expect("open library");
        let edition = brain
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Two Column Essay", &[]),
                    1_700_000_000,
                ),
            )
            .expect("create work");
        let today = brain
            .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 11).expect("date"))
            .expect("today");
        let hash = "d".repeat(64);
        let form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition,
                media_sha256: hash.clone(),
                page_index: 0,
            },
            None,
            "Two Column Essay",
            Some(1),
            Some("1"),
            Some(snap),
            true,
        );
        let node = form
            .save(
                &mut brain,
                Place {
                    parent: Some(today),
                    after: None,
                },
            )
            .expect("save highlight");

        let body = brain.note(node).expect("read note").expect("note exists");
        let grimoire_brain::pdf_reference::ParsedNote::Valid {
            visible_text,
            reference,
            ..
        } = parse_note_body(&body)
        else {
            panic!("expected valid PDF source note");
        };
        assert_eq!(visible_text, "> Left one.\n> Left two.");
        assert!(!visible_text.contains("Right one."));
        assert_eq!(
            reference.display.quote.as_deref(),
            Some("Left one.\nLeft two.")
        );
        assert_eq!(
            reference.anchor.as_ref().map(|a| a.exact_quote.as_str()),
            Some("Left one.\nLeft two.")
        );

        let marks = brain.pdf_references_for_page(&hash, 0).expect("page marks");
        assert_eq!(marks.len(), 1);
        let mark_ranges = mark_ranges_for_page(&mapped, &fitted, &marks);
        assert_eq!(mark_ranges, vec![(0, l1_l2_len)]);
        assert_eq!(
            fitted.copy_span(mark_ranges[0].0, mark_ranges[0].1),
            "Left one.\nLeft two."
        );
    }

    #[test]
    fn contiguous_selection_and_pre_change_v1_highlight_reopen_cleanly() {
        let (facts, layer, fitted) = two_column_fixture();
        let mapped = MappedPage::from_fitted(&facts, &layer, &fitted);
        let l1_len = "Left one.".chars().count();
        let spans = fitted.source_spans(0, l1_len);
        assert_eq!(spans, vec![(0, 8)]);

        let snap = mapped
            .selection_snapshot(
                TextSelection {
                    anchor: 0,
                    focus: l1_len,
                },
                &spans,
            )
            .expect("contiguous snapshot");
        assert_eq!(snap.char_span, Some(CharSpan { start: 0, end: 9 }));
        assert!(snap.char_spans.is_empty());

        let dir = tempfile::tempdir().expect("tempdir");
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .expect("open library");
        let edition = brain
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Legacy Highlight", &[]),
                    1_700_000_000,
                ),
            )
            .expect("create work");
        let today = brain
            .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 11).expect("date"))
            .expect("today");
        let hash = "e".repeat(64);

        let form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition,
                media_sha256: hash.clone(),
                page_index: 0,
            },
            None,
            "Legacy Highlight",
            Some(1),
            Some("1"),
            Some(snap),
            true,
        );
        let node = form
            .save(
                &mut brain,
                Place {
                    parent: Some(today),
                    after: None,
                },
            )
            .expect("save legacy-format contiguous highlight");
        let body = brain.note(node).expect("read note").expect("note exists");
        assert!(!body.contains("char_spans"));
        assert!(matches!(
            parse_note_body(&body),
            grimoire_brain::pdf_reference::ParsedNote::Valid { .. }
        ));

        let marks = brain.pdf_references_for_page(&hash, 0).expect("page marks");
        assert_eq!(marks.len(), 1);
        let mark_ranges = mark_ranges_for_page(&mapped, &fitted, &marks);
        assert_eq!(mark_ranges, vec![(0, l1_len)]);
    }

    #[test]
    fn rc36_cr249_033_handle_key_counts_incoming_utf8_bytes() {
        let mut form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition: EditionKey {
                    work: NodeId::Note(grimoire_brain::model::OpId {
                        clock: 1,
                        device: 1,
                    }),
                    edition: grimoire_brain::model::OpId {
                        clock: 2,
                        device: 1,
                    },
                },
                media_sha256: "a".repeat(64),
                page_index: 0,
            },
            None,
            "Book",
            Some(1),
            Some("1"),
            None,
            false,
        );
        form.field = 1; // Quote
        form.quote = Editor::from_text(&"a".repeat(MAX_QUOTE_BYTES - 1));
        form.quote.scene_end();
        assert_eq!(form.quote.text().len(), MAX_QUOTE_BYTES - 1);

        // A 2-byte UTF-8 character would push Quote to MAX_QUOTE_BYTES + 1 and must be rejected.
        form.handle_key(KeyEvent::new(KeyCode::Char('é'), KeyModifiers::NONE));
        assert_eq!(form.quote.text().len(), MAX_QUOTE_BYTES - 1);

        // A 1-byte ASCII character still fits exactly.
        form.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
        assert_eq!(form.quote.text().len(), MAX_QUOTE_BYTES);
    }

    #[test]
    fn rc36_cr249_032_toggle_hyphens_preserves_manual_quote_edits() {
        let snap = SelectionSnapshot {
            range: (0, 12),
            raw_quote: "line-\nbreak".into(),
            dehyphenated_quote: "linebreak".into(),
            has_discretionary_hyphen: true,
            discretionary_offsets: Vec::new(),
            exact_quote: "line-\nbreak".into(),
            prefix: String::new(),
            suffix: String::new(),
            char_span: Some(CharSpan { start: 0, end: 11 }),
            char_spans: Vec::new(),
            rects: Vec::new(),
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 100.0,
                top: 100.0,
            },
            rotation: 0,
        };
        let mut form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition: EditionKey {
                    work: NodeId::Note(grimoire_brain::model::OpId {
                        clock: 1,
                        device: 1,
                    }),
                    edition: grimoire_brain::model::OpId {
                        clock: 2,
                        device: 1,
                    },
                },
                media_sha256: "b".repeat(64),
                page_index: 0,
            },
            None,
            "Book",
            Some(1),
            Some("1"),
            Some(snap),
            false,
        );
        // Before manual edits, toggling works both ways.
        assert!(form.toggle_discretionary_hyphens());
        assert_eq!(form.quote.text(), "linebreak");
        assert!(form.toggle_discretionary_hyphens());
        assert_eq!(form.quote.text(), "line-\nbreak");

        // After the writer edits Quote, Ctrl-H must not discard their edit.
        form.field = 1;
        form.handle_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        assert_eq!(form.quote.text(), "line-\nbreak!");
        assert!(!form.toggle_discretionary_hyphens());
        assert_eq!(form.quote.text(), "line-\nbreak!");
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_075_large_split_selection_fits_record_budget_and_preserves_quote() {
        let lines: Vec<String> = (0..MAX_CHAR_SPANS)
            .map(|i| format!("Left column line {i:02} with forty ascii ch!"))
            .collect();
        let full_quote = lines.join("\n");
        assert!(full_quote.len() > 2500);
        let spans: Vec<CharSpan> = (0..MAX_CHAR_SPANS as u32)
            .map(|i| CharSpan {
                start: i * 100,
                end: i * 100 + 40,
            })
            .collect();
        let rects: Vec<PdfRect> = (0..MAX_HIGHLIGHT_RECTS)
            .map(|i| PdfRect {
                left: 50.125,
                bottom: 700.25 - (i as f32) * 10.0,
                right: 260.875,
                top: 709.75 - (i as f32) * 10.0,
            })
            .collect();
        let snap = SelectionSnapshot {
            range: (0, full_quote.len()),
            raw_quote: full_quote.clone(),
            dehyphenated_quote: full_quote.clone(),
            has_discretionary_hyphen: false,
            discretionary_offsets: Vec::new(),
            exact_quote: truncate_utf8(&full_quote, MAX_EXACT_QUOTE_BYTES),
            prefix: "p".repeat(MAX_CONTEXT_BYTES),
            suffix: "s".repeat(MAX_CONTEXT_BYTES),
            char_span: None,
            char_spans: spans,
            rects,
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 600.0,
                top: 800.0,
            },
            rotation: 0,
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let mut brain =
            PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
                .expect("open library");
        let edition = brain
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Dense Two-Column Book", &[]),
                    1_700_000_000,
                ),
            )
            .expect("create work");
        let today = brain
            .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 11).expect("date"))
            .expect("today");

        let form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition,
                media_sha256: "f".repeat(64),
                page_index: 0,
            },
            None,
            "Dense Two-Column Book",
            Some(10),
            Some("1"),
            Some(snap),
            true,
        );
        assert_eq!(form.quote.text(), full_quote);
        let node = form
            .save(
                &mut brain,
                Place {
                    parent: Some(today),
                    after: None,
                },
            )
            .expect("budgeted capture must save cleanly");
        let body = brain.note(node).expect("read note").expect("note exists");
        assert!(matches!(
            parse_note_body(&body),
            grimoire_brain::pdf_reference::ParsedNote::Valid { .. }
        ));
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_074_selection_snapshot_distinguishes_span_limit_from_empty() {
        let (facts, layer, fitted) = two_column_fixture();
        let mapped = MappedPage::from_fitted(&facts, &layer, &fitted);
        let l1_len = "Left one.".chars().count();

        // Empty selection returns SnapshotError::Empty.
        assert_eq!(
            mapped.selection_snapshot(
                TextSelection {
                    anchor: 0,
                    focus: 0
                },
                &[]
            ),
            Err(SnapshotError::Empty)
        );

        // Nonempty selection with 65 spans returns SnapshotError::TooManySpans.
        let too_many: Vec<(u32, u32)> = (0..=MAX_CHAR_SPANS as u32)
            .map(|i| (i * 10, i * 10 + 4))
            .collect();
        assert_eq!(
            mapped.selection_snapshot(
                TextSelection {
                    anchor: 0,
                    focus: l1_len,
                },
                &too_many,
            ),
            Err(SnapshotError::TooManySpans {
                count: MAX_CHAR_SPANS + 1,
                limit: MAX_CHAR_SPANS,
            })
        );
    }

    #[test]
    fn rc36_cr256_4952765734_control_char_in_credits_does_not_wipe_selection() {
        let mut bib = serde_json::Map::new();
        bib.insert("title".into(), serde_json::json!("Sample Book"));
        bib.insert(
            "author".into(),
            serde_json::json!([{"literal": "Ada\nLovelace"}]),
        );
        let edition = Edition::new(bib, 0);
        let snap = SelectionSnapshot {
            range: (0, 22),
            raw_quote: "Keep this valid quote.".into(),
            dehyphenated_quote: "Keep this valid quote.".into(),
            has_discretionary_hyphen: false,
            discretionary_offsets: Vec::new(),
            exact_quote: "Keep this valid quote.".into(),
            prefix: "before ".into(),
            suffix: " after".into(),
            char_span: Some(CharSpan { start: 0, end: 22 }),
            char_spans: Vec::new(),
            rects: vec![PdfRect {
                left: 10.0,
                bottom: 10.0,
                right: 90.0,
                top: 22.0,
            }],
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 200.0,
                top: 200.0,
            },
            rotation: 0,
        };
        let form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition: EditionKey {
                    work: NodeId::Note(grimoire_brain::model::OpId {
                        clock: 1,
                        device: 1,
                    }),
                    edition: grimoire_brain::model::OpId {
                        clock: 2,
                        device: 1,
                    },
                },
                media_sha256: "a".repeat(64),
                page_index: 0,
            },
            Some(&edition),
            "Sample Book",
            Some(1),
            Some("1"),
            Some(snap),
            false,
        );
        assert_eq!(form.quote.text(), "Keep this valid quote.");
        let anchor = form.anchor.as_ref().expect("anchor preserved");
        assert_eq!(anchor.exact_quote, "Keep this valid quote.");
        assert_eq!(anchor.prefix, "before ");
        assert_eq!(anchor.suffix, " after");
    }

    #[test]
    fn rc36_cr256_4952765749_ctrl_h_after_budget_fit_does_not_reveal_past_cut() {
        // Build a quote with many discretionary hyphens followed by a distinct tail marker
        // ("TAIL_SHOULD_NOT_APPEAR") that gets truncated away during record-budget fitting.
        let mut raw = String::new();
        let mut dehyph = String::new();
        let mut offsets = Vec::new();
        for _ in 0..450 {
            raw.push_str("word");
            dehyph.push_str("word");
            offsets.push(raw.len());
            raw.push('-');
            offsets.push(raw.len());
            raw.push('\n');
            raw.push_str("part ");
            dehyph.push_str("part ");
        }
        // Make raw exceed MAX_QUOTE_BYTES or record budget, with a distinct tail.
        let tail = " TAIL_SHOULD_NOT_APPEAR";
        raw.push_str(tail);
        dehyph.push_str(tail);

        // Use a large title/credits and many char_spans so record budget forces quote truncation.
        let spans: Vec<CharSpan> = (0..60)
            .map(|i| CharSpan {
                start: i * 10,
                end: i * 10 + 5,
            })
            .collect();
        let snap = SelectionSnapshot {
            range: (0, raw.len()),
            raw_quote: raw.clone(),
            dehyphenated_quote: dehyph,
            has_discretionary_hyphen: true,
            discretionary_offsets: offsets,
            exact_quote: truncate_utf8(&raw, MAX_EXACT_QUOTE_BYTES),
            prefix: String::new(),
            suffix: String::new(),
            char_span: None,
            char_spans: spans,
            rects: vec![PdfRect {
                left: 10.0,
                bottom: 10.0,
                right: 100.0,
                top: 22.0,
            }],
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 200.0,
                top: 200.0,
            },
            rotation: 0,
        };
        let mut bib = serde_json::Map::new();
        bib.insert("title".into(), serde_json::json!("A".repeat(200)));
        bib.insert(
            "author".into(),
            serde_json::json!([{"literal": "B".repeat(200)}]),
        );
        let edition = Edition::new(bib, 0);
        let mut form = CaptureForm::for_new_capture(
            PdfSourceTarget {
                edition: EditionKey {
                    work: NodeId::Note(grimoire_brain::model::OpId {
                        clock: 1,
                        device: 1,
                    }),
                    edition: grimoire_brain::model::OpId {
                        clock: 2,
                        device: 1,
                    },
                },
                media_sha256: "d".repeat(64),
                page_index: 0,
            },
            Some(&edition),
            "Fallback",
            Some(10),
            Some("1"),
            Some(snap),
            false,
        );
        // Raw quote must have been shortened so the tail is not present.
        assert!(
            !form.quote.text().contains("TAIL_SHOULD_NOT_APPEAR"),
            "fitted raw quote should drop the tail"
        );
        // Toggling Ctrl-H must NOT reveal text past the fitted raw cut.
        assert!(form.toggle_discretionary_hyphens());
        assert!(
            !form.quote.text().contains("TAIL_SHOULD_NOT_APPEAR"),
            "Ctrl-H must not reveal source text past the fitted cut"
        );
        // And the toggled quote must still fit the record budget cleanly.
        let (_, reference) = form.build_reference();
        assert!(compose_note_body("", &reference).is_ok());
    }
}
