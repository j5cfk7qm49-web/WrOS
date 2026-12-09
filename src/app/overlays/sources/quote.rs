use anyhow::{Context, Result};
use grimoire_core::citations::{self, CiteLocator};
use grimoire_core::epub::chapter::{Block, BlockKind, ChapterStream, Run, RunStyle};
use grimoire_core::epub::layout::LogicalPosition;
use grimoire_core::epub::locator::{SuggestedLocator, suggest_locator};
use grimoire_core::sources;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;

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

#[derive(Clone, Debug, PartialEq)]
pub(super) struct QuotePreview {
    pub target: Target,
    pub project_name: String,
    pub document_name: String,
    pub edition: EditionKey,
    pub media_hash: String,
    pub spine_index: usize,
    pub selection: (LogicalPosition, LogicalPosition),
    pub source: SourceAction,
    pub source_line: String,
    pub extracted: ExtractedQuote,
    pub block_quote: bool,
    pub locator_kind: LocatorKind,
    pub locator_value: String,
    pub suppress_author: bool,
    pub field: usize,
    pub scroll: usize,
}

impl QuotePreview {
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
        BlockKind::Figure(fig) => {
            if !fig.caption.is_empty() {
                push_runs(&mut out, &fig.caption, 0);
            } else if let Some(alt) = &fig.alt {
                out.push((0, alt.clone(), RunStyle::default(), false));
            }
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

fn is_grapheme_extender(c: char) -> bool {
    matches!(
        c as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x200D
            | 0xE0100..=0xE01EF
    )
}

fn next_grapheme_end(text: &str, start: usize) -> usize {
    let mut iter = text[start..].char_indices();
    let Some((_, first)) = iter.next() else {
        return start;
    };
    let mut end = start + first.len_utf8();
    let mut prev_zwj = first == '\u{200D}';
    for (rel, ch) in iter {
        if prev_zwj || is_grapheme_extender(ch) {
            end = start + rel + ch.len_utf8();
            prev_zwj = ch == '\u{200D}';
        } else {
            break;
        }
    }
    end
}

fn slice_segment_inclusive(
    seg_start: usize,
    text: &str,
    range_start: usize,
    range_end_inclusive: usize,
) -> Option<&str> {
    let seg_end = seg_start + text.len();
    if text.is_empty() || seg_end <= range_start || seg_start > range_end_inclusive {
        return None;
    }
    let rel_start = range_start.saturating_sub(seg_start).min(text.len());
    let start_in_seg = if text.is_char_boundary(rel_start) {
        rel_start
    } else {
        (0..=rel_start)
            .rev()
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(0)
    };
    let end_in_seg = if range_end_inclusive >= seg_end {
        text.len()
    } else {
        let rel_end = range_end_inclusive.saturating_sub(seg_start);
        let base = if text.is_char_boundary(rel_end) {
            rel_end
        } else {
            (0..=rel_end)
                .rev()
                .find(|&i| text.is_char_boundary(i))
                .unwrap_or(0)
        };
        next_grapheme_end(text, base)
    };
    (start_in_seg < end_in_seg).then(|| &text[start_in_seg..end_in_seg])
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

        let mut lines: Vec<Vec<QuoteRun>> = vec![Vec::new()];
        for (seg_start, text, style, is_note_ref) in segs {
            if is_note_ref {
                continue;
            }
            let Some(slice) = slice_segment_inclusive(seg_start, &text, range_start, range_end)
            else {
                continue;
            };
            let cleaned = sanitize_quote_text(slice);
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

        // Trim empty leading/trailing lines inside the block, keeping meaningful internal lines.
        while lines
            .first()
            .is_some_and(|line| line.iter().all(|r| r.text.trim().is_empty()))
        {
            lines.remove(0);
        }
        while lines
            .last()
            .is_some_and(|line| line.iter().all(|r| r.text.trim().is_empty()))
        {
            lines.pop();
        }
        if lines.is_empty() {
            continue;
        }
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

fn strip_trailing_inline_punct(blocks: &[QuoteBlock]) -> (Vec<QuoteBlock>, Option<char>) {
    let mut cloned = blocks.to_vec();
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
        out
    } else {
        let (adjusted, trailing_period) = strip_trailing_inline_punct(&extracted.blocks);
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
        match trailing_period {
            Some(p) => format!("\"{body}\" {marker}{p}"),
            None => format!("\"{body}\" {marker}"),
        }
    }
}

fn wrap_plain(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        if raw_line.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in raw_line.split_whitespace() {
            let word_len = word.chars().count();
            if current.is_empty() {
                if word_len <= width {
                    current.push_str(word);
                } else {
                    let mut chunk = String::new();
                    for ch in word.chars() {
                        chunk.push(ch);
                        if chunk.chars().count() >= width {
                            out.push(std::mem::take(&mut chunk));
                        }
                    }
                    current = chunk;
                }
            } else if current.chars().count() + 1 + word_len <= width {
                current.push(' ');
                current.push_str(word);
            } else {
                out.push(std::mem::take(&mut current));
                current.push_str(word);
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    if out.is_empty() {
        out.push(String::new());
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

    lines.push(Line::styled(
        truncate(&format!("Locator: [{}]", quote.locator_kind.label()), width),
        if quote.field == 1 {
            active
        } else {
            Style::default()
        },
    ));

    let value_row = if quote.locator_kind == LocatorKind::None {
        Line::styled(truncate("Value: (none)", width), dim)
    } else {
        Line::styled(
            truncate(&format!("Value: [{}]", quote.locator_value), width),
            if quote.field == 2 {
                active
            } else {
                Style::default()
            },
        )
    };
    lines.push(value_row);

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
    lines.push(Line::styled(truncate(&cite_preview, width), dim));

    let reserved = lines.len() + 1 + usize::from(has_notice);
    let room = usize::from(inner.height).saturating_sub(reserved).max(1);
    let wrapped = quote.preview_lines(width.saturating_sub(2));
    let max_scroll = wrapped.len().saturating_sub(room);
    let start = quote.scroll.min(max_scroll);
    for row in wrapped.iter().skip(start).take(room) {
        lines.push(Line::from(truncate(&format!("  {row}"), width)));
    }

    "Tab field   ←/→/Space change   ↑/↓ scroll   Enter insert   Esc cancel"
}

pub(super) fn on_quote_key(quote: &mut QuotePreview, key: Key, notice: &mut String) -> bool {
    match key {
        Key::Tab => {
            quote.field = next_field(quote.field, quote.locator_kind, true);
        }
        Key::BackTab => {
            quote.field = next_field(quote.field, quote.locator_kind, false);
        }
        Key::Up => {
            quote.scroll = quote.scroll.saturating_sub(1);
        }
        Key::Down => {
            quote.scroll = quote.scroll.saturating_add(1);
        }
        Key::PageUp => {
            quote.scroll = quote.scroll.saturating_sub(6);
        }
        Key::PageDown => {
            quote.scroll = quote.scroll.saturating_add(6);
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
            if quote.locator_value.len() + c.len_utf8() <= citations::MAX_LOCATOR_BYTES {
                quote.locator_value.push(c);
                notice.clear();
            } else {
                *notice = "Keep the locator within 64 UTF-8 bytes.".to_owned();
            }
        }
        _ => (),
    }
    false
}

fn next_field(current: usize, kind: LocatorKind, forward: bool) -> usize {
    let mut next = if forward {
        (current + 1) % 4
    } else {
        (current + 3) % 4
    };
    if next == 2 && kind == LocatorKind::None {
        next = if forward { 3 } else { 1 };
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
                spine_index,
                selection: (start, end),
                source,
                source_line: source_preview,
                extracted,
                block_quote,
                locator_kind,
                locator_value,
                suppress_author: false,
                field: 0,
                scroll: 0,
            },
        ))
    }

    pub(super) fn insert_quote(&mut self, quote: &QuotePreview, from: &SourceDialog) -> Result<()> {
        // 1. Revalidate selected book and edition in the reader.
        #[cfg(target_os = "linux")]
        {
            let (edition, media_hash, _, _, spine_index, start, end) = self
                .epub_quote_context()
                .context("The selection changed. Open Quote into draft again.")?;
            anyhow::ensure!(
                edition == quote.edition && media_hash == quote.media_hash,
                "The open book or edition changed. Open Quote into draft again."
            );
            anyhow::ensure!(
                spine_index == quote.spine_index && (start, end) == quote.selection,
                "The selection changed. Open Quote into draft again."
            );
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

        // 5. Persist the accepted source record FIRST. On failure, leave draft untouched.
        if needs_save {
            on_disk.save(&from.book)?;
            self.sources_saved();
        }

        // 6. Compute the formatted quote + marker using cursor context, then insert as ONE Undo step.
        let before_cursor = text_before_cursor(&self.editor);
        let inserted =
            format_quote_markdown(&quote.extracted, quote.block_quote, &marker, &before_cursor);

        // In paired mode, take focus to the Write target for the checked edit.
        if self.pair.mode == pair::Mode::Pair
            && self
                .pair
                .saved
                .as_ref()
                .is_some_and(|p| p.views.contains(&DeskView::Write))
        {
            self.pair.switch(self.desk_view, DeskView::Write);
            self.activate_paired_view(DeskView::Write);
        }

        self.editor
            .insert_str_as(&inserted, grimoire_core::measure::Origin::Programmatic);
        self.flush();

        #[cfg(target_os = "linux")]
        self.clear_epub_selection();
        Ok(())
    }
}

fn text_before_cursor(editor: &grimoire_core::editor::Editor) -> String {
    let mut out = String::new();
    for (row, line) in editor.lines.iter().enumerate() {
        if row > 0 {
            out.push('\n');
        }
        if row < editor.cy {
            out.push_str(line);
        } else if row == editor.cy {
            out.extend(line.chars().take(editor.cx));
            break;
        }
    }
    out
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
        let md = format_quote_markdown(&extracted, true, "[@rao2019, p. 42]", "");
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
        let md = format_quote_markdown(&extracted, false, "[@rao2019, p. 42]", "Rao notes ");
        assert_eq!(md, "\"The tide turned\" [@rao2019, p. 42].");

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
        let qmd = format_quote_markdown(&question, false, "[@rao2019, p. 42]", "");
        assert_eq!(qmd, "\"Did the tide turn?\" [@rao2019, p. 42].");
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
            format_quote_markdown(&extracted, false, &m_page, ""),
            format_quote_markdown(&extracted, false, &m_ch, ""),
            format_quote_markdown(&extracted, false, &m_none, ""),
            format_quote_markdown(&extracted, false, &m_sup, "Rao writes "),
            format_quote_markdown(&extracted, true, &m_page, ""),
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
}
