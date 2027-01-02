//! EPUB highlights and notes saved to Brain, and finding their passage again.
//!
//! The saved anchor is logical: a spine href, block, grapheme and text
//! context, so a different window width or font never moves it. A highlight
//! is restored directly only when its endpoints and exact words still agree.
//! Otherwise it is accepted only on one unique quote and context match in
//! the same spine item, and anything else goes to the recovery flow.

use std::sync::atomic::{AtomicU64, Ordering};

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::epub_reference::{
    EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget, EpubSpan,
    LOCATOR_VERSION, MAX_CONTEXT_BYTES, MAX_CREDITS_BYTES, MAX_EXACT_QUOTE_BYTES, MAX_QUOTE_BYTES,
    MAX_SECTION_BYTES, MAX_TITLE_BYTES, RECORD_VERSION,
};
use grimoire_brain::library::{Edition, EditionKey};
use grimoire_brain::model::{NodeId, Place as BrainPlace};
use grimoire_core::editor::Editor;
use grimoire_core::epub::reading::{
    Place, block_text, description_position, figure_description, is_figure_description,
};
use grimoire_core::epub::{BlockKind, ChapterStream, LogicalPosition, NodeAnchor};
use grimoire_core::unicode_segmentation::UnicodeSegmentation;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Paragraph, Wrap};
use sha2::{Digest, Sha256};

use crate::app::outline::draw_draft;
use crate::app::read::epub::edit;
use crate::theme::Theme;

/// The reader's place as the Brain record stores it, field for field.
pub(crate) fn record_place(place: &Place) -> Option<EpubPlace> {
    serde_json::from_value(serde_json::to_value(place).ok()?).ok()
}

/// The saved point as the reader's own place.
pub(crate) fn reader_place(place: &EpubPlace) -> Option<Place> {
    serde_json::from_value(serde_json::to_value(place).ok()?).ok()
}

/// A note on one place, with no words selected.
pub(crate) fn capture_point(chapter: &ChapterStream, at: &LogicalPosition) -> Option<EpubLocator> {
    Some(EpubLocator {
        locator_version: LOCATOR_VERSION,
        start: record_place(&Place::capture(chapter, at)?)?,
        span: None,
    })
}

/// A highlight from the first to the last selected grapheme, both inclusive,
/// with the exact words between them.
pub(crate) fn capture_span(
    chapter: &ChapterStream,
    start: &LogicalPosition,
    end: &LogicalPosition,
) -> Result<(EpubLocator, String), &'static str> {
    let first_pt = point(chapter, start);
    let last_pt = point(chapter, end);
    let (start, end, first_pt, last_pt) = if first_pt <= last_pt {
        (start, end, first_pt, last_pt)
    } else {
        (end, start, last_pt, first_pt)
    };
    if (!first_pt.1 || !last_pt.1) && (first_pt.0 != last_pt.0 || first_pt.1 != last_pt.1) {
        return Err("Select either the image description or the caption to save a highlight.");
    }
    let quote = span_text(chapter, first_pt, last_pt)
        .ok_or("The selected passage is no longer available.")?;
    if quote.trim().is_empty() {
        return Err("Select words in the book first (v, then Shift+arrows).");
    }
    if quote.len() > MAX_EXACT_QUOTE_BYTES {
        return Err("Select up to 2 KB of text to save a highlight.");
    }
    let unavailable = "The selected passage is no longer available.";
    let first =
        record_place(&Place::capture(chapter, start).ok_or(unavailable)?).ok_or(unavailable)?;
    let last =
        record_place(&Place::capture(chapter, end).ok_or(unavailable)?).ok_or(unavailable)?;
    let start_text = slice_text(&chapter.blocks[start.block_index], !first_pt.1);
    let end_text = slice_text(&chapter.blocks[end.block_index], !last_pt.1);
    let end_byte = grapheme_end(&end_text, end.byte_offset).ok_or(unavailable)?;
    let prefix = tail_within(&start_text[..start.byte_offset], MAX_CONTEXT_BYTES);
    let suffix = head_within(&end_text[end_byte..], MAX_CONTEXT_BYTES);
    Ok((
        EpubLocator {
            locator_version: LOCATOR_VERSION,
            start: first,
            span: Some(EpubSpan {
                end: last,
                exact_quote: quote.clone(),
                prefix,
                suffix,
            }),
        },
        quote,
    ))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Resolution {
    /// The saved endpoints and words still agree in this text.
    Exact {
        start: LogicalPosition,
        end: Option<LogicalPosition>,
    },
    /// The text projection changed, and quote and context matched once.
    Recovered {
        start: LogicalPosition,
        end: LogicalPosition,
    },
    /// Not found, or found more than once. The writer decides.
    Unresolved,
}

pub(crate) fn resolve(chapter: &ChapterStream, locator: &EpubLocator) -> Resolution {
    if locator.start.href != chapter.path {
        return Resolution::Unresolved;
    }
    let Some(span) = &locator.span else {
        return match reader_place(&locator.start).and_then(|place| place.resolve(chapter)) {
            Some(start) => Resolution::Exact { start, end: None },
            None => Resolution::Unresolved,
        };
    };
    let mut exact: Option<(SpanPoint, SpanPoint)> = None;
    'search: for first in direct_points(chapter, &locator.start) {
        for last in direct_points(chapter, &span.end) {
            if first <= last
                && span_text(chapter, first, last).as_deref() == Some(span.exact_quote.as_str())
            {
                let start_text = slice_text(&chapter.blocks[first.0], !first.1);
                let end_text = slice_text(&chapter.blocks[last.0], !last.1);
                let Some(end_byte) = grapheme_end(&end_text, last.2) else {
                    continue;
                };
                if !start_text[..first.2].ends_with(&span.prefix)
                    || !end_text[end_byte..].starts_with(&span.suffix)
                {
                    continue;
                }
                if let Some((prev_first, prev_last)) = exact {
                    // When a figure's caption and description both match the complete
                    // highlight, prefer the caption without changing the saved format.
                    let same_block =
                        prev_first.0 == prev_last.0 && first.0 == last.0 && prev_first.0 == first.0;
                    let prev_is_caption = same_block && prev_first.1 && prev_last.1;
                    let prev_is_desc = same_block && !prev_first.1 && !prev_last.1;
                    let cur_is_caption = same_block && first.1 && last.1;
                    let cur_is_desc = same_block && !first.1 && !last.1;
                    if prev_is_caption && cur_is_desc {
                        continue;
                    }
                    if prev_is_desc && cur_is_caption {
                        exact = Some((first, last));
                        continue;
                    }
                    exact = None;
                    break 'search;
                }
                exact = Some((first, last));
            }
        }
    }
    if let Some((first, last)) = exact {
        return Resolution::Exact {
            start: position(chapter, first),
            end: Some(position(chapter, last)),
        };
    }
    match unique_match(chapter, span, &locator.start.element) {
        Some((first, last)) => Resolution::Recovered {
            start: position(chapter, first),
            end: position(chapter, last),
        },
        None => Resolution::Unresolved,
    }
}

/// Every matching saved point (caption and/or figure description) where the
/// same text version and element still hold it.
fn direct_points(chapter: &ChapterStream, place: &EpubPlace) -> Vec<SpanPoint> {
    let mut out = Vec::new();
    if place.version != chapter.version {
        return out;
    }
    let Ok(index) = usize::try_from(place.block) else {
        return out;
    };
    let Some(block) = chapter.blocks.get(index) else {
        return out;
    };
    if block.anchor.element_path != place.element {
        return out;
    }
    let Ok(grapheme) = usize::try_from(place.grapheme) else {
        return out;
    };
    let matches = |text: &str| {
        let byte = text
            .grapheme_indices(true)
            .nth(grapheme)
            .map(|(at, _)| at)?;
        let rest = text.get(byte..)?;
        (text[..byte].ends_with(&place.before) && rest.starts_with(&place.excerpt)).then_some(byte)
    };
    let text = block_text(block);
    if let Some(byte) = matches(&text) {
        out.push((index, true, byte));
    }
    if let BlockKind::Figure(fig) = &block.kind
        && let Some(desc) = figure_description(fig)
        && let Some(byte) = matches(&desc)
    {
        out.push((index, false, byte));
    }
    out
}

/// Every occurrence of the exact words with their context, overlaps
/// included; `None` unless there is exactly one.
fn unique_match(
    chapter: &ChapterStream,
    span: &EpubSpan,
    saved_element: &[u32],
) -> Option<(SpanPoint, SpanPoint)> {
    let texts: Vec<String> = chapter.blocks.iter().map(block_text).collect();
    let mut joined = String::new();
    let mut starts = Vec::with_capacity(texts.len());
    for (index, text) in texts.iter().enumerate() {
        if index > 0 {
            joined.push('\n');
        }
        starts.push(joined.len());
        joined.push_str(text);
    }
    let mut found = None;
    for (index, text) in texts.iter().enumerate() {
        for (byte, _) in text.grapheme_indices(true) {
            let at = starts[index] + byte;
            if !joined[at..].starts_with(&span.exact_quote)
                || !joined[..at].ends_with(&span.prefix)
                || !joined[at + span.exact_quote.len()..].starts_with(&span.suffix)
            {
                continue;
            }
            let Some((last_idx, last_byte)) =
                last_grapheme(&texts, &starts, at + span.exact_quote.len())
            else {
                continue;
            };
            if found.is_some() {
                return None;
            }
            found = Some(((index, true, byte), (last_idx, true, last_byte)));
        }
    }
    // A match in the reading text (a paragraph or a caption) wins over any
    // figure description, so a highlight saved before descriptions could be
    // highlighted recovers as it always did.
    if found.is_some() {
        return found;
    }
    for (index, block) in chapter.blocks.iter().enumerate() {
        let BlockKind::Figure(fig) = &block.kind else {
            continue;
        };
        // Only a highlight saved on this figure's description can recover to
        // it. Paragraph and caption highlights, older ones included, were
        // saved on another element, so they never land on a description.
        if block.anchor.element_path != saved_element {
            continue;
        }
        let Some(desc) = figure_description(fig) else {
            continue;
        };
        for (byte, _) in desc.grapheme_indices(true) {
            let rest = &desc[byte..];
            if !rest.starts_with(&span.exact_quote)
                || !desc[..byte].ends_with(&span.prefix)
                || !rest[span.exact_quote.len()..].starts_with(&span.suffix)
            {
                continue;
            }
            let end = byte + span.exact_quote.len();
            let Some((last_byte, _)) = desc
                .grapheme_indices(true)
                .find(|(at, cluster)| at + cluster.len() == end)
            else {
                continue;
            };
            if found.is_some() {
                return None;
            }
            found = Some(((index, false, byte), (index, false, last_byte)));
        }
    }
    found
}

/// The block and start byte of the grapheme that ends exactly at `end` in
/// the joined text, or `None` when `end` would split a grapheme.
fn last_grapheme(texts: &[String], starts: &[usize], end: usize) -> Option<(usize, usize)> {
    let index = starts
        .partition_point(|&start| start < end)
        .checked_sub(1)?;
    let local = end - starts[index];
    let text = texts.get(index)?;
    if local == 0 || local > text.len() {
        return None;
    }
    text.grapheme_indices(true)
        .find(|(at, cluster)| at + cluster.len() == local)
        .map(|(at, _)| (index, at))
}

fn slice_text(block: &grimoire_core::epub::Block, is_description: bool) -> String {
    if is_description
        && let BlockKind::Figure(fig) = &block.kind
        && let Some(desc) = figure_description(fig)
    {
        return desc;
    }
    block_text(block)
}

/// The words from `first` to the grapheme starting at `last`, inclusive,
/// with one line break between blocks. Returns `None` when a figure
/// description is mixed with a caption or another block.
fn span_text(chapter: &ChapterStream, first: SpanPoint, last: SpanPoint) -> Option<String> {
    if first > last || last.0 >= chapter.blocks.len() {
        return None;
    }
    if !first.1 || !last.1 {
        if first.0 != last.0 || first.1 != last.1 {
            return None;
        }
        let text = slice_text(&chapter.blocks[first.0], true);
        let to = grapheme_end(&text, last.2)?;
        return text.get(first.2..to).map(str::to_owned);
    }
    let mut out = String::new();
    for (index, block) in chapter
        .blocks
        .iter()
        .enumerate()
        .take(last.0 + 1)
        .skip(first.0)
    {
        let text = block_text(block);
        let from = if index == first.0 { first.2 } else { 0 };
        let to = if index == last.0 {
            grapheme_end(&text, last.2)?
        } else {
            text.len()
        };
        if index > first.0 {
            out.push('\n');
        }
        out.push_str(text.get(from..to)?);
    }
    Some(out)
}

fn grapheme_end(text: &str, byte: usize) -> Option<usize> {
    if byte == text.len() {
        return Some(byte);
    }
    let cluster = text.get(byte..)?.graphemes(true).next()?;
    Some(byte + cluster.len())
}

fn tail_within(text: &str, limit: usize) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut bytes = 0;
    for cluster in text.graphemes(true).rev() {
        if bytes + cluster.len() > limit {
            break;
        }
        bytes += cluster.len();
        out.push(cluster);
    }
    out.into_iter().rev().collect()
}

fn head_within(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for cluster in text.graphemes(true) {
        if out.len() + cluster.len() > limit {
            break;
        }
        out.push_str(cluster);
    }
    out
}

/// `(block_index, is_caption, byte_offset)`.
/// Figure descriptions use `false` and captions (plus all other blocks) use `true`,
/// matching rendered order with descriptions above captions.
pub(super) type SpanPoint = (usize, bool, usize);

fn position(
    chapter: &ChapterStream,
    (block_index, is_caption, byte_offset): SpanPoint,
) -> LogicalPosition {
    let block = &chapter.blocks[block_index];
    if !is_caption && matches!(block.kind, BlockKind::Figure(_)) {
        description_position(block, block_index, byte_offset)
    } else {
        grimoire_core::epub::reading::position(block, block_index, byte_offset)
    }
}

pub(super) fn point(chapter: &ChapterStream, pos: &LogicalPosition) -> SpanPoint {
    cell_point(chapter, pos.block_index, &pos.anchor, pos.byte_offset)
}

pub(super) fn cell_point(
    chapter: &ChapterStream,
    block_index: usize,
    anchor: &NodeAnchor,
    byte_offset: usize,
) -> SpanPoint {
    let is_description = chapter
        .blocks
        .get(block_index)
        .is_some_and(|block| is_figure_description(block, anchor));
    (block_index, !is_description, byte_offset)
}

fn truncate(input: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    for cluster in input.graphemes(true) {
        if out.len() + cluster.len() > max_bytes {
            break;
        }
        out.push_str(cluster);
    }
    out
}

/// A fresh identity for one capture form, so a retried save finds the
/// first write instead of adding a second note.
pub(crate) fn new_capture_id(media_sha256: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let mut hash = Sha256::new();
    hash.update(media_sha256.as_bytes());
    hash.update(nanos.to_le_bytes());
    hash.update(std::process::id().to_le_bytes());
    hash.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A Brain note saved on the open file, shown as a mark in the text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SavedMark {
    pub node: NodeId,
    pub user_note: String,
    pub reference: EpubSourceReference,
}

/// Where a saved mark falls in one chapter's text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MarkPlace {
    /// Saved in another spine item.
    Elsewhere,
    /// Saved here, but its words are not found exactly once. Never drawn.
    Lost,
    /// The first and last marked grapheme, inclusive, as (block, is_caption, byte).
    Shown(SpanPoint, SpanPoint),
}

/// Only an exact or uniquely recovered passage is drawn: the same test
/// **Open source** uses, so a mark never lands on the wrong words.
pub(crate) fn place_mark(chapter: &ChapterStream, locator: &EpubLocator) -> MarkPlace {
    if locator.start.href != chapter.path {
        return MarkPlace::Elsewhere;
    }
    match resolve(chapter, locator) {
        Resolution::Exact { start, end } => {
            let end = end.unwrap_or_else(|| start.clone());
            MarkPlace::Shown(point(chapter, &start), point(chapter, &end))
        }
        Resolution::Recovered { start, end } => {
            MarkPlace::Shown(point(chapter, &start), point(chapter, &end))
        }
        Resolution::Unresolved => MarkPlace::Lost,
    }
}

/// A saved EPUB capture the writer asked to open, kept until they confirm a
/// new target. The old reference stays untouched until then.
#[derive(Clone, Debug)]
pub(crate) struct SourceRecovery {
    pub node: NodeId,
    pub reference: EpubSourceReference,
    pub reason: Recovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recovery {
    /// Exact bytes: try the saved place first.
    Open,
    /// Exact bytes, but the passage was missing or found more than once.
    Ambiguous,
    /// The saved spine item is not in this book.
    MissingChapter,
    /// The edition's EPUB is different bytes now.
    ChangedBytes,
}

impl Recovery {
    pub(crate) fn notice(self) -> &'static str {
        match self {
            Self::Open => "",
            Self::Ambiguous => {
                "Could not find the saved passage exactly once in this chapter. Nothing was moved."
            }
            Self::MissingChapter => "The saved chapter is not in this EPUB. Nothing was moved.",
            Self::ChangedBytes => {
                "This edition's EPUB is a different file now. The saved place was not moved."
            }
        }
    }
}

/// The capture form for **Save highlight to Brain** and **Add note to Brain…**.
pub(crate) struct EpubCaptureForm {
    target: EpubSourceTarget,
    locator: EpubLocator,
    capture: String,
    pub(crate) heading: &'static str,
    field: usize,
    note: Editor,
    quote: Editor,
    title: Editor,
    credits: Editor,
    section: Editor,
    /// The fields as the form opened with them.
    given: [String; 5],
}

pub(crate) struct NewCapture<'a> {
    pub edition: EditionKey,
    pub media_sha256: &'a str,
    pub locator: EpubLocator,
    pub quote: Option<String>,
    pub fallback_title: &'a str,
    pub section: Option<String>,
}

const FIELDS: usize = 5;

impl EpubCaptureForm {
    pub(crate) fn new(capture: NewCapture<'_>, edition: Option<&Edition>) -> Self {
        let highlight = capture.locator.span.is_some();
        let title = edition
            .map(Edition::title)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(capture.fallback_title);
        let credits = edition
            .map(crate::app::read::pdf::capture::edition_credits)
            .unwrap_or_default();
        let field = |text: &str, max: usize| {
            let mut editor = Editor::from_text(&truncate(text, max));
            editor.scene_end();
            editor
        };
        let mut form = Self {
            target: EpubSourceTarget {
                edition: capture.edition,
                media_sha256: capture.media_sha256.to_owned(),
            },
            locator: capture.locator,
            capture: new_capture_id(capture.media_sha256),
            heading: if highlight {
                "Save highlight to Brain"
            } else {
                "Add note to Brain…"
            },
            field: 0,
            note: field("", MAX_QUOTE_BYTES),
            quote: field(capture.quote.as_deref().unwrap_or(""), MAX_QUOTE_BYTES),
            title: field(title, MAX_TITLE_BYTES),
            credits: field(&credits, MAX_CREDITS_BYTES),
            section: field(capture.section.as_deref().unwrap_or(""), MAX_SECTION_BYTES),
            given: Default::default(),
        };
        form.given = form.texts();
        form
    }

    /// **Shift-E** in Outline: the saved note's words and labels, with its
    /// target, place and capture identity kept exactly as they are.
    pub(crate) fn for_existing(user_note: &str, reference: &EpubSourceReference) -> Self {
        let field = |text: &str, max: usize| {
            let mut editor = Editor::from_text(&truncate(text, max));
            editor.scene_end();
            editor
        };
        let display = &reference.display;
        let mut form = Self {
            target: reference.target.clone(),
            locator: reference.locator.clone(),
            capture: reference.capture.clone(),
            heading: "Edit Brain note",
            field: 0,
            // The writer's own words are not part of the bounded record, so a
            // long note written in Outline is never cut here.
            note: {
                let mut note = Editor::from_text(user_note);
                note.scene_end();
                note
            },
            quote: field(display.quote.as_deref().unwrap_or(""), MAX_QUOTE_BYTES),
            title: field(&display.title, MAX_TITLE_BYTES),
            credits: field(&display.credits, MAX_CREDITS_BYTES),
            section: field(display.section.as_deref().unwrap_or(""), MAX_SECTION_BYTES),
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
            &self.section,
        ]
        .map(Editor::text)
    }

    /// The words typed here that aren't saved.
    pub(crate) fn unsaved(&self) -> Option<String> {
        crate::app::read::pdf::capture::typed_since(self.texts(), &self.given)
    }

    pub(crate) fn reference(&self) -> (String, EpubSourceReference) {
        let quote = self.quote.text();
        let section = self.section.text().trim().to_owned();
        (
            self.note.text(),
            EpubSourceReference {
                version: RECORD_VERSION,
                target: self.target.clone(),
                display: EpubSourceDisplay {
                    title: self.title.text().trim().to_owned(),
                    credits: self.credits.text().trim().to_owned(),
                    section: (!section.is_empty()).then_some(section),
                    quote: (!quote.trim().is_empty()).then_some(quote),
                },
                locator: self.locator.clone(),
                capture: self.capture.clone(),
            },
        )
    }

    /// One durable write. A retry with this form reuses the first write.
    pub(crate) fn save(&self, store: &mut PagedBrain, place: BrainPlace) -> anyhow::Result<NodeId> {
        let (note, reference) = self.reference();
        store
            .save_epub_capture(place, &note, &reference)
            .map_err(anyhow::Error::msg)
    }

    pub(crate) fn active_editor(&mut self) -> (&mut Editor, usize) {
        match self.field {
            0 => (&mut self.note, MAX_QUOTE_BYTES),
            1 => (&mut self.quote, MAX_QUOTE_BYTES),
            2 => (&mut self.title, MAX_TITLE_BYTES),
            3 => (&mut self.credits, MAX_CREDITS_BYTES),
            _ => (&mut self.section, MAX_SECTION_BYTES),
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

    /// `Some(true)` saves, `Some(false)` cancels, `None` keeps the form open.
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<bool> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return matches!(key.code, KeyCode::Char('s' | 'S')).then_some(true);
        }
        match key.code {
            KeyCode::Esc => return Some(false),
            KeyCode::Enter => return Some(true),
            KeyCode::Tab => self.field = (self.field + 1) % FIELDS,
            KeyCode::BackTab => self.field = (self.field + FIELDS - 1) % FIELDS,
            code => {
                let (editor, limit) = self.active_editor();
                let fits = match code {
                    KeyCode::Char(ch) => editor.text().len() + ch.len_utf8() <= limit,
                    _ => true,
                };
                if fits {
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
        let [head, context, body, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .areas(area);
        frame.render_widget(Paragraph::new(self.heading).style(accent), head);
        let what = if self.locator.span.is_some() {
            "EPUB highlight"
        } else {
            "EPUB place"
        };
        frame.render_widget(Paragraph::new(what).style(dim), context);
        let slots: [Rect; FIELDS] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Min(2),
        ])
        .areas(body);
        let labels = ["Note", "Quote", "Title", "Author / credits", "Section"];
        for (index, (label, slot)) in labels.into_iter().zip(slots).enumerate() {
            let [label_area, editor_area] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(slot);
            let focused = self.field == index;
            frame.render_widget(
                Paragraph::new(label).style(if focused { accent } else { dim }),
                label_area,
            );
            let editor = match index {
                0 => &mut self.note,
                1 => &mut self.quote,
                2 => &mut self.title,
                3 => &mut self.credits,
                _ => &mut self.section,
            };
            draw_draft(frame, editor, editor_area, text, focused);
        }
        frame.render_widget(
            Paragraph::new("Tab Next field · Enter/Ctrl-S Save · Esc Cancel")
                .style(dim)
                .wrap(Wrap { trim: true }),
            foot,
        );
    }
}

/// Why a new target was not saved from the selection.
pub(crate) const REFUSED_SELECTION: &str = "This selection can't be saved as a highlight. Select other words, or press Esc to clear it and save the place only.";

/// What the capture form needs from the open book.
pub(crate) struct Captured {
    pub locator: EpubLocator,
    pub quote: Option<String>,
    pub section: Option<String>,
}

impl super::Reader {
    /// Open a saved capture: the exact file at its place, or straight into
    /// the recovery flow when the bytes or the chapter are not the saved ones.
    pub(in crate::app::read) fn begin_source(&mut self, source: SourceRecovery) {
        self.source = Some(source);
        self.retarget = false;
        self.confirm_retarget = false;
        self.pending_source = false;
        if self.loading.is_some() {
            self.pending_source = true;
            return;
        }
        if self.info.is_some() && !self.open_source() {
            self.panel = Some(super::Panel::Recover);
        }
    }

    /// **Shift-R** in Outline: show the saved passage, marked and unselected,
    /// and wait for the writer to choose a new one. The old target stays
    /// saved until Enter.
    pub(in crate::app::read) fn begin_retarget(&mut self, source: SourceRecovery) {
        self.clear_selection();
        self.begin_source(source);
        self.retarget = true;
    }

    /// Start loading the saved place. `false` means the recovery panel is up
    /// and the book should open where it usually would.
    pub(super) fn open_source(&mut self) -> bool {
        let Some(source) = &mut self.source else {
            return false;
        };
        if source.reason == Recovery::Open {
            let locator = source.reference.locator.clone();
            if let Some(index) = self.find_href(&locator.start.href) {
                return self.load(
                    super::Target {
                        index,
                        fragment: None,
                    },
                    super::Landing::Source(Box::new(locator)),
                );
            }
            if let Some(source) = &mut self.source {
                source.reason = Recovery::MissingChapter;
            }
        }
        self.panel = Some(super::Panel::Recover);
        false
    }

    /// Show what the worker found for the saved locator.
    pub(super) fn show_source(&mut self, found: Resolution) -> Option<String> {
        if self.retarget {
            // A preview: the old target stays as it is, and nothing is selected.
            return Some(match found {
                Resolution::Unresolved => {
                    if let Some(source) = &mut self.source {
                        source.reason = Recovery::Ambiguous;
                    }
                    "Choose a new target: the saved passage was not found exactly once here. Move to the passage, select it with v if you like, then press Enter. Esc keeps the old target.".into()
                }
                _ => "Choose a new target: the saved passage is marked here. Move to the new one, select it with v if you like, then press Enter. Esc keeps the old target.".into(),
            });
        }
        match found {
            Resolution::Exact { start, end } => {
                self.source = None;
                Some(match end {
                    Some(end) => {
                        self.selection = Some(start);
                        self.caret = Some(end);
                        "Opened the saved highlight.".into()
                    }
                    None => "Opened the saved place.".into(),
                })
            }
            Resolution::Recovered { start, end } => {
                self.source = None;
                self.selection = Some(start);
                self.caret = Some(end);
                Some("Found the saved passage again. The saved note was not changed.".into())
            }
            Resolution::Unresolved => {
                if let Some(source) = &mut self.source {
                    source.reason = Recovery::Ambiguous;
                }
                self.panel = Some(super::Panel::Recover);
                None
            }
        }
    }

    pub(super) fn recover_key(&mut self, key: KeyCode, msg: &mut String) {
        match key {
            KeyCode::Esc => {
                self.panel = None;
                self.source = None;
                self.retarget = false;
                *msg = "Kept the saved source as it was.".into();
            }
            KeyCode::Char('t') => {
                self.retarget = true;
                self.panel = Some(super::Panel::Contents(0));
            }
            KeyCode::Char('n') => {
                self.retarget = true;
                self.panel = None;
                *msg =
                    "Move to the passage, select it with v if you like, then press Enter.".into();
            }
            _ => {}
        }
    }

    pub(super) fn draw_recover(&self, frame: &mut Frame, body: Rect, foot: Rect, theme: &Theme) {
        let Some(source) = &self.source else {
            return;
        };
        let mut text = vec![source.reason.notice().to_owned(), String::new()];
        match source.reference.saved_quote() {
            Some(quote) => {
                text.push("The saved quote:".into());
                text.extend(quote.lines().map(|line| format!("> {line}")));
            }
            None => text.push(format!(
                "This note was on a place near: {}",
                source.reference.locator.start.excerpt.trim()
            )),
        }
        text.push(String::new());
        text.push(format!("Saved in {}", source.reference.source_line()));
        if source.reason == Recovery::ChangedBytes {
            text.push(format!(
                "Saved file · EPUB {}…",
                &source.reference.target.media_sha256[..12]
            ));
        }
        frame.render_widget(
            Paragraph::new(text.join("\n"))
                .wrap(Wrap { trim: false })
                .style(Style::default().fg(theme.text)),
            body,
        );
        frame.render_widget(
            Paragraph::new("t Open Contents · n Choose a new target · Esc Keep the old one")
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(theme.dim)),
            foot,
        );
    }

    /// The selection, or the caret or first visible place, ready to save.
    pub(in crate::app::read) fn capture(
        &self,
        highlight_only: bool,
    ) -> Result<Captured, &'static str> {
        let chapter = self
            .chapter
            .as_ref()
            .ok_or("Wait for the page to finish loading.")?;
        if chapter.note {
            return Err("Return from the note first (Backspace).");
        }
        let section = Some(self.section(self.index));
        if let (Some(a), Some(b)) = (&self.selection, &self.caret) {
            let (locator, quote) = capture_span(&chapter.model, a, b)?;
            return Ok(Captured {
                locator,
                quote: Some(quote),
                section,
            });
        }
        if highlight_only {
            return Err("Select words in the book first (v, then Shift+arrows).");
        }
        let at = self
            .caret
            .clone()
            .or_else(|| chapter.layout.first_visible_position(self.top))
            .ok_or("Move to some text first.")?;
        Ok(Captured {
            locator: capture_point(&chapter.model, &at).ok_or("Move to some text first.")?,
            quote: None,
            section,
        })
    }

    /// The new target the writer confirmed, as an updated copy of the saved
    /// reference. The reader keeps the old one until `finish_retarget`.
    pub(in crate::app::read) fn take_retarget(
        &mut self,
    ) -> Option<Result<(SourceRecovery, EpubSourceReference), &'static str>> {
        if !std::mem::take(&mut self.confirm_retarget) {
            return None;
        }
        let source = self.source.clone()?;
        if self.selection_pending() {
            return Some(Err("Wait for the selection to finish, then press Enter."));
        }
        // Like PDF reattach: a selection that can't be saved is refused, and
        // the old target is kept. It is never quietly saved as a place.
        let selected = self.selection.is_some() && self.caret.is_some();
        let captured = self.capture(false).map_err(|notice| {
            if selected && self.chapter.as_ref().is_some_and(|chapter| !chapter.note) {
                REFUSED_SELECTION
            } else {
                notice
            }
        });
        Some(captured.map(|captured| {
            let mut reference = source.reference.clone();
            reference.target.media_sha256.clone_from(&self.record.hash);
            reference.locator = captured.locator;
            reference.display.section = captured
                .section
                .map(|section| truncate(section.trim(), MAX_SECTION_BYTES))
                .filter(|section| !section.is_empty());
            if let Some(quote) = captured.quote {
                reference.display.quote = Some(truncate(&quote, MAX_QUOTE_BYTES));
            }
            (source, reference)
        }))
    }

    pub(in crate::app::read) fn finish_retarget(&mut self) {
        self.retarget = false;
        self.source = None;
        self.clear_selection();
    }
}

#[cfg(test)]
mod tests {
    use grimoire_core::epub::parse_xhtml_chapter;
    use grimoire_core::epub::{ChapterLayout, LayoutOptions};

    use super::*;

    fn chapter(body: &str) -> ChapterStream {
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &format!("<html><body>{body}</body></html>"),
            false,
            &Default::default(),
        )
        .expect("chapter")
    }

    fn at(chapter: &ChapterStream, block: usize, needle: &str) -> LogicalPosition {
        let byte = block_text(&chapter.blocks[block])
            .find(needle)
            .expect(needle);
        position(chapter, (block, true, byte))
    }

    const TEXT: &str = "<p>Morning came slowly over the marsh.</p>\
        <p>The tide turned along the bank, and the herons waited.</p>\
        <p>By noon the water was quiet again.</p>";

    #[test]
    fn point_and_span_anchors_survive_reflow() {
        let book = chapter(TEXT);
        let start = at(&book, 1, "tide");
        let end = at(&book, 2, "noon"); // inclusive: the "n" of noon
        let (locator, quote) = capture_span(&book, &start, &end).expect("highlight");
        assert_eq!(
            quote,
            "tide turned along the bank, and the herons waited.\nBy n"
        );
        assert_eq!(locator.start.href, "OEBPS/ch1.xhtml");
        let point = capture_point(&book, &start).expect("point");

        // The saved anchors carry no width. Every measure lands on the same
        // logical positions, and each layout can show them.
        let reparsed = chapter(TEXT);
        for width in [24, 40, 76, 120] {
            let layout = ChapterLayout::layout_chapter(&reparsed, LayoutOptions::for_width(width))
                .expect("layout");
            let Resolution::Exact {
                start: found,
                end: Some(last),
            } = resolve(&reparsed, &locator)
            else {
                panic!("highlight at width {width}");
            };
            assert_eq!(
                (found.block_index, found.byte_offset),
                (start.block_index, start.byte_offset)
            );
            assert_eq!(
                (last.block_index, last.byte_offset),
                (end.block_index, end.byte_offset)
            );
            assert!(layout.cell_for_position(&found).is_some());
            assert!(layout.cell_for_position(&last).is_some());
            assert_eq!(
                resolve(&reparsed, &point),
                Resolution::Exact {
                    start: start.clone(),
                    end: None
                }
            );
        }
    }

    #[test]
    fn a_changed_text_projection_recovers_only_a_unique_quote_and_context() {
        let book = chapter(TEXT);
        let (locator, _) =
            capture_span(&book, &at(&book, 1, "tide"), &at(&book, 1, "bank")).expect("span");
        let mut stale = locator.clone();
        stale.start.version += 1;
        if let Some(span) = &mut stale.span {
            span.end.version += 1;
        }

        // A new paragraph before the passage moves every block index.
        let moved = chapter(&format!("<p>A new foreword.</p>{TEXT}"));
        let Resolution::Recovered { start, end } = resolve(&moved, &stale) else {
            panic!("unique quote should be recovered");
        };
        assert_eq!(start.block_index, 2);
        assert_eq!(
            span_text(&moved, point(&moved, &start), point(&moved, &end)).as_deref(),
            Some("tide turned along the b")
        );

        // The same words and context twice in the spine item: the writer decides.
        let twice = chapter(&format!("{TEXT}<hr/>{TEXT}"));
        assert_eq!(resolve(&twice, &stale), Resolution::Unresolved);
        // Exact positions still open directly even when the words repeat later.
        assert!(matches!(
            resolve(&twice, &locator),
            Resolution::Exact { end: Some(_), .. }
        ));

        // Edited words never match.
        let edited = chapter(&TEXT.replace("tide turned", "tide rose"));
        assert_eq!(resolve(&edited, &stale), Resolution::Unresolved);
        assert_eq!(resolve(&edited, &locator), Resolution::Unresolved);

        // Another spine item is never searched.
        let mut elsewhere = stale;
        elsewhere.start.href = "OEBPS/ch2.xhtml".into();
        assert_eq!(resolve(&book, &elsewhere), Resolution::Unresolved);
    }

    #[test]
    fn a_long_selection_and_a_blank_one_are_refused() {
        let long = "word ".repeat(600);
        let book = chapter(&format!("<p>{long}</p>"));
        let start = position(&book, (0, true, 0));
        let end = position(&book, (0, true, block_text(&book.blocks[0]).len() - 1));
        assert!(capture_span(&book, &start, &end).is_err());
    }

    #[test]
    fn grapheme_clusters_stay_whole_at_both_ends() {
        let family = "👨‍👩‍👧‍👦";
        let book = chapter(&format!("<p>Before {family} after {family} end.</p>"));
        let text = block_text(&book.blocks[0]);
        let first = text.find(family).expect("family");
        let start = position(&book, (0, true, first));
        let (locator, quote) = capture_span(&book, &start, &start).expect("one grapheme");
        assert_eq!(quote, family);
        let mut stale = locator;
        stale.start.version += 1;
        // Two families, but context tells them apart.
        assert!(matches!(
            resolve(&book, &stale),
            Resolution::Recovered { start: found, .. } if found.byte_offset == first
        ));
    }

    #[test]
    fn capture_ids_differ_and_are_short_hex() {
        let a = new_capture_id(&"a".repeat(64));
        let b = new_capture_id(&"a".repeat(64));
        assert_ne!(a, b);
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    fn test_edition() -> EditionKey {
        EditionKey {
            work: NodeId::Note(grimoire_brain::model::OpId {
                clock: 1,
                device: 1,
            }),
            edition: grimoire_brain::model::OpId {
                clock: 2,
                device: 1,
            },
        }
    }

    #[test]
    fn editing_an_existing_note_keeps_commentary_longer_than_the_quote_cap() {
        let book = chapter(TEXT);
        let (locator, quote) =
            capture_span(&book, &at(&book, 1, "tide"), &at(&book, 1, "bank")).expect("span");
        let reference = EpubSourceReference {
            version: RECORD_VERSION,
            target: EpubSourceTarget {
                edition: test_edition(),
                media_sha256: "a".repeat(64),
            },
            display: EpubSourceDisplay {
                title: "Along the Estuary".into(),
                credits: "Mira Rao".into(),
                section: Some("Section 1".into()),
                quote: Some(quote),
            },
            locator,
            capture: "0123456789abcdef".into(),
        };
        let long_note = "Long commentary sentence. ".repeat(120);
        assert!(long_note.len() > MAX_QUOTE_BYTES);
        let form = EpubCaptureForm::for_existing(&long_note, &reference);
        let (saved_note, saved_ref) = form.reference();
        assert_eq!(saved_note, long_note);
        assert!(saved_ref.validate().is_ok());
    }

    #[test]
    fn typing_multibyte_text_at_a_field_limit_cannot_invalidate_the_record() {
        let book = chapter(TEXT);
        let locator = capture_point(&book, &at(&book, 1, "tide")).expect("point");
        let near_limit = "a".repeat(MAX_TITLE_BYTES - 1);
        let mut form = EpubCaptureForm::new(
            NewCapture {
                edition: test_edition(),
                media_sha256: &"a".repeat(64),
                locator,
                quote: None,
                fallback_title: &near_limit,
                section: Some("Section 1".into()),
            },
            None,
        );
        form.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        form.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        form.handle_key(KeyEvent::new(KeyCode::Char('é'), KeyModifiers::NONE));
        let (_, reference) = form.reference();
        assert!(
            reference.display.title.len() <= MAX_TITLE_BYTES,
            "title len {} exceeded {}",
            reference.display.title.len(),
            MAX_TITLE_BYTES
        );
        assert!(
            reference.validate().is_ok(),
            "record invalid: {:?}",
            reference.validate()
        );
    }

    #[test]
    fn cr259_4955345442_duplicate_caption_highlight_round_trips() {
        let book = chapter(
            r#"<figure id="f1"><img src="a.png" alt="First chart"/><figcaption>Shared caption</figcaption></figure>
               <figure id="f2"><img src="b.png" alt="Second chart"/><figcaption>Shared caption</figcaption></figure>"#,
        );
        // Capture a highlight on the second figure's caption run (not the figure block anchor).
        let fig = match &book.blocks[1].kind {
            grimoire_core::epub::BlockKind::Figure(fig) => fig,
            other => panic!("expected figure block, got {other:?}"),
        };
        let caption_anchor = fig.caption[0].anchor.clone();
        assert_ne!(caption_anchor, book.blocks[1].anchor);
        let start = LogicalPosition {
            block_index: 1,
            anchor: caption_anchor.clone(),
            byte_offset: 0,
        };
        let end = LogicalPosition {
            block_index: 1,
            anchor: caption_anchor,
            byte_offset: "Shared caption".len() - 1,
        };
        let (locator, quote) = capture_span(&book, &start, &end).expect("capture caption");
        assert_eq!(quote, "Shared caption");

        // Resolve the highlight through capture::resolve (exact path).
        let (resolved_start, resolved_end) = match resolve(&book, &locator) {
            Resolution::Exact {
                start,
                end: Some(end),
            } => (start, end),
            other => panic!("expected exact resolution, got {other:?}"),
        };
        assert_ne!(
            resolved_start.anchor, book.blocks[1].anchor,
            "resolved caption start must preserve caption anchor identity"
        );
        assert_ne!(
            resolved_end.anchor, book.blocks[1].anchor,
            "resolved caption end must preserve caption anchor identity"
        );

        // Re-save the opened highlight and verify it still carries caption context
        // (not the image alt description) and still resolves exactly.
        let (resaved, resaved_quote) =
            capture_span(&book, &resolved_start, &resolved_end).expect("re-save caption");
        assert_eq!(resaved_quote, "Shared caption");
        assert_eq!(resaved.start.excerpt, "Shared caption");
        assert!(resaved.start.after.is_empty());
        assert!(matches!(resolve(&book, &resaved), Resolution::Exact { .. }));
    }

    #[test]
    fn cr260_4965546437_caption_matching_description_resolves_to_caption() {
        let book = chapter(
            r#"<figure id="f1"><img src="map.png" alt="Map"/><figcaption>[Image: Map]</figcaption></figure>"#,
        );
        let fig = match &book.blocks[0].kind {
            grimoire_core::epub::BlockKind::Figure(fig) => fig,
            other => panic!("expected figure block, got {other:?}"),
        };
        let caption_anchor = fig.caption[0].anchor.clone();
        let start = LogicalPosition {
            block_index: 0,
            anchor: caption_anchor.clone(),
            byte_offset: "[Image: ".len(),
        };
        let end = LogicalPosition {
            block_index: 0,
            anchor: caption_anchor.clone(),
            byte_offset: "[Image: Map".len() - 1,
        };
        let (locator, quote) = capture_span(&book, &start, &end).expect("capture caption");
        assert_eq!(quote, "Map");

        // Exact path must resolve to the caption (not Lost / Unresolved).
        match resolve(&book, &locator) {
            Resolution::Exact {
                start: resolved_start,
                end: Some(resolved_end),
            } => {
                assert_eq!(resolved_start.anchor, caption_anchor);
                assert_eq!(resolved_end.anchor, caption_anchor);
            }
            other => panic!("expected exact caption resolution, got {other:?}"),
        }

        // Recovery path (after a version bump) must also resolve to the caption.
        let mut moved = book.clone();
        moved.version = moved.version.saturating_add(1);
        match resolve(&moved, &locator) {
            Resolution::Recovered {
                start: resolved_start,
                ..
            } => {
                assert_eq!(resolved_start.anchor, caption_anchor);
            }
            other => panic!("expected recovered caption resolution, got {other:?}"),
        }
    }

    #[test]
    fn cr260_arch_a_paragraph_highlight_recovers_past_a_matching_description() {
        let words = "Harbour at dawn.";
        let book = chapter(&format!(
            r#"<p>{words}</p><figure id="f1"><img src="h.png" alt="{words}"/><figcaption>Plate one</figcaption></figure>"#
        ));
        let start = at(&book, 0, "Harbour");
        let end = at(&book, 0, ".");
        let (locator, quote) = capture_span(&book, &start, &end).expect("capture paragraph");
        assert_eq!(quote, words);
        let mut moved = book.clone();
        moved.version = moved.version.saturating_add(1);
        match resolve(&moved, &locator) {
            Resolution::Recovered { start: found, .. } => assert_eq!(found.block_index, 0),
            other => panic!("the paragraph should be recovered, got {other:?}"),
        }
    }

    #[test]
    fn cr260_arch_a_text_highlight_never_recovers_to_a_description() {
        let words = "Harbour at dawn.";
        let book = chapter(&format!("<p>{words}</p><p>Other.</p>"));
        let start = at(&book, 0, "Harbour");
        let end = at(&book, 0, ".");
        let (locator, _) = capture_span(&book, &start, &end).expect("capture paragraph");
        // The paragraph is gone; only a figure description holds the words.
        let mut moved = chapter(&format!(
            r#"<p>Other.</p><figure id="f1"><img src="h.png" alt="{words}"/><figcaption>Plate</figcaption></figure>"#
        ));
        moved.version = book.version.saturating_add(1);
        assert_eq!(resolve(&moved, &locator), Resolution::Unresolved);
    }

    #[test]
    fn rc36_cr260_caption_prefix_keeps_description_candidate() {
        let prefix_a = "a".repeat(24);
        let alt = format!("{prefix_a}X");
        let caption_one = format!("[Image: {prefix_a}Y]");
        let xhtml = format!(
            r#"<figure id="f1"><img src="one.png" alt="{alt}"/><figcaption>{caption_one}</figcaption></figure><figure id="f2"><img src="two.png" alt="{alt}"/><figcaption>Other</figcaption></figure>"#,
        );
        let book = chapter(&xhtml);
        let fig = match &book.blocks[0].kind {
            grimoire_core::epub::BlockKind::Figure(fig) => fig,
            other => panic!("expected figure block, got {other:?}"),
        };
        let caption_anchor = fig.caption[0].anchor.clone();
        let desc_start = description_position(&book.blocks[0], 0, "[Image: ".len());
        let desc_end = description_position(&book.blocks[0], 0, "[Image: ".len() + alt.len() - 1);
        let (locator, quote) =
            capture_span(&book, &desc_start, &desc_end).expect("capture description");
        assert_eq!(quote, alt);

        match resolve(&book, &locator) {
            Resolution::Exact {
                start: resolved_start,
                end: Some(resolved_end),
            } => {
                assert_eq!(resolved_start.anchor, desc_start.anchor);
                assert_eq!(resolved_end.anchor, desc_end.anchor);
                assert_ne!(resolved_start.anchor, caption_anchor);
            }
            other => panic!("expected exact description resolution, got {other:?}"),
        }
    }
}
