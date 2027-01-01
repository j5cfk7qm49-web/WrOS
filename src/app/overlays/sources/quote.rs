use anyhow::{Context, Result};
use grimoire_core::citations::{self, CiteLocator};
use grimoire_core::epub::chapter::{Block, BlockKind, ChapterStream, FigureBlock, Run, RunStyle};
use grimoire_core::epub::layout::LogicalPosition;
use grimoire_core::epub::locator::{SuggestedLocator, suggest_locator};
use grimoire_core::sources;
use grimoire_core::unicode_segmentation::UnicodeSegmentation;
use grimoire_core::unicode_width::UnicodeWidthStr;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use std::cell::Cell;

use super::state::{
    EditionPick, Page, SourceDialog, Target, library_identity, library_pick, source_line,
};
use crate::app::{App, Key, Overlay, outline::DeskView, pair};
use crate::theme::Theme;
use crate::ui::truncate;
use grimoire_brain::library::EditionKey;
use grimoire_core::sync::Fingerprint;

pub(crate) const MAX_QUOTE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocatorKind {
    PrintedPage,
    Chapter,
    None,
}

impl LocatorKind {
    pub(crate) fn from_suggested(suggested: &SuggestedLocator) -> (Self, String) {
        match suggested {
            SuggestedLocator::PrintedPage(value) => (Self::PrintedPage, value.clone()),
            SuggestedLocator::Chapter(value) => (Self::Chapter, value.clone()),
            SuggestedLocator::None => (Self::None, String::new()),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::PrintedPage => "Printed page",
            Self::Chapter => "Chapter",
            Self::None => "No locator",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::PrintedPage => Self::Chapter,
            Self::Chapter => Self::None,
            Self::None => Self::PrintedPage,
        }
    }

    pub(crate) fn prev(self) -> Self {
        match self {
            Self::PrintedPage => Self::None,
            Self::Chapter => Self::PrintedPage,
            Self::None => Self::Chapter,
        }
    }

    pub(crate) fn to_cite_locator(self, value: &str) -> Result<Option<CiteLocator>, &'static str> {
        let trimmed = value.trim();
        match self {
            Self::None => Ok(None),
            Self::PrintedPage => {
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    validate_locator_value(trimmed)?;
                    Ok(Some(CiteLocator::Page(trimmed.to_owned())))
                }
            }
            Self::Chapter => {
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    validate_locator_value(trimmed)?;
                    Ok(Some(CiteLocator::Chapter(trimmed.to_owned())))
                }
            }
        }
    }
}

fn validate_locator_value(value: &str) -> Result<(), &'static str> {
    if value.len() > citations::MAX_LOCATOR_BYTES {
        return Err("Keep the locator within 64 UTF-8 bytes.");
    }
    if value.chars().any(char::is_control) {
        return Err("Remove control characters from the locator.");
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuoteRun {
    pub text: String,
    pub style: RunStyle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuoteBlock {
    pub lines: Vec<Vec<QuoteRun>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtractedQuote {
    pub blocks: Vec<QuoteBlock>,
    pub plain: String,
    pub word_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum SourceAction {
    Existing {
        key: String,
        record: sources::Record,
        fingerprint: String,
    },
    Update {
        key: String,
        before: sources::Record,
        proposed: sources::Record,
        fingerprint: String,
    },
    Add {
        pick: EditionPick,
        fingerprint: String,
    },
}

impl SourceAction {
    pub(crate) fn key(&self) -> &str {
        match self {
            Self::Existing { key, .. } | Self::Update { key, .. } => key,
            Self::Add { pick, .. } => &pick.key,
        }
    }

    pub(crate) fn record(&self) -> &sources::Record {
        match self {
            Self::Existing { record, .. } => record,
            Self::Update { proposed, .. } => proposed,
            Self::Add { pick, .. } => &pick.record,
        }
    }

    pub(crate) fn fingerprint(&self) -> &str {
        match self {
            Self::Existing { fingerprint, .. }
            | Self::Update { fingerprint, .. }
            | Self::Add { fingerprint, .. } => fingerprint,
        }
    }

    pub(crate) fn status_label(&self) -> &'static str {
        match self {
            Self::Existing { .. } => "in project sources",
            Self::Update { .. } => "updates project source",
            Self::Add { .. } => "new project source",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum QuoteOrigin {
    Epub {
        spine_index: usize,
        selection: (LogicalPosition, LogicalPosition),
    },
    Pdf {
        page_index: u32,
        page_count: u32,
        page_label: Option<String>,
        selection_range: Option<(usize, usize)>,
        cite_only: bool,
        raw_quote: Option<String>,
        dehyphenated_quote: Option<String>,
        strip_discretionary_hyphens: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct QuotePreview {
    pub target: Target,
    pub project_name: String,
    pub document_name: String,
    pub edition: EditionKey,
    pub media_hash: String,
    pub origin: QuoteOrigin,
    pub source: SourceAction,
    pub source_line: String,
    pub extracted: ExtractedQuote,
    pub block_quote: bool,
    pub locator_kind: LocatorKind,
    pub locator_value: String,
    pub suppress_author: bool,
    pub field: usize,
    pub scroll: usize,
    pub max_scroll: Cell<usize>,
}

impl QuotePreview {
    pub(crate) fn is_pdf(&self) -> bool {
        matches!(self.origin, QuoteOrigin::Pdf { .. })
    }

    pub(crate) fn is_cite_only(&self) -> bool {
        matches!(
            self.origin,
            QuoteOrigin::Pdf {
                cite_only: true,
                ..
            }
        )
    }

    pub(crate) fn toggle_discretionary_hyphens(&mut self) -> bool {
        let QuoteOrigin::Pdf {
            raw_quote: Some(raw),
            dehyphenated_quote: Some(dehyph),
            strip_discretionary_hyphens,
            ..
        } = &mut self.origin
        else {
            return false;
        };
        *strip_discretionary_hyphens = !*strip_discretionary_hyphens;
        let next = if *strip_discretionary_hyphens {
            dehyph.clone()
        } else {
            raw.clone()
        };
        self.extracted = extract_pdf_plain_quote(&next);
        true
    }

    pub(crate) fn formatted_marker(&self) -> Result<String, &'static str> {
        let locator = self.locator_kind.to_cite_locator(&self.locator_value)?;
        citations::format_citation_with_locator(
            self.source.key(),
            self.suppress_author,
            locator.as_ref(),
        )
    }

    pub(crate) fn preview_lines(&self, width: usize) -> Vec<String> {
        wrap_plain(&self.extracted.plain, width.max(12))
    }
}

pub(crate) fn extract_pdf_plain_quote(raw: &str) -> ExtractedQuote {
    let cleaned = sanitize_quote_text(raw);
    let trimmed = cleaned.trim();
    let mut blocks = Vec::new();
    let mut plain_lines = Vec::new();
    for para in trimmed.split(
        "

",
    ) {
        let mut lines = Vec::new();
        for line in para.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            lines.push(vec![QuoteRun {
                text: line.to_owned(),
                style: RunStyle::default(),
            }]);
            plain_lines.push(line.to_owned());
        }
        if !lines.is_empty() {
            blocks.push(QuoteBlock { lines });
        }
    }
    let plain = plain_lines.join(
        "
",
    );
    let word_count = plain.split_whitespace().count();
    ExtractedQuote {
        blocks,
        plain,
        word_count,
    }
}

fn sanitize_quote_text(input: &str) -> String {
    input
        .chars()
        .filter(|&ch| {
            !(ch.is_control() && ch != '\n')
                && !matches!(
                    ch,
                    '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{061C}'
                )
        })
        .collect()
}

fn is_bidi_or_control(ch: char) -> bool {
    (ch.is_control() && ch != '\n')
        || matches!(
            ch,
            '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{061C}'
        )
}

/// Build the exact logical byte stream segments for a block, matching `ChapterLayout` offsets.
fn block_segments(block: &Block) -> Vec<(usize, String, RunStyle, bool)> {
    let mut out = Vec::new();
    match &block.kind {
        BlockKind::Heading { runs, .. }
        | BlockKind::Paragraph { runs }
        | BlockKind::ListItem { runs, .. }
        | BlockKind::BlockQuote { runs, .. } => {
            push_runs(&mut out, runs, 0);
        }
        BlockKind::Preformatted { lines } => {
            let mut cursor = 0usize;
            for (i, vline) in lines.iter().enumerate() {
                if i > 0 {
                    // Explicit newline between verse lines matches layout.rs `byte_cursor += consumed + 1`.
                    out.push((
                        cursor.saturating_sub(1),
                        "\n".to_owned(),
                        RunStyle::default(),
                        false,
                    ));
                }
                let consumed = push_runs(&mut out, &vline.runs, cursor);
                cursor += consumed + 1;
            }
        }
        BlockKind::Table(table) => {
            let mut cursor = 0usize;
            if let Some(caption) = &table.caption {
                out.push((
                    cursor,
                    caption.clone(),
                    RunStyle {
                        strong: true,
                        emphasis: false,
                    },
                    false,
                ));
                cursor += caption.len() + 1;
            }
            for row in &table.rows {
                for field in &row.fields {
                    if cursor > 0 {
                        out.push((
                            cursor.saturating_sub(1),
                            "\n".to_owned(),
                            RunStyle::default(),
                            false,
                        ));
                    }
                    let mut line_len = 0usize;
                    if let Some(header) = &field.header {
                        let text = format!("{header}: ");
                        line_len += text.len();
                        out.push((
                            cursor,
                            text,
                            RunStyle {
                                strong: true,
                                emphasis: false,
                            },
                            false,
                        ));
                    }
                    out.push((
                        cursor + line_len,
                        field.value.clone(),
                        RunStyle::default(),
                        false,
                    ));
                    line_len += field.value.len();
                    cursor += line_len + 1;
                }
            }
        }
        BlockKind::Figure(_) => {
            // Figures are handled by `extract_figure_slices` because console fallback
            // `[Image: {alt}]` and caption runs each map from byte 0 with distinct anchors.
        }
    }
    out
}

fn push_runs(out: &mut Vec<(usize, String, RunStyle, bool)>, runs: &[Run], base: usize) -> usize {
    let mut offset = 0usize;
    for run in runs {
        out.push((base + offset, run.text.clone(), run.style, run.is_note_ref));
        offset += run.text.len();
    }
    offset
}

fn figure_alt_segments(fig: &FigureBlock) -> Vec<(usize, String, RunStyle, bool)> {
    match fig.alt.as_deref() {
        Some(alt) => vec![
            (0, "[Image: ".to_owned(), RunStyle::default(), true),
            (8, alt.to_owned(), RunStyle::default(), false),
            (8 + alt.len(), "]".to_owned(), RunStyle::default(), true),
        ],
        None => vec![(0, "[Image]".to_owned(), RunStyle::default(), true)],
    }
}

/// Slice a contiguous list of `(seg_start, text, style, skip)` segments by inclusive grapheme
/// boundaries computed over the combined logical text, then map back to each segment's style.
fn slice_segments_by_graphemes(
    segs: &[(usize, String, RunStyle, bool)],
    range_start: usize,
    range_end_inclusive: usize,
) -> Vec<(String, RunStyle)> {
    let combined: String = segs.iter().map(|(_, t, _, _)| t.as_str()).collect();
    if combined.is_empty() || range_start >= combined.len() || range_start > range_end_inclusive {
        return Vec::new();
    }

    let mut sel_start = combined.len();
    let mut sel_end = if range_end_inclusive >= combined.len() {
        combined.len()
    } else {
        0
    };
    for (g_start, g) in combined.grapheme_indices(true) {
        let g_end = g_start + g.len();
        if sel_start == combined.len() && range_start < g_end {
            sel_start = g_start;
        }
        if range_end_inclusive < combined.len() && range_end_inclusive < g_end {
            sel_end = g_end;
            break;
        }
    }
    if sel_start >= sel_end {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (seg_start, text, style, skip) in segs {
        if *skip || text.is_empty() {
            continue;
        }
        let seg_end = seg_start + text.len();
        let s = sel_start.max(*seg_start);
        let e = sel_end.min(seg_end);
        if s < e {
            let rel_s = s - seg_start;
            let rel_e = e - seg_start;
            if text.is_char_boundary(rel_s) && text.is_char_boundary(rel_e) {
                out.push((text[rel_s..rel_e].to_owned(), *style));
            }
        }
    }
    out
}

fn extract_figure_slices(
    block: &Block,
    fig: &FigureBlock,
    block_idx: usize,
    start: &LogicalPosition,
    end: &LogicalPosition,
) -> Vec<(String, RunStyle)> {
    let caption_plain: String = fig.caption.iter().map(|r| r.text.as_str()).collect();
    let has_caption = !fig.caption.is_empty();
    let has_alt_notice = fig.alt.as_deref().is_some_and(|alt| alt != caption_plain) || !has_caption;

    let range_start = if block_idx == start.block_index {
        start.byte_offset
    } else {
        0
    };
    let range_end = if block_idx == end.block_index {
        end.byte_offset
    } else {
        usize::MAX
    };

    if !has_caption {
        let alt_segs = figure_alt_segments(fig);
        return slice_segments_by_graphemes(&alt_segs, range_start, range_end);
    }

    let mut cap_segs = Vec::new();
    push_runs(&mut cap_segs, &fig.caption, 0);

    if !has_alt_notice {
        return slice_segments_by_graphemes(&cap_segs, range_start, range_end);
    }

    let alt_segs = figure_alt_segments(fig);
    let start_here = block_idx == start.block_index;
    let end_here = block_idx == end.block_index;
    let start_in_alt = start_here && start.anchor == block.anchor;
    let end_in_alt = end_here && end.anchor == block.anchor;

    let (alt_range, cap_range) = match (start_here, end_here) {
        (false, false) => (Some((0, usize::MAX)), Some((0, usize::MAX))),
        (true, true) => match (start_in_alt, end_in_alt) {
            (true, true) => (Some((start.byte_offset, end.byte_offset)), None),
            (false, false) => (None, Some((start.byte_offset, end.byte_offset))),
            (true, false) => (
                Some((start.byte_offset, usize::MAX)),
                Some((0, end.byte_offset)),
            ),
            (false, true) => (
                Some((end.byte_offset, usize::MAX)),
                Some((0, start.byte_offset)),
            ),
        },
        (true, false) => {
            if start_in_alt {
                (Some((start.byte_offset, usize::MAX)), Some((0, usize::MAX)))
            } else {
                (None, Some((start.byte_offset, usize::MAX)))
            }
        }
        (false, true) => {
            if end_in_alt {
                (Some((0, end.byte_offset)), None)
            } else {
                (Some((0, usize::MAX)), Some((0, end.byte_offset)))
            }
        }
    };

    let mut pieces = Vec::new();
    if let Some((a_start, a_end)) = alt_range {
        pieces.extend(slice_segments_by_graphemes(&alt_segs, a_start, a_end));
    }
    if let Some((c_start, c_end)) = cap_range {
        let cap_pieces = slice_segments_by_graphemes(&cap_segs, c_start, c_end);
        if !pieces.is_empty() && !cap_pieces.is_empty() {
            pieces.push(("\n".to_owned(), RunStyle::default()));
        }
        pieces.extend(cap_pieces);
    }
    pieces
}

/// Extract the selected logical quote from a single EPUB spine item (`ChapterStream`).
///
/// Both `start` and `end` are inclusive grapheme positions matching `Reader`'s selection highlight.
pub(crate) fn extract_quote(
    chapter: &ChapterStream,
    start: &LogicalPosition,
    end: &LogicalPosition,
) -> Result<ExtractedQuote, String> {
    let (start, end) =
        if (start.block_index, start.byte_offset) <= (end.block_index, end.byte_offset) {
            (start, end)
        } else {
            (end, start)
        };
    if start.block_index >= chapter.blocks.len() || end.block_index >= chapter.blocks.len() {
        return Err("The selected passage is no longer available.".to_owned());
    }

    let mut blocks = Vec::new();
    let mut plain_blocks = Vec::new();
    let mut total_bytes = 0usize;

    for (block_idx, block) in chapter
        .blocks
        .iter()
        .enumerate()
        .take(end.block_index + 1)
        .skip(start.block_index)
    {
        let slices = match &block.kind {
            BlockKind::Figure(fig) => extract_figure_slices(block, fig, block_idx, start, end),
            _ => {
                let segs = block_segments(block);
                let range_start = if block_idx == start.block_index {
                    start.byte_offset
                } else {
                    0
                };
                let range_end = if block_idx == end.block_index {
                    end.byte_offset
                } else {
                    usize::MAX
                };
                slice_segments_by_graphemes(&segs, range_start, range_end)
            }
        };

        let mut lines: Vec<Vec<QuoteRun>> = vec![Vec::new()];
        for (slice, style) in slices {
            let cleaned = sanitize_quote_text(&slice);
            if cleaned.is_empty() {
                continue;
            }
            let mut parts = cleaned.split('\n').peekable();
            while let Some(part) = parts.next() {
                if !part.is_empty()
                    && let Some(current) = lines.last_mut()
                {
                    if let Some(last) = current.last_mut()
                        && last.style == style
                    {
                        last.text.push_str(part);
                    } else {
                        current.push(QuoteRun {
                            text: part.to_owned(),
                            style,
                        });
                    }
                }
                if parts.peek().is_some() {
                    lines.push(Vec::new());
                }
            }
        }

        // Keep blank lines between the first and last lines with text.
        let mut nonblank = lines.iter().enumerate().filter_map(|(index, line)| {
            line.iter()
                .any(|run| !run.text.trim().is_empty())
                .then_some(index)
        });
        let Some(first) = nonblank.next() else {
            continue;
        };
        let last = nonblank.next_back().unwrap_or(first);
        lines.truncate(last + 1);
        lines.drain(..first);
        trim_line_edges(&mut lines);
        let block_plain: String = lines
            .iter()
            .map(|line| line.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        if block_plain.trim().is_empty() {
            continue;
        }
        total_bytes += block_plain.len() + if plain_blocks.is_empty() { 0 } else { 2 };
        if total_bytes > MAX_QUOTE_BYTES {
            return Err("Selection is too long to quote (up to 4 KiB).".to_owned());
        }
        plain_blocks.push(block_plain);
        blocks.push(QuoteBlock { lines });
    }

    if blocks.is_empty() {
        return Err("Select words in the book to quote.".to_owned());
    }
    let plain = plain_blocks.join("\n\n");
    let word_count = plain.split_whitespace().count();
    Ok(ExtractedQuote {
        blocks,
        plain,
        word_count,
    })
}

fn trim_line_edges(lines: &mut [Vec<QuoteRun>]) {
    for line in lines.iter_mut() {
        while let Some(first) = line.first_mut() {
            let trimmed = first.text.trim_start();
            if trimmed.is_empty() {
                line.remove(0);
            } else {
                first.text = trimmed.to_owned();
                break;
            }
        }
        while let Some(last) = line.last_mut() {
            let trimmed = last.text.trim_end();
            if trimmed.is_empty() {
                line.pop();
            } else {
                last.text = trimmed.to_owned();
                break;
            }
        }
    }
}

/// Escape literal Markdown syntax, apparent citation markers (`[@...]`), and `%%` note delimiters.
pub(crate) fn escape_literal_markdown(text: &str, line_start: bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut at_line_start = line_start;
    let mut leading_digits = 0usize;

    while i < bytes.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_bidi_or_control(ch) {
            i += ch.len_utf8();
            continue;
        }
        if at_line_start {
            if ch.is_ascii_digit() {
                leading_digits += 1;
                out.push(ch);
                i += 1;
                continue;
            }
            if leading_digits > 0 && matches!(ch, '.' | ')') {
                out.push('\\');
                out.push(ch);
                at_line_start = false;
                leading_digits = 0;
                i += 1;
                continue;
            }
            if leading_digits == 0 && matches!(ch, '-' | '+' | '=') {
                out.push('\\');
                out.push(ch);
                at_line_start = false;
                i += 1;
                continue;
            }
            at_line_start = false;
            leading_digits = 0;
        }
        match ch {
            '\\' | '*' | '_' | '`' | '~' | '[' | ']' | '<' | '>' | '#' | '!' | '|' | '&' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }
    citations::escape_quote_percent_delimiters(&out)
}

fn format_styled_run(run: &QuoteRun, line_start: bool) -> String {
    if !run.style.strong && !run.style.emphasis {
        return escape_literal_markdown(&run.text, line_start);
    }
    let trimmed_start = run.text.trim_start();
    let lead_len = run.text.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end();
    let trail_start = lead_len + trimmed.len();
    if trimmed.is_empty() {
        return run.text.clone();
    }
    let lead = &run.text[..lead_len];
    let trail = &run.text[trail_start..];
    let body = escape_literal_markdown(trimmed, false);
    let delim = match (run.style.strong, run.style.emphasis) {
        (true, true) => "***",
        (true, false) => "**",
        (false, true) => "*",
        (false, false) => "",
    };
    format!("{lead}{delim}{body}{delim}{trail}")
}

fn format_line_runs(runs: &[QuoteRun], line_start: bool) -> String {
    let mut out = String::new();
    for (idx, run) in runs.iter().enumerate() {
        out.push_str(&format_styled_run(run, line_start && idx == 0));
    }
    out
}

fn strip_trailing_inline_punct(extracted: &ExtractedQuote) -> (Vec<QuoteBlock>, Option<char>) {
    let mut cloned = extracted.blocks.clone();
    if matches!(extracted.plain.trim(), "." | ",") {
        return (cloned, None);
    }
    let Some(last_block) = cloned.last_mut() else {
        return (cloned, None);
    };
    let Some(last_line) = last_block.lines.last_mut() else {
        return (cloned, None);
    };
    let Some(last_run) = last_line.last_mut() else {
        return (cloned, None);
    };
    let trimmed = last_run.text.trim_end();
    if trimmed.ends_with("...") || trimmed.ends_with('…') {
        return (cloned, None);
    }
    if let Some(ch) = trimmed.chars().last() {
        if matches!(ch, '.' | ',') {
            let cut = trimmed.len() - ch.len_utf8();
            last_run.text.truncate(cut);
            return (cloned, Some('.'));
        }
        if matches!(ch, '?' | '!') {
            return (cloned, Some('.'));
        }
    }
    (cloned, None)
}

/// Format an extracted quote and citation marker as trusted Markdown for MLA 9 export.
pub(crate) fn format_quote_markdown(
    extracted: &ExtractedQuote,
    block_quote: bool,
    marker: &str,
    before_cursor: &str,
    after_cursor: &str,
) -> String {
    if block_quote {
        let mut out = String::new();
        if !before_cursor.is_empty() {
            if before_cursor.ends_with("\n\n") {
                // Already at start of a fresh paragraph.
            } else if before_cursor.ends_with('\n') {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        for (b_idx, block) in extracted.blocks.iter().enumerate() {
            if b_idx > 0 {
                out.push_str("\n>\n");
            }
            for (l_idx, line) in block.lines.iter().enumerate() {
                if l_idx > 0 {
                    out.push_str("\\\n");
                }
                out.push_str("> ");
                out.push_str(&format_line_runs(line, true));
            }
        }
        out.push(' ');
        out.push_str(marker);
        if !after_cursor.trim().is_empty() {
            if after_cursor.starts_with("\n\n") {
                // Already followed by a blank line.
            } else if after_cursor.starts_with('\n') {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        out
    } else {
        let (adjusted, trailing_period) = strip_trailing_inline_punct(extracted);
        let mut pieces = Vec::new();
        for block in &adjusted {
            for line in &block.lines {
                let text = format_line_runs(line, false);
                if !text.trim().is_empty() {
                    pieces.push(text);
                }
            }
        }
        let body = pieces.join(" / ");
        let prefix = if before_cursor
            .graphemes(true)
            .next_back()
            .is_some_and(|cluster| cluster.chars().any(char::is_alphanumeric))
        {
            " "
        } else {
            ""
        };
        let suffix = if after_cursor.starts_with(char::is_alphanumeric) {
            " "
        } else {
            ""
        };
        match trailing_period {
            Some(p) => format!("{prefix}\"{body}\" {marker}{p}{suffix}"),
            None => format!("{prefix}\"{body}\" {marker}{suffix}"),
        }
    }
}

fn wrap_plain(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let mut current = String::new();
        let mut cells = 0;
        for part in raw_line.split_word_bounds() {
            if cells > 0 && !part.trim().is_empty() && cells + part.width() > width {
                out.push(std::mem::take(&mut current));
                cells = 0;
            }
            for grapheme in part.graphemes(true) {
                let size = grapheme.width();
                if cells > 0 && cells + size > width {
                    out.push(std::mem::take(&mut current));
                    cells = 0;
                }
                current.push_str(grapheme);
                cells += size;
            }
        }
        out.push(current);
    }
    out
}

pub(super) fn draw_quote<'a>(
    quote: &QuotePreview,
    inner: Rect,
    active: Style,
    t: &Theme,
    lines: &mut Vec<Line<'a>>,
    has_notice: bool,
) -> &'static str {
    let width = usize::from(inner.width);
    let dim = Style::default().fg(t.dim);

    lines.push(Line::from(truncate(
        &format!("Target: {} · {}", quote.project_name, quote.document_name),
        width,
    )));
    lines.push(Line::from(truncate(
        &format!(
            "Source: {} ({}) · {}",
            quote.source.key(),
            quote.source.status_label(),
            quote.source_line
        ),
        width,
    )));

    if let QuoteOrigin::Pdf {
        page_index,
        page_count,
        page_label,
        raw_quote,
        strip_discretionary_hyphens,
        ..
    } = &quote.origin
    {
        let page_ctx = match page_label.as_deref() {
            Some(lbl) => format!(
                "PDF: File page {} of {page_count} · PDF page label: {lbl}",
                page_index + 1
            ),
            None => format!("PDF: File page {} of {page_count}", page_index + 1),
        };
        lines.push(Line::styled(truncate(&page_ctx, width), dim));
        if raw_quote.is_some() {
            let hyph_status = if *strip_discretionary_hyphens {
                "Line-end hyphens: removed (H to keep)"
            } else {
                "Line-end hyphens: kept (H to remove)"
            };
            lines.push(Line::styled(truncate(hyph_status, width), dim));
        }
    }

    if !quote.is_cite_only() {
        let style_label = if quote.block_quote {
            "Style: [Block quote]"
        } else {
            "Style: [Inline quotation]"
        };
        lines.push(Line::styled(
            truncate(style_label, width),
            if quote.field == 0 {
                active
            } else {
                Style::default()
            },
        ));
    }

    lines.push(Line::styled(
        truncate(&format!("Locator: [{}]", quote.locator_kind.label()), width),
        if quote.field == 1 {
            active
        } else {
            Style::default()
        },
    ));

    if quote.locator_kind == LocatorKind::None {
        lines.push(Line::styled(truncate("Value: (none)", width), dim));
    } else {
        let style = if quote.field == 2 {
            active
        } else {
            Style::default()
        };
        // The tick, the citation, the quote, the keys and a notice each need a row after it.
        let after = 4 + usize::from(has_notice);
        let room = usize::from(inner.height).saturating_sub(lines.len() + after);
        for row in whole_rows(&format!("Value: [{}]", quote.locator_value), width, room) {
            lines.push(Line::styled(row, style));
        }
    }

    lines.push(Line::styled(
        truncate(
            &format!(
                "[{}] Author named in my sentence",
                if quote.suppress_author { "x" } else { " " }
            ),
            width,
        ),
        if quote.field == 3 {
            active
        } else {
            Style::default()
        },
    ));

    let cite_preview = match quote.formatted_marker() {
        Ok(marker) => format!("Citation: {marker}"),
        Err(reason) => format!("Citation: ({reason})"),
    };
    // The keys, a notice and a row of the quote have to fit below it.
    let below = 2 + usize::from(has_notice);
    let room = usize::from(inner.height).saturating_sub(lines.len() + below);
    for row in whole_rows(&cite_preview, width, room) {
        lines.push(Line::styled(row, dim));
    }

    let reserved = lines.len() + 1 + usize::from(has_notice);
    let room = usize::from(inner.height).saturating_sub(reserved).max(1);
    let wrapped = quote.preview_lines(width.saturating_sub(2));
    let max_scroll = wrapped.len().saturating_sub(room);
    quote.max_scroll.set(max_scroll);
    let start = quote.scroll.min(max_scroll);
    for row in wrapped.iter().skip(start).take(room) {
        lines.push(Line::from(truncate(&format!("  {row}"), width)));
    }

    match quote.field {
        2 => "Tab field   Type a value   ↑/↓ scroll   Enter insert   Esc cancel",
        3 => "Tab field   Space tick or untick   ↑/↓ scroll   Enter insert   Esc cancel",
        _ => "Tab field   ←/→/Space change   ↑/↓ scroll   Enter insert   Esc cancel",
    }
}

/// All of `text`, on as many rows as it takes: Enter puts all of it in the draft. If there is no `room`
/// for that, the last row says so.
fn whole_rows(text: &str, width: usize, room: usize) -> Vec<String> {
    use grimoire_core::unicode_width::UnicodeWidthStr;
    let mut rows = vec![String::new()];
    let mut used = 0;
    for letter in text.graphemes(true) {
        let wide = letter.width();
        if used + wide > width.max(2) {
            rows.push(String::new());
            used = 0;
        }
        used += wide;
        if let Some(row) = rows.last_mut() {
            row.push_str(letter);
        }
    }
    if rows.len() > room.max(1) {
        rows.truncate(room.max(1));
        if let Some(row) = rows.last_mut() {
            let last = row.graphemes(true).next_back().map_or(0, str::len);
            row.truncate(row.len() - last);
            row.push('…');
        }
    }
    rows
}

pub(super) fn append_locator(
    quote: &mut QuotePreview,
    input: impl Iterator<Item = char>,
    notice: &mut String,
) {
    for c in input.filter(|c| !c.is_control()) {
        if quote.locator_value.len() + c.len_utf8() > citations::MAX_LOCATOR_BYTES {
            *notice = "Keep the locator within 64 UTF-8 bytes.".into();
            return;
        }
        quote.locator_value.push(c);
        notice.clear();
    }
}

pub(super) fn on_quote_key(quote: &mut QuotePreview, key: Key, notice: &mut String) -> bool {
    match key {
        Key::Tab => {
            quote.field = next_field(quote.field, quote.locator_kind, quote.is_cite_only(), true);
        }
        Key::BackTab => {
            quote.field = next_field(quote.field, quote.locator_kind, quote.is_cite_only(), false);
        }
        Key::Char('h' | 'H') if quote.field != 2 => {
            if quote.toggle_discretionary_hyphens() {
                notice.clear();
            }
        }
        Key::Up => {
            let limit = quote.max_scroll.get();
            quote.scroll = quote.scroll.min(limit).saturating_sub(1);
        }
        Key::Down => {
            let limit = quote.max_scroll.get();
            quote.scroll = quote.scroll.min(limit).saturating_add(1).min(limit);
        }
        Key::PageUp => {
            let limit = quote.max_scroll.get();
            quote.scroll = quote.scroll.min(limit).saturating_sub(6);
        }
        Key::PageDown => {
            let limit = quote.max_scroll.get();
            quote.scroll = quote.scroll.min(limit).saturating_add(6).min(limit);
        }
        Key::Left | Key::Right | Key::Char(' ') if quote.field == 0 => {
            quote.block_quote = !quote.block_quote;
            notice.clear();
        }
        Key::Left if quote.field == 1 => {
            quote.locator_kind = quote.locator_kind.prev();
            notice.clear();
        }
        Key::Right | Key::Char(' ') if quote.field == 1 => {
            quote.locator_kind = quote.locator_kind.next();
            notice.clear();
        }
        Key::Char(' ') if quote.field == 3 => {
            quote.suppress_author = !quote.suppress_author;
            notice.clear();
        }
        Key::Enter => {
            if let Err(reason) = quote.formatted_marker() {
                *notice = reason.to_owned();
                return false;
            }
            return true;
        }
        Key::Backspace if quote.field == 2 && quote.locator_kind != LocatorKind::None => {
            quote.locator_value.pop();
            notice.clear();
        }
        Key::Delete if quote.field == 2 && quote.locator_kind != LocatorKind::None => {
            quote.locator_value.clear();
            notice.clear();
        }
        Key::Char(c)
            if quote.field == 2 && quote.locator_kind != LocatorKind::None && !c.is_control() =>
        {
            append_locator(quote, std::iter::once(c), notice);
        }
        _ => (),
    }
    false
}

fn next_field(current: usize, kind: LocatorKind, cite_only: bool, forward: bool) -> usize {
    let mut next = current;
    for _ in 0..4 {
        next = if forward {
            (next + 1) % 4
        } else {
            (next + 3) % 4
        };
        if next == 0 && cite_only {
            continue;
        }
        if next == 2 && kind == LocatorKind::None {
            continue;
        }
        return next;
    }
    next
}

impl App {
    pub(super) fn quote_write_target(&self) -> Result<(Target, String, String)> {
        let Some(i) = self.open else {
            anyhow::bail!("Put the cursor in Write first.");
        };
        anyhow::ensure!(
            self.focus.is_editor() && self.focus.pane() == Some(self.views.active),
            "Put the cursor in Write first."
        );
        let node = self
            .project
            .nodes
            .get(i)
            .context("Put the cursor in Write first.")?;
        anyhow::ensure!(
            !node.read_only
                && !node.never_read()
                && matches!(
                    node.area,
                    grimoire_core::project::Area::Manuscript
                        | grimoire_core::project::Area::Notes
                        | grimoire_core::project::Area::Research
                ),
            "Put the cursor in an editable Write document first."
        );
        anyhow::ensure!(
            !self.editor.has_selection(),
            "Put the insertion cursor in Write first."
        );
        let target = Target {
            document: node.path.clone(),
            pane: self.views.active,
            position: (self.editor.cy, self.editor.cx),
            revision: Fingerprint::of(&self.editor.text()),
        };
        let project_name = if self.project.meta.title.trim().is_empty() {
            self.project.root.file_name().map_or_else(
                || "Project".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            )
        } else {
            self.project.meta.title.clone()
        };
        let document_name = if node.title.trim().is_empty() {
            node.path.file_name().map_or_else(
                || "Document".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            )
        } else {
            node.title.clone()
        };
        Ok((target, project_name, document_name))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn open_quote_into_draft(&mut self) {
        if self.pdf_book_open() {
            self.open_pdf_quote_preview(false);
            return;
        }
        if self.defer_epub_quote() {
            return;
        }
        let result = self.build_quote_preview();
        match result {
            Ok((snapshot, preview)) => {
                self.msg.clear();
                self.overlay = Overlay::ProjectSources(Box::new(SourceDialog {
                    book: self.project.root.clone(),
                    snapshot: Some(snapshot),
                    page: Page::Quote(Box::new(preview)),
                    query: String::new(),
                    selected: 0,
                    notice: String::new(),
                    library: Vec::new(),
                    staged: Default::default(),
                    catalogue: None,
                    catalogue_view: None,
                    editing_citation: None,
                }));
            }
            Err(error) => {
                self.msg = format!("{error:#}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn build_quote_preview(&mut self) -> Result<(sources::Snapshot, QuotePreview)> {
        let (edition, media_hash, spine_index, start, end, extracted, suggested) = {
            let (edition, media_hash, package, chapter, spine_index, start, end) = self
                .epub_quote_context()
                .context("Select words in the book first (v, then Shift+arrows).")?;
            let extracted = extract_quote(chapter, &start, &end).map_err(anyhow::Error::msg)?;
            let suggested = suggest_locator(package, chapter, &start.anchor, &end.anchor);
            (
                edition,
                media_hash,
                spine_index,
                start,
                end,
                extracted,
                suggested,
            )
        };

        let (target, project_name, document_name) = self.quote_write_target()?;
        let snapshot = sources::Snapshot::open(&self.project.root)?;
        let store = self
            .commonplace_store_if_present()?
            .context("Commonplace is unavailable.")?;
        let current = store
            .edition(edition)
            .map_err(anyhow::Error::msg)?
            .context("The Commonplace edition is unavailable.")?;
        let bibliography = current.source_bibliography();
        let fingerprint = sources::library_fingerprint(&bibliography)?;
        let identity = library_identity(edition);

        let existing = snapshot.sources.iter().find_map(|(key, record)| {
            let link = sources::library_provenance(record)?;
            (link.identity == identity).then(|| (key.to_owned(), record.clone()))
        });

        let source = if let Some((key, record)) = existing {
            if let Some(proposed) = sources::proposed_library_update(&record, &bibliography)? {
                SourceAction::Update {
                    key,
                    before: record,
                    proposed,
                    fingerprint,
                }
            } else {
                SourceAction::Existing {
                    key,
                    record,
                    fingerprint,
                }
            }
        } else {
            let pick = library_pick(Some(&snapshot.sources), edition, identity, &bibliography)?;
            SourceAction::Add { pick, fingerprint }
        };

        let source_preview = source_line(source.record());
        let (locator_kind, locator_value) = LocatorKind::from_suggested(&suggested);
        let block_quote = extracted.blocks.len() > 1
            || extracted.blocks.iter().any(|b| b.lines.len() > 1)
            || extracted.word_count >= 40;

        Ok((
            snapshot,
            QuotePreview {
                target,
                project_name,
                document_name,
                edition,
                media_hash,
                origin: QuoteOrigin::Epub {
                    spine_index,
                    selection: (start, end),
                },
                source,
                source_line: source_preview,
                extracted,
                block_quote,
                locator_kind,
                locator_value,
                suppress_author: false,
                field: 0,
                scroll: 0,
                max_scroll: Cell::new(usize::MAX),
            },
        ))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn open_cite_pdf_page(&mut self) {
        self.open_pdf_quote_preview(true);
    }

    #[cfg(target_os = "linux")]
    fn open_pdf_quote_preview(&mut self, cite_only: bool) {
        match self.build_pdf_quote_preview(cite_only) {
            Ok((snapshot, preview)) => {
                self.msg.clear();
                self.overlay = Overlay::ProjectSources(Box::new(SourceDialog {
                    book: self.project.root.clone(),
                    snapshot: Some(snapshot),
                    page: Page::Quote(Box::new(preview)),
                    query: String::new(),
                    selected: 0,
                    notice: String::new(),
                    library: Vec::new(),
                    staged: Default::default(),
                    catalogue: None,
                    catalogue_view: None,
                    editing_citation: None,
                }));
            }
            Err(error) => {
                self.msg = format!("{error:#}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn build_pdf_quote_preview(
        &mut self,
        cite_only: bool,
    ) -> Result<(sources::Snapshot, QuotePreview)> {
        let ctx = self.pdf_quote_context(!cite_only).with_context(|| {
            if cite_only {
                "Open a PDF page first."
            } else {
                "Select words on this PDF page first (v, then Shift+arrows)."
            }
        })?;
        let (extracted, selection_range, raw_quote, dehyphenated_quote) = if cite_only {
            (
                ExtractedQuote {
                    blocks: Vec::new(),
                    plain: String::new(),
                    word_count: 0,
                },
                None,
                None,
                None,
            )
        } else {
            let snap = ctx
                .selection
                .as_ref()
                .context("Select words on this PDF page first (v, then Shift+arrows).")?;
            anyhow::ensure!(
                snap.raw_quote.len() <= MAX_QUOTE_BYTES,
                "Selection is too long to quote at once (4 KiB limit)."
            );
            let extracted = extract_pdf_plain_quote(&snap.raw_quote);
            anyhow::ensure!(
                !extracted.plain.is_empty(),
                "Select words on this PDF page first (v, then Shift+arrows)."
            );
            let raw = snap
                .has_discretionary_hyphen
                .then(|| snap.raw_quote.clone());
            let dehyph = snap
                .has_discretionary_hyphen
                .then(|| snap.dehyphenated_quote.clone());
            (extracted, Some(snap.range), raw, dehyph)
        };

        let (target, project_name, document_name) = self.quote_write_target()?;
        let snapshot = sources::Snapshot::open(&self.project.root)?;
        let store = self
            .commonplace_store_if_present()?
            .context("Commonplace is unavailable.")?;
        let current = store
            .edition(ctx.edition)
            .map_err(anyhow::Error::msg)?
            .context("The Commonplace edition is unavailable.")?;
        let bibliography = current.source_bibliography();
        let fingerprint = sources::library_fingerprint(&bibliography)?;
        let identity = library_identity(ctx.edition);

        let existing = snapshot.sources.iter().find_map(|(key, record)| {
            let link = sources::library_provenance(record)?;
            (link.identity == identity).then(|| (key.to_owned(), record.clone()))
        });

        let source = if let Some((key, record)) = existing {
            if let Some(proposed) = sources::proposed_library_update(&record, &bibliography)? {
                SourceAction::Update {
                    key,
                    before: record,
                    proposed,
                    fingerprint,
                }
            } else {
                SourceAction::Existing {
                    key,
                    record,
                    fingerprint,
                }
            }
        } else {
            let pick = library_pick(
                Some(&snapshot.sources),
                ctx.edition,
                identity,
                &bibliography,
            )?;
            SourceAction::Add { pick, fingerprint }
        };

        let source_preview = source_line(source.record());
        let suggested_label = ctx
            .page_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        // On a labelled PDF, suggest the PDF page label as PrintedPage.
        // On an unlabelled PDF, leave the citation locator blank while allowing
        // the writer to type a printed page directly in the Value field.
        let (locator_kind, locator_value) = match suggested_label {
            Some(label) => (LocatorKind::PrintedPage, label),
            None => (LocatorKind::PrintedPage, String::new()),
        };
        let block_quote = !cite_only
            && (extracted.blocks.len() > 1
                || extracted.blocks.iter().any(|b| b.lines.len() > 1)
                || extracted.word_count >= 40);

        Ok((
            snapshot,
            QuotePreview {
                target,
                project_name,
                document_name,
                edition: ctx.edition,
                media_hash: ctx.media_hash,
                origin: QuoteOrigin::Pdf {
                    page_index: ctx.page_index,
                    page_count: ctx.page_count,
                    page_label: ctx.page_label,
                    selection_range,
                    cite_only,
                    raw_quote,
                    dehyphenated_quote,
                    strip_discretionary_hyphens: false,
                },
                source,
                source_line: source_preview,
                extracted,
                block_quote,
                locator_kind,
                locator_value,
                suppress_author: false,
                field: if cite_only { 2 } else { 0 },
                scroll: 0,
                max_scroll: Cell::new(usize::MAX),
            },
        ))
    }

    pub(super) fn insert_quote(&mut self, quote: &QuotePreview, from: &SourceDialog) -> Result<()> {
        // 1. Revalidate selected book and edition in the reader.
        #[cfg(target_os = "linux")]
        match &quote.origin {
            QuoteOrigin::Epub {
                spine_index: expected_spine,
                selection: expected_selection,
            } => {
                let (edition, media_hash, _, _, spine_index, start, end) = self
                    .epub_quote_context()
                    .context("The selection changed. Open Quote into draft again.")?;
                anyhow::ensure!(
                    edition == quote.edition && media_hash == quote.media_hash,
                    "The open book or edition changed. Open Quote into draft again."
                );
                anyhow::ensure!(
                    spine_index == *expected_spine && (start, end) == *expected_selection,
                    "The selection changed. Open Quote into draft again."
                );
            }
            QuoteOrigin::Pdf {
                page_index: expected_page,
                selection_range: expected_range,
                cite_only,
                ..
            } => {
                let ctx = self
                    .pdf_quote_context(!cite_only)
                    .context("The open PDF or selection changed. Open Quote into draft again.")?;
                anyhow::ensure!(
                    ctx.edition == quote.edition
                        && ctx.media_hash == quote.media_hash
                        && ctx.page_index == *expected_page,
                    "The open PDF or page changed. Open Quote into draft again."
                );
                if !cite_only {
                    anyhow::ensure!(
                        ctx.selection.as_ref().map(|s| s.range) == *expected_range,
                        "The selection changed. Open Quote into draft again."
                    );
                }
            }
        }

        // 2. Revalidate Write target, document claims, read-only, and disk fingerprint.
        let i = self.citation_target(&quote.target, &from.book)?;
        self.ensure_document_claims()?;
        self.check_document(quote.target.pane)?;
        let node = &self.project.nodes[i];
        anyhow::ensure!(
            !node.read_only && node.seen.is_some() && Fingerprint::read(&node.path) == node.seen,
            "The draft changed on disk. Reopen it before quoting."
        );

        // 3. Validate citation marker and locator.
        let marker = quote.formatted_marker().map_err(anyhow::Error::msg)?;

        // 4. Revalidate Commonplace edition provenance & fingerprint and project sources snapshot.
        let mut on_disk = sources::Snapshot::open(&from.book)?;
        let previous = &from
            .snapshot
            .as_ref()
            .context("The project source list is unavailable.")?
            .sources;
        let current = self
            .commonplace_store_if_present()?
            .context("Commonplace is unavailable.")?
            .edition(quote.edition)
            .map_err(anyhow::Error::msg)?
            .context("The Commonplace edition is unavailable.")?;
        anyhow::ensure!(
            sources::library_fingerprint(&current.source_bibliography())?
                == quote.source.fingerprint(),
            "The Commonplace edition changed. Open Quote into draft again."
        );

        let same_snapshot = on_disk.sources.iter().count() == previous.iter().count()
            && on_disk
                .sources
                .iter()
                .all(|(k, v)| previous.get(k) == Some(v));
        anyhow::ensure!(
            same_snapshot,
            "The project source list changed on disk. Open Quote into draft again."
        );

        let needs_save = match &quote.source {
            SourceAction::Existing { key, record, .. } => {
                anyhow::ensure!(
                    on_disk.sources.get(key) == Some(record),
                    "The project source changed. Open Quote into draft again."
                );
                false
            }
            SourceAction::Update {
                key,
                before,
                proposed,
                ..
            } => {
                anyhow::ensure!(
                    on_disk.sources.get(key) == Some(before),
                    "The project source changed. Open Quote into draft again."
                );
                on_disk.sources.update(key, proposed.clone())?;
                true
            }
            SourceAction::Add { pick, .. } => {
                anyhow::ensure!(
                    on_disk.sources.get(&pick.key).is_none() && previous.get(&pick.key).is_none(),
                    "A project source now uses that key. Open Quote into draft again."
                );
                on_disk.sources.add(pick.record.clone())?;
                true
            }
        };

        // 5. Compute the formatted quote + marker using cursor context and verify the marker
        //    will be recognized by the citation scanner (not trapped inside code) BEFORE saving.
        let (before_cursor, after_cursor) = text_around_cursor(&self.editor);
        let inserted = if quote.is_cite_only() {
            let needs_space = before_cursor
                .chars()
                .last()
                .is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '['));
            if needs_space {
                format!(" {marker}")
            } else {
                marker.clone()
            }
        } else {
            format_quote_markdown(
                &quote.extracted,
                quote.block_quote,
                &marker,
                &before_cursor,
                &after_cursor,
            )
        };
        validate_quote_insertion(&before_cursor, &inserted, &after_cursor, &marker)?;

        // 6. Persist the accepted source record FIRST. On failure, leave draft untouched.
        if needs_save {
            on_disk.save(&from.book)?;
            #[cfg(test)]
            AFTER_QUOTE_SOURCE_SAVE.with(|hook| {
                if let Some(edit) = hook.take() {
                    edit(&self.project.nodes[i].path);
                }
            });
            self.sources_saved();
        }

        let node = &self.project.nodes[i];
        anyhow::ensure!(
            Fingerprint::read(&node.path) == node.seen,
            if needs_save {
                "The draft changed on disk. The source was saved. Reopen the draft before quoting."
            } else {
                "The draft changed on disk. Reopen it before quoting."
            }
        );

        // In paired mode, take focus to the Write target for the checked edit.
        if matches!(self.pair.mode, pair::Mode::Pair | pair::Mode::Focus)
            && self
                .pair
                .saved
                .as_ref()
                .is_some_and(|layout| layout.contains(DeskView::Write))
        {
            self.pair.switch(self.desk_view, DeskView::Write);
            self.activate_paired_view(DeskView::Write);
        }

        self.editor
            .insert_str_as(&inserted, grimoire_core::measure::Origin::Programmatic);
        self.flush();

        #[cfg(target_os = "linux")]
        match quote.origin {
            QuoteOrigin::Epub { .. } => self.clear_epub_selection(),
            QuoteOrigin::Pdf { .. } => self.clear_pdf_selection(),
        }
        Ok(())
    }
}

#[cfg(test)]
type AfterSourceSave = std::cell::Cell<Option<fn(&std::path::Path)>>;

#[cfg(test)]
thread_local! {
    pub(crate) static AFTER_QUOTE_SOURCE_SAVE: AfterSourceSave = const { std::cell::Cell::new(None) };
}

fn validate_quote_insertion(
    before_cursor: &str,
    inserted: &str,
    after_cursor: &str,
    marker: &str,
) -> Result<()> {
    let marker_rel = inserted
        .rfind(marker)
        .context("The citation marker could not be placed here.")?;
    let bracket_len = marker.find(']').map_or(marker.len(), |i| i + 1);
    let insert_start = before_cursor.len();
    let insert_len = inserted.len();
    let marker_start = insert_start + marker_rel;
    let expected_range = marker_start..(marker_start + bracket_len);
    let has_locator_note = marker.len() > bracket_len;
    let locator_note_range =
        has_locator_note.then_some((marker_start + bracket_len, marker_start + marker.len()));

    let original = format!("{before_cursor}{after_cursor}");
    let candidate = format!("{before_cursor}{inserted}{after_cursor}");

    // 1. Check the export's own private-note ranges (`notes::note_ranges`, used by
    //    `PreparedCitations::from_raw`): refuse if the cursor is inside a `%% ... %%` note
    //    (or splitting `%%`), or if the insertion changes which existing text is inside a note
    //    (for example an unmatched `%%` pairing with `%%wros-locator ...%%`).
    let orig_notes = grimoire_core::notes::note_ranges(&original);
    let splits_fence = before_cursor.ends_with('%') && after_cursor.starts_with('%');
    let cursor_in_note = splits_fence
        || orig_notes.iter().any(|&(a, b)| {
            (a < insert_start && insert_start < b)
                || (insert_start == b
                    && (b.saturating_sub(a) < 4 || !original[a..b].ends_with("%%")))
        });
    anyhow::ensure!(
        !cursor_in_note,
        "Move the cursor out of a %% private note before quoting."
    );

    let mut expected_notes: Vec<(usize, usize)> = orig_notes
        .iter()
        .map(|&(a, b)| {
            if b <= insert_start {
                (a, b)
            } else {
                (a + insert_len, b + insert_len)
            }
        })
        .collect();
    if let Some(loc_range) = locator_note_range {
        expected_notes.push(loc_range);
        expected_notes.sort_by_key(|&(a, _)| a);
    }
    let cand_notes = grimoire_core::notes::note_ranges(&candidate);
    anyhow::ensure!(
        cand_notes == expected_notes,
        "An unclosed %% private note in this draft would hide text when inserting this citation. Close or remove the %% note first."
    );

    // 2. Verify the citation scanner recognizes the marker at the inserted position
    //    (not trapped inside a code block, inline code, link, or HTML block).
    let marker_recognized = citations::markers(&candidate)
        .iter()
        .any(|m| m.range == expected_range && m.items.is_ok());
    anyhow::ensure!(
        marker_recognized,
        "Move the cursor out of a code block or inline code before quoting."
    );

    // 3. Verify the marker (and any attached wros-locator) survives export's own
    //    `PreparedCitations::from_raw` pass.
    let before_prepared = citations::PreparedCitations::from_raw(&original);
    let after_prepared = citations::PreparedCitations::from_raw(&candidate);
    let before_ok = before_prepared
        .markers()
        .iter()
        .filter(|m| m.items.is_ok())
        .count();
    let after_markers = after_prepared.markers();
    let after_ok = after_markers.iter().filter(|m| m.items.is_ok()).count();
    let bracket_text = &marker[..bracket_len];
    let public_marker_ok = after_ok == before_ok + 1
        && after_markers.iter().any(|m| {
            after_prepared.public_text.get(m.range.clone()) == Some(bracket_text)
                && m.items.as_ref().is_ok_and(|items| {
                    !has_locator_note || (items.len() == 1 && items[0].locator.is_some())
                })
        });
    anyhow::ensure!(
        public_marker_ok,
        "Move the cursor into ordinary draft prose before quoting."
    );

    Ok(())
}

fn text_around_cursor(editor: &grimoire_core::editor::Editor) -> (String, String) {
    let mut before = String::new();
    let mut after = String::new();
    for (row, line) in editor.lines.iter().enumerate() {
        if row < editor.cy {
            if row > 0 {
                before.push('\n');
            }
            before.push_str(line);
        } else if row == editor.cy {
            if row > 0 {
                before.push('\n');
            }
            let split_byte = line
                .char_indices()
                .nth(editor.cx)
                .map_or(line.len(), |(i, _)| i);
            before.push_str(&line[..split_byte]);
            after.push_str(&line[split_byte..]);
        } else {
            after.push('\n');
            after.push_str(line);
        }
    }
    (before, after)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use grimoire_core::citations::{CiteLocator, format_citation_with_locator};
    use grimoire_core::epub::{LogicalPosition, NodeAnchor, RunStyle, parse_xhtml_chapter};
    use grimoire_core::export::{ExportOptions, Scope, export};
    use grimoire_core::project::{MlaDetails, Project, scaffold};
    use serde_json::json;

    fn pos(block: usize, byte_offset: usize) -> LogicalPosition {
        LogicalPosition {
            block_index: block,
            byte_offset,
            anchor: NodeAnchor {
                id: None,
                element_path: Vec::new(),
                text_step: None,
            },
        }
    }

    #[test]
    fn rc36_cr214_043_a_long_locator_shows_in_full() {
        let long = format!("Value: [{}]", "x".repeat(64));
        let rows = super::whole_rows(&long, 58, 3);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.concat(), long);
        assert_eq!(super::whole_rows("Value: [12]", 58, 3), ["Value: [12]"]);
        // A letter made of several is never split, and what doesn't fit isn't hidden.
        let family = format!("{}👩‍💻", "x".repeat(57));
        assert_eq!(super::whole_rows(&family, 58, 3)[1], "👩‍💻");
        let cut = super::whole_rows(&"x".repeat(300), 58, 2);
        assert!(cut.len() == 2 && cut[1].ends_with('…'));
        assert_eq!(super::whole_rows("abcde\u{301}x", 5, 1), ["abcd…"]);
    }

    #[test]
    fn extract_quote_strips_note_refs_preserves_emphasis_and_breaks() {
        let xhtml = r##"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <p>The <em>tide</em><a epub:type="noteref" href="#n1">1</a> turned.</p>
  <p><strong>Quiet</strong> water.</p>
  <aside epub:type="footnote" id="n1"><p>A tidal note.</p></aside>
</body>
</html>"##;
        let chapter = parse_xhtml_chapter("ch1.xhtml", xhtml, false, &HashSet::new()).unwrap();
        let start = pos(0, 0);
        let end = pos(1, "Quiet water.".len() - 1);
        let extracted = extract_quote(&chapter, &start, &end).unwrap();
        assert_eq!(extracted.blocks.len(), 2);
        assert_eq!(extracted.plain, "The tide turned.\n\nQuiet water.");
        let md = format_quote_markdown(&extracted, true, "[@rao2019, p. 42]", "", "");
        assert!(md.contains("> The *tide* turned."), "md was: {md}");
        assert!(
            md.contains(">\n> **Quiet** water. [@rao2019, p. 42]"),
            "md was: {md}"
        );
        assert!(!md.contains("[1]"), "note ref leaked: {md}");
    }

    #[test]
    fn extract_quote_rejects_over_4_kib() {
        let big = "a".repeat(MAX_QUOTE_BYTES + 10);
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p>{big}</p></body></html>"#
        );
        let chapter = parse_xhtml_chapter("ch1.xhtml", &xhtml, false, &HashSet::new()).unwrap();
        let err = extract_quote(&chapter, &pos(0, 0), &pos(0, big.len() - 1)).unwrap_err();
        assert!(err.contains("4 KiB"), "unexpected error: {err}");
    }

    #[test]
    fn extract_quote_trims_many_blank_edge_rows_but_keeps_internal_rows() {
        let blank = "\n".repeat(40_000);
        let text = format!("{blank}red\n\nblue\n\n");
        let xhtml = format!("<html><body><pre>{text}</pre></body></html>");
        let chapter = parse_xhtml_chapter("pre.xhtml", &xhtml, false, &HashSet::new()).unwrap();
        let extracted = extract_quote(&chapter, &pos(0, 0), &pos(0, text.len())).unwrap();
        assert_eq!(extracted.plain, "red\n\nblue");
        assert!(extracted.blocks[0].lines[1].is_empty());
    }

    #[test]
    fn escape_literal_markdown_escapes_syntax_fake_citations_and_percent_delimiters() {
        let escaped = escape_literal_markdown("1. *raw* [@fake, p. 9] [-@other] %%note%%", true);
        assert!(escaped.starts_with("1\\."));
        assert!(escaped.contains("\\*raw\\*"));
        assert!(escaped.contains("\\[@fake, p. 9\\]"));
        assert!(escaped.contains("\\[-@other\\]"));
        assert!(escaped.contains("&#37;&#37;note&#37;&#37;"));
        assert!(!escaped.contains("%%"));
    }

    #[test]
    fn format_quote_markdown_inline_places_mla_period_after_citation() {
        let extracted = ExtractedQuote {
            blocks: vec![QuoteBlock {
                lines: vec![vec![QuoteRun {
                    text: "The tide turned.".into(),
                    style: RunStyle::default(),
                }]],
            }],
            plain: "The tide turned.".into(),
            word_count: 3,
        };
        let md = format_quote_markdown(&extracted, false, "[@rao2019, p. 42]", "Rao notes ", "");
        assert_eq!(md, "\"The tide turned\" [@rao2019, p. 42].");
        assert_eq!(
            format_quote_markdown(
                &extracted,
                false,
                "[@rao2019, p. 42]",
                "Rao notes",
                "Then she left."
            ),
            " \"The tide turned\" [@rao2019, p. 42]. "
        );
        assert_eq!(
            format_quote_markdown(&extracted, false, "[@rao2019, p. 42]", "(", ")"),
            "\"The tide turned\" [@rao2019, p. 42]."
        );

        let question = ExtractedQuote {
            blocks: vec![QuoteBlock {
                lines: vec![vec![QuoteRun {
                    text: "Did the tide turn?".into(),
                    style: RunStyle::default(),
                }]],
            }],
            plain: "Did the tide turn?".into(),
            word_count: 4,
        };
        let qmd = format_quote_markdown(&question, false, "[@rao2019, p. 42]", "", "");
        assert_eq!(qmd, "\"Did the tide turn?\" [@rao2019, p. 42].");
    }

    #[test]
    fn format_inline_keeps_a_selected_period_or_comma() {
        for mark in ['.', ','] {
            let xhtml = format!("<html><body><p>{mark}</p></body></html>");
            let chapter =
                parse_xhtml_chapter("mark.xhtml", &xhtml, false, &HashSet::new()).unwrap();
            let extracted = extract_quote(&chapter, &pos(0, 0), &pos(0, 0)).unwrap();
            assert_eq!(
                format_quote_markdown(&extracted, false, "[@rao]", "", ""),
                format!("\"{mark}\" [@rao]")
            );
        }
    }

    #[test]
    fn mla_export_renders_printed_page_chapter_none_suppressed_and_escaped_markers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("paper");
        std::fs::create_dir(&root).unwrap();
        scaffold(&root).unwrap();

        let record = json!([{
            "id": "rao2019",
            "type": "book",
            "title": "Along the Estuary",
            "author": [{ "family": "Rao", "given": "Mira" }],
            "publisher": "Harbor Press",
            "issued": { "date-parts": [[2019]] }
        }]);
        std::fs::write(
            root.join("sources.json"),
            serde_json::to_string_pretty(&record).unwrap(),
        )
        .unwrap();

        let extracted = ExtractedQuote {
            blocks: vec![QuoteBlock {
                lines: vec![vec![QuoteRun {
                    text: "Literal *stars* [@fake] %%note%%.".into(),
                    style: RunStyle::default(),
                }]],
            }],
            plain: "Literal *stars* [@fake] %%note%%.".into(),
            word_count: 4,
        };

        let m_page =
            format_citation_with_locator("rao2019", false, Some(&CiteLocator::Page("42".into())))
                .unwrap();
        let m_ch =
            format_citation_with_locator("rao2019", false, Some(&CiteLocator::Chapter("3".into())))
                .unwrap();
        let m_none = format_citation_with_locator("rao2019", false, None).unwrap();
        let m_sup =
            format_citation_with_locator("rao2019", true, Some(&CiteLocator::Page("42".into())))
                .unwrap();

        let body = format!(
            "{}\n\n{}\n\n{}\n\nRao writes {}\n\n{}",
            format_quote_markdown(&extracted, false, &m_page, "", ""),
            format_quote_markdown(&extracted, false, &m_ch, "", ""),
            format_quote_markdown(&extracted, false, &m_none, "", ""),
            format_quote_markdown(&extracted, false, &m_sup, "Rao writes ", ""),
            format_quote_markdown(&extracted, true, &m_page, "", ""),
        );

        let project = Project::load(&root).unwrap();
        let scene = project
            .nodes
            .iter()
            .find(|n| n.area == grimoire_core::project::Area::Manuscript && n.path.is_file())
            .unwrap()
            .path
            .clone();
        std::fs::write(&scene, format!("---\ntitle: Essay\n---\n\n{body}\n")).unwrap();
        let mut project = Project::load(&root).unwrap();
        project.meta.export_profile = "mla-9".into();
        project.meta.mla = MlaDetails {
            name: "A. Writer".into(),
            surname: "Writer".into(),
            instructor: "Prof. Gray".into(),
            course: "Literature".into(),
            date: "9 December 2026".into(),
        };

        let report = export(
            &project,
            &ExportOptions {
                docx: true,
                pdf: false,
                epub: false,
                markdown: false,
                paperback: false,
                paperback_pdf: false,
                trim: None,
                parts: None,
                scope: Scope::Whole,
            },
        )
        .unwrap();
        let (typst, _) = report.mla_document.expect("mla typst output");
        let plain = extract_typst_text(&typst);
        assert!(plain.contains("(Rao 42)"), "missing (Rao 42): {plain}");
        assert!(
            plain.contains("(Rao, ch. 3)"),
            "missing (Rao, ch. 3): {plain}"
        );
        assert!(plain.contains("(Rao)"), "missing (Rao): {plain}");
        assert!(plain.contains("(42)"), "missing (42): {plain}");
        assert!(
            plain.contains("[@fake]"),
            "fake marker not literal: {plain}"
        );
        assert!(
            plain.contains("%%note%%"),
            "percent delimiters not literal: {plain}"
        );
        assert!(
            plain.contains("*stars*"),
            "literal stars not preserved: {plain}"
        );
    }

    fn extract_typst_text(typst: &str) -> String {
        let mut out = String::new();
        let mut rest = typst;
        while let Some(i) = rest.find("#text(") {
            rest = &rest[i + 6..];
            let Some(q) = rest.find('"') else { break };
            // Skip style/weight attribute string literals until the final argument before ')'.
            let mut depth = 1usize;
            let bytes = rest.as_bytes();
            let mut pos = 0usize;
            let mut in_str = false;
            let mut esc = false;
            let mut last_lit: Option<String> = None;
            let mut cur = String::new();
            while pos < bytes.len() && depth > 0 {
                let ch = rest[pos..].chars().next().unwrap();
                if in_str {
                    if esc {
                        cur.push(ch);
                        esc = false;
                    } else if ch == '\\' {
                        esc = true;
                    } else if ch == '"' {
                        in_str = false;
                        last_lit = Some(std::mem::take(&mut cur));
                    } else {
                        cur.push(ch);
                    }
                } else {
                    match ch {
                        '"' => in_str = true,
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                }
                pos += ch.len_utf8();
            }
            if let Some(lit) = last_lit {
                out.push_str(&lit);
            }
            let _ = q;
            rest = &rest[pos..];
        }
        out
    }

    #[test]
    fn block_quote_closes_paragraph_before_trailing_prose_and_exports_tail_outside_quote() {
        let extracted = ExtractedQuote {
            blocks: vec![QuoteBlock {
                lines: vec![vec![QuoteRun {
                    text: "The tide turned at dusk.".into(),
                    style: RunStyle::default(),
                }]],
            }],
            plain: "The tide turned at dusk.".into(),
            word_count: 5,
        };
        let marker = "[@rao2019, p. 42]";

        // 1. Middle of a paragraph: Lead |tail
        let mid_ins = format_quote_markdown(&extracted, true, marker, "Lead ", "tail prose.");
        assert_eq!(
            mid_ins,
            "\n\n> The tide turned at dusk. [@rao2019, p. 42]\n\n"
        );
        let mid_doc = format!("Lead {mid_ins}tail prose.");

        // 2. End of a paragraph before another paragraph: Lead|\nNext paragraph.
        let eop_ins = format_quote_markdown(&extracted, true, marker, "Lead", "\nNext paragraph.");
        assert_eq!(
            eop_ins,
            "\n\n> The tide turned at dusk. [@rao2019, p. 42]\n"
        );
        let eop_doc = format!("Lead{eop_ins}\nNext paragraph.");

        // 3. End of document: Lead|
        let eod_ins = format_quote_markdown(&extracted, true, marker, "Lead", "");
        assert_eq!(eod_ins, "\n\n> The tide turned at dusk. [@rao2019, p. 42]");
        let eod_doc = format!("Lead{eod_ins}");

        // Export each through MLA 9 and verify tail is outside the #pad(...) block quote.
        for (name, body, expected_tail) in [
            ("mid", mid_doc, Some("tail prose.")),
            ("eop", eop_doc, Some("Next paragraph.")),
            ("eod", eod_doc, None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join(name);
            std::fs::create_dir(&root).unwrap();
            scaffold(&root).unwrap();
            let record = json!([{
                "id": "rao2019",
                "type": "book",
                "title": "Along the Estuary",
                "author": [{ "family": "Rao", "given": "Mira" }],
                "publisher": "Harbor Press",
                "issued": { "date-parts": [[2019]] }
            }]);
            std::fs::write(
                root.join("sources.json"),
                serde_json::to_string_pretty(&record).unwrap(),
            )
            .unwrap();
            let project = Project::load(&root).unwrap();
            let scene = project
                .nodes
                .iter()
                .find(|n| n.area == grimoire_core::project::Area::Manuscript && n.path.is_file())
                .unwrap()
                .path
                .clone();
            std::fs::write(&scene, format!("---\ntitle: Essay\n---\n\n{body}\n")).unwrap();
            let mut project = Project::load(&root).unwrap();
            project.meta.export_profile = "mla-9".into();
            project.meta.mla = MlaDetails {
                name: "A. Writer".into(),
                surname: "Writer".into(),
                instructor: "Prof. Gray".into(),
                course: "Literature".into(),
                date: "9 December 2026".into(),
            };
            let report = export(
                &project,
                &ExportOptions {
                    docx: true,
                    pdf: false,
                    epub: false,
                    markdown: false,
                    paperback: false,
                    paperback_pdf: false,
                    trim: None,
                    parts: None,
                    scope: Scope::Whole,
                },
            )
            .unwrap();
            let (typst, _) = report.mla_document.expect("mla typst output");
            // In MLA Typst output, each line of a block quote is set in by half an inch.
            let quote_start = typst
                .find("#par(first-line-indent:(amount:0.5in, all:true), hanging-indent:0.5in)[")
                .unwrap_or_else(|| panic!("{name}: missing block quote in {typst}"));
            let from_quote = &typst[quote_start..];
            let quote_end = from_quote
                .find("]\n\n")
                .unwrap_or_else(|| panic!("{name}: missing end of block quote in {from_quote}"));
            let block_quote_typst = &from_quote[..quote_end];
            let rest_typst = &from_quote[quote_end..];
            assert!(
                block_quote_typst.contains("\"Rao\"") && block_quote_typst.contains("\"42\""),
                "{name}: citation missing from block quote: {block_quote_typst}"
            );
            if let Some(tail) = expected_tail {
                assert!(
                    !block_quote_typst.contains(tail),
                    "{name}: tail swallowed into block quote: {block_quote_typst}"
                );
                assert!(
                    rest_typst.contains(tail),
                    "{name}: tail missing after block quote: {rest_typst}"
                );
            }
        }
    }

    #[test]
    fn extract_quote_preserves_flag_hebrew_niqqud_and_cross_run_combining_graphemes() {
        // 1. Flag emoji (two regional indicators)
        let xhtml_flag = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Flag 🇺🇸</p></body></html>"#;
        let ch_flag = parse_xhtml_chapter("f.xhtml", xhtml_flag, false, &HashSet::new()).unwrap();
        let flag_offset = "Flag ".len();
        let ex_flag = extract_quote(&ch_flag, &pos(0, 0), &pos(0, flag_offset)).unwrap();
        assert_eq!(ex_flag.plain, "Flag 🇺🇸");

        // 2. Hebrew vowel point (qamats U+05B8 on shin U+05E9)
        let xhtml_heb = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>\u{05E9}\u{05B8}</p></body></html>";
        let ch_heb = parse_xhtml_chapter("h.xhtml", xhtml_heb, false, &HashSet::new()).unwrap();
        let ex_heb = extract_quote(&ch_heb, &pos(0, 0), &pos(0, 0)).unwrap();
        assert_eq!(ex_heb.plain, "\u{05E9}\u{05B8}");

        // 3. Combining acute accent starting a new styled run
        let xhtml_comb = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>caf\u{0065}<em>\u{0301}</em></p></body></html>";
        let ch_comb = parse_xhtml_chapter("c.xhtml", xhtml_comb, false, &HashSet::new()).unwrap();
        let e_offset = "caf".len();
        let ex_comb = extract_quote(&ch_comb, &pos(0, 0), &pos(0, e_offset)).unwrap();
        assert_eq!(ex_comb.plain, "cafe\u{0301}");
        assert_eq!(ex_comb.blocks[0].lines[0].len(), 2);
        assert!(!ex_comb.blocks[0].lines[0][0].style.emphasis);
        assert!(ex_comb.blocks[0].lines[0][1].style.emphasis);
    }

    #[test]
    fn extract_quote_matches_console_figure_alt_offsets_and_caption_selection() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><body>
  <figure><img src="img.png" alt="Lighthouse"/><figcaption>The harbor at dusk.</figcaption></figure>
</body></html>"#;
        let chapter = parse_xhtml_chapter("fig.xhtml", xhtml, false, &HashSet::new()).unwrap();
        let layout = grimoire_core::epub::layout::ChapterLayout::layout_chapter(
            &chapter,
            grimoire_core::epub::layout::LayoutOptions {
                pane_width: 80,
                default_figure_height: 0,
                max_memory_bytes: grimoire_core::epub::limits::MAX_LAYOUT_MEMORY_BYTES,
            },
        )
        .unwrap();

        // Find the console fallback line `[Image: Lighthouse]` and the caption line `The harbor at dusk.`
        let alt_line = layout
            .lines
            .iter()
            .find(|l| l.plain_text().contains("[Image: Lighthouse]"))
            .expect("alt notice line");
        let cap_line = layout
            .lines
            .iter()
            .find(|l| l.plain_text().contains("The harbor at dusk."))
            .expect("caption line");

        // 1. Selecting `Li` in `[Image: Lighthouse]` (bytes 8..=9) quotes `Li` and NOT the caption.
        let l_pos = alt_line.logical_position(&alt_line.cells[8]);
        let i_pos = alt_line.logical_position(&alt_line.cells[9]);
        let ex_li = extract_quote(&chapter, &l_pos, &i_pos).unwrap();
        assert_eq!(ex_li.plain, "Li");

        // 2. Selecting from `[` (byte 0) through `h` (byte 11) strips `[Image: ` and quotes `Ligh`.
        let bracket_pos = alt_line.logical_position(&alt_line.cells[0]);
        let h_pos = alt_line.logical_position(&alt_line.cells[11]);
        let ex_prefix = extract_quote(&chapter, &bracket_pos, &h_pos).unwrap();
        assert_eq!(ex_prefix.plain, "Ligh");

        // 3. Selecting `harbor` in the caption quotes only `harbor` (not the alt text).
        let cap_h = cap_line.logical_position(&cap_line.cells[4]);
        let cap_r = cap_line.logical_position(&cap_line.cells[9]);
        let ex_cap = extract_quote(&chapter, &cap_h, &cap_r).unwrap();
        assert_eq!(ex_cap.plain, "harbor");
    }

    #[test]
    fn wrap_plain_splits_long_tokens_after_words_and_respects_wide_chars() {
        let lines = wrap_plain("See supercalifragilisticexpialidocious now", 10);
        assert!(
            lines.iter().all(|l| l.width() <= 10),
            "line exceeded width 10: {lines:?}"
        );
        assert_eq!(lines[0], "See ");

        let cjk = wrap_plain("中文測試寬度換行", 6);
        assert!(
            cjk.iter().all(|l| l.width() <= 6),
            "wide CJK line exceeded width 6: {cjk:?}"
        );
        assert_eq!(cjk, vec!["中文測", "試寬度", "換行"]);

        // Combining acute accent at exact row edge must stay attached to its base `a`.
        let combining = wrap_plain("aaaa\u{0301}b", 4);
        assert_eq!(combining, vec!["aaaa\u{0301}", "b"]);
        assert!(combining.iter().all(|l| l.width() <= 4));

        // Wide CJK character at a 1-cell remaining edge must wrap onto the next row.
        let edge_cjk = wrap_plain("abc漢d", 4);
        assert_eq!(edge_cjk, vec!["abc", "漢d"]);
        assert!(edge_cjk.iter().all(|l| l.width() <= 4));
    }

    #[test]
    fn preview_wrap_preserves_the_spacing_of_a_preformatted_quote() {
        let xhtml = "<html><body><pre>red    blue\n\ngreen  gold</pre></body></html>";
        let chapter = parse_xhtml_chapter("colors.xhtml", xhtml, false, &HashSet::new()).unwrap();
        let extracted = extract_quote(&chapter, &pos(0, 0), &pos(0, xhtml.len())).unwrap();
        assert_eq!(
            wrap_plain(&extracted.plain, 20),
            ["red    blue", "", "green  gold"]
        );
        assert_eq!(
            wrap_plain(&extracted.plain, 7),
            ["red    ", "blue", "", "green  ", "gold"]
        );
        assert!(format_quote_markdown(&extracted, true, "[@rao]", "", "").contains("red    blue"));
    }

    #[test]
    fn validate_quote_insertion_blocks_private_notes_and_unmatched_fences_but_exports_normal_locator()
     {
        let marker_plain = format_citation_with_locator("rao2023", false, None).unwrap();
        let marker_ch =
            format_citation_with_locator("rao2023", false, Some(&CiteLocator::Chapter("3".into())))
                .unwrap();
        let extracted = ExtractedQuote {
            blocks: vec![QuoteBlock {
                lines: vec![vec![QuoteRun {
                    text: "The estuary froze overnight.".into(),
                    style: RunStyle::default(),
                }]],
            }],
            plain: "The estuary froze overnight.".into(),
            word_count: 4,
        };

        // 1. Cursor inside a `%% ... %%` private note must be refused.
        let before_in_note = "Public line.\n\n%% private note ";
        let after_in_note = " still private %%";
        let ins_in_note = format_quote_markdown(
            &extracted,
            false,
            &marker_plain,
            before_in_note,
            after_in_note,
        );
        let err =
            validate_quote_insertion(before_in_note, &ins_in_note, after_in_note, &marker_plain)
                .unwrap_err();
        assert!(
            err.to_string().contains("private note"),
            "unexpected error: {err}"
        );

        // 2. Unmatched `%%` before a public paragraph: inserting `%%wros-locator ...%%` would
        //    close the stray `%%` and drop the existing paragraph + quote on export. Must refuse.
        let before_unmatched = "%% stray opener\n\nExisting public paragraph. ";
        let after_unmatched = "";
        let ins_ch = format_quote_markdown(
            &extracted,
            false,
            &marker_ch,
            before_unmatched,
            after_unmatched,
        );
        let err = validate_quote_insertion(before_unmatched, &ins_ch, after_unmatched, &marker_ch)
            .unwrap_err();
        assert!(
            err.to_string().contains("unclosed %% private note"),
            "unexpected error: {err}"
        );

        // 3. Normal paragraph with a chapter locator succeeds AND exports with the quote + locator.
        let before_ok = "The journal notes ";
        let after_ok = "";
        let ins_ok = format_quote_markdown(&extracted, false, &marker_ch, before_ok, after_ok);
        validate_quote_insertion(before_ok, &ins_ok, after_ok, &marker_ch).unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        std::fs::create_dir_all(&root).unwrap();
        scaffold(&root).unwrap();
        let mut snap = sources::Snapshot::open(&root).unwrap();
        let rec = json!({
            "id": "rao2023",
            "type": "book",
            "title": "Along the Estuary",
            "author": [{ "family": "Rao", "given": "Mira" }],
            "issued": { "date-parts": [[2023]] },
            "publisher": "Estuary Press",
        })
        .as_object()
        .unwrap()
        .clone();
        snap.sources.add(rec).unwrap();
        snap.save(&root).unwrap();

        let project = Project::load(&root).unwrap();
        let scene = project
            .nodes
            .iter()
            .find(|n| n.area == grimoire_core::project::Area::Manuscript && n.path.is_file())
            .unwrap()
            .path
            .clone();
        let chapter_body = format!("{before_ok}{ins_ok}{after_ok}");
        std::fs::write(
            &scene,
            format!("---\ntitle: Essay\n---\n\n{chapter_body}\n"),
        )
        .unwrap();
        let mut project = Project::load(&root).unwrap();
        project.meta.export_profile = "mla-9".into();
        project.meta.mla = MlaDetails {
            name: "A. Writer".into(),
            surname: "Writer".into(),
            instructor: "Prof. Gray".into(),
            course: "Literature".into(),
            date: "9 December 2026".into(),
        };

        let report = export(
            &project,
            &ExportOptions {
                docx: true,
                pdf: false,
                epub: false,
                markdown: false,
                paperback: false,
                paperback_pdf: false,
                trim: None,
                parts: None,
                scope: Scope::Whole,
            },
        )
        .unwrap();
        let (typst, _) = report.mla_document.expect("mla typst output");
        let plain = extract_typst_text(&typst);
        assert!(
            plain.contains("The estuary froze overnight"),
            "exported text missing quote: {plain}"
        );
        assert!(
            plain.contains("(Rao, ch. 3)"),
            "exported text missing MLA chapter citation: {plain}"
        );
        assert!(
            !plain.contains("wros-locator"),
            "raw wros-locator note leaked into export: {plain}"
        );
    }
}
