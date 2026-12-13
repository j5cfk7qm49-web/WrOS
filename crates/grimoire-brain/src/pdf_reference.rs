//! Versioned, bounded PDF source references stored inside ordinary Brain notes
//! and indexed as a disposable SQLite projection.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::library::EditionKey;
#[cfg(feature = "runtime")]
use crate::model::NodeId;

pub const RECORD_VERSION: u32 = 1;
pub const ANCHOR_VERSION: u32 = 1;
pub const TEXT_LAYER_VERSION: u32 = 1;

pub const MAX_RECORD_BYTES: usize = 8192;
pub const MAX_HIGHLIGHT_RECTS: usize = 64;
pub const MAX_CHAR_SPANS: usize = MAX_HIGHLIGHT_RECTS;
pub const MAX_TITLE_BYTES: usize = 256;
pub const MAX_CREDITS_BYTES: usize = 256;
pub const MAX_LABEL_BYTES: usize = 128;
pub const MAX_QUOTE_BYTES: usize = 4096;
pub const MAX_EXACT_QUOTE_BYTES: usize = 1024;
pub const MAX_CONTEXT_BYTES: usize = 128;

const MAX_COORD: f32 = 10_000_000.0;
const CROP_EPSILON: f32 = 0.5;
const MARKER_TAG: &str = "[wros-pdf-source";
const MARKER_V1_PREFIX: &str = "[wros-pdf-source v1] ";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfRect {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

impl PdfRect {
    pub fn valid(self) -> bool {
        [self.left, self.bottom, self.right, self.top]
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= MAX_COORD)
            && self.left <= self.right
            && self.bottom <= self.top
    }

    pub fn has_area(self) -> bool {
        self.valid() && self.left < self.right && self.bottom < self.top
    }

    pub fn intersects(self, other: Self) -> bool {
        self.left <= other.right
            && self.right >= other.left
            && self.bottom <= other.top
            && self.top >= other.bottom
    }

    pub fn approx_eq(self, other: Self, epsilon: f32) -> bool {
        (self.left - other.left).abs() <= epsilon
            && (self.bottom - other.bottom).abs() <= epsilon
            && (self.right - other.right).abs() <= epsilon
            && (self.top - other.top).abs() <= epsilon
    }

    /// Convert an unrotated PDF-space rectangle into crop-relative coordinates.
    pub fn relative_to(self, crop: Self) -> Self {
        Self {
            left: self.left - crop.left,
            bottom: self.bottom - crop.bottom,
            right: self.right - crop.left,
            top: self.top - crop.bottom,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharSpan {
    pub start: u32,
    pub end: u32,
}

impl CharSpan {
    pub fn valid(self) -> bool {
        self.start < self.end
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfSourceTarget {
    pub edition: EditionKey,
    pub media_sha256: String,
    pub page_index: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfHighlightAnchor {
    pub anchor_version: u32,
    pub text_layer_version: u32,
    pub crop: PdfRect,
    pub rotation: u32,
    pub rects: Vec<PdfRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char_span: Option<CharSpan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub char_spans: Vec<CharSpan>,
    pub exact_quote: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

impl PdfHighlightAnchor {
    /// Exact half-open source character spans represented by this anchor.
    pub fn effective_char_spans(&self) -> Vec<CharSpan> {
        if !self.char_spans.is_empty() {
            self.char_spans.clone()
        } else if let Some(span) = self.char_span {
            vec![span]
        } else {
            Vec::new()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfSourceDisplay {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub credits: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfSourceReference {
    pub version: u32,
    pub target: PdfSourceTarget,
    pub display: PdfSourceDisplay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<PdfHighlightAnchor>,
}

impl PdfSourceReference {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != RECORD_VERSION {
            return Err("Unsupported PDF source reference version");
        }
        if !is_valid_sha256(&self.target.media_sha256) {
            return Err("Invalid PDF attachment hash");
        }
        if self.display.title.len() > MAX_TITLE_BYTES || has_disallowed_control(&self.display.title)
        {
            return Err("Invalid PDF source title");
        }
        if self.display.credits.len() > MAX_CREDITS_BYTES
            || has_disallowed_control(&self.display.credits)
        {
            return Err("Invalid PDF source credits");
        }
        if let Some(label) = &self.display.page_label
            && (label.len() > MAX_LABEL_BYTES || has_disallowed_control(label))
        {
            return Err("Invalid PDF page label");
        }
        if self.target.page_index >= u32::from(u16::MAX)
            || self
                .display
                .page_count
                .is_some_and(|count| self.target.page_index >= count || count > u32::from(u16::MAX))
        {
            return Err("Invalid PDF page count");
        }
        if let Some(quote) = &self.display.quote
            && (quote.len() > MAX_QUOTE_BYTES || has_disallowed_multiline_control(quote))
        {
            return Err("Invalid PDF quote");
        }
        if let Some(anchor) = &self.anchor {
            if anchor.anchor_version != ANCHOR_VERSION {
                return Err("Unsupported PDF highlight anchor version");
            }
            if anchor.text_layer_version == 0 {
                return Err("Invalid PDF text layer version");
            }
            if !anchor.crop.has_area() {
                return Err("Invalid PDF page crop");
            }
            if !matches!(anchor.rotation, 0 | 90 | 180 | 270) {
                return Err("Invalid PDF page rotation");
            }
            if anchor.rects.len() > MAX_HIGHLIGHT_RECTS
                || anchor.rects.iter().any(|rect| !rect.valid())
            {
                return Err("Invalid PDF highlight rectangles");
            }
            if let Some(span) = anchor.char_span
                && !span.valid()
            {
                return Err("Invalid PDF character span");
            }
            if anchor.char_spans.len() > MAX_CHAR_SPANS
                || anchor.char_spans.iter().any(|span| !span.valid())
            {
                return Err("Invalid PDF character spans");
            }
            if anchor.exact_quote.len() > MAX_EXACT_QUOTE_BYTES
                || has_disallowed_multiline_control(&anchor.exact_quote)
            {
                return Err("Invalid PDF exact quote");
            }
            if anchor.prefix.len() > MAX_CONTEXT_BYTES
                || has_disallowed_multiline_control(&anchor.prefix)
            {
                return Err("Invalid PDF quote prefix");
            }
            if anchor.suffix.len() > MAX_CONTEXT_BYTES
                || has_disallowed_multiline_control(&anchor.suffix)
            {
                return Err("Invalid PDF quote suffix");
            }
        }
        Ok(())
    }

    pub fn source_line(&self) -> String {
        let mut parts = Vec::new();
        let title = self.display.title.trim();
        if !title.is_empty() {
            parts.push(title.to_owned());
        }
        let credits = self.display.credits.trim();
        if !credits.is_empty() {
            parts.push(credits.to_owned());
        }
        let page_num = self.target.page_index.saturating_add(1);
        let file_page = match self.display.page_count {
            Some(count) => format!("File page {page_num} of {count}"),
            None => format!("File page {page_num}"),
        };
        match self
            .display
            .page_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(label) => parts.push(format!("PDF page label {label} ({file_page})")),
            None => parts.push(file_page),
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParsedNote {
    Plain(String),
    Valid {
        visible_text: String,
        user_note: String,
        reference: Box<PdfSourceReference>,
    },
    Invalid {
        visible_text: String,
        reason: String,
    },
}

pub fn compose_note_body(
    user_note: &str,
    reference: &PdfSourceReference,
) -> Result<String, &'static str> {
    reference.validate()?;
    let json = serde_json::to_string(reference).map_err(|_| "Could not encode PDF source")?;
    let record_line = format!("{MARKER_V1_PREFIX}{json}");
    if record_line.len() > MAX_RECORD_BYTES {
        return Err("PDF source record exceeds size limit");
    }

    let quote_trimmed = reference
        .display
        .quote
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty());

    let mut body = String::new();
    match (user_note.is_empty(), quote_trimmed) {
        (false, Some(quote)) => {
            body.push_str(user_note);
            body.push_str("\n\n");
            push_blockquote(&mut body, quote);
        }
        (false, None) => {
            body.push_str(user_note);
        }
        (true, Some(quote)) => {
            push_blockquote(&mut body, quote);
        }
        (true, None) => {
            body.push_str(&reference.source_line());
        }
    }
    let _ = write!(body, "\n\n{record_line}");
    Ok(body)
}

fn push_blockquote(out: &mut String, quote: &str) {
    for (idx, line) in quote.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str("> ");
        out.push_str(line);
    }
}

fn format_blockquote(quote: &str) -> String {
    let mut out = String::new();
    push_blockquote(&mut out, quote);
    out
}

pub fn parse_note_body(body: &str) -> ParsedNote {
    let mut marker_start = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        if line.starts_with(MARKER_TAG) {
            marker_start = Some(offset);
        }
        offset += line.len();
    }
    if marker_start.is_none() && body.starts_with(MARKER_TAG) {
        marker_start = Some(0);
    }
    let Some(start) = marker_start else {
        return ParsedNote::Plain(body.to_owned());
    };

    let before = body[..start]
        .strip_suffix("\n\n")
        .unwrap_or(&body[..start])
        .to_owned();
    let tail = &body[start..];
    let (record_line, after) = match tail.find('\n') {
        Some(nl) => (&tail[..nl], tail[nl + 1..].trim()),
        None => (tail, ""),
    };
    let visible_text = if after.is_empty() {
        before
    } else if before.is_empty() {
        after.to_owned()
    } else {
        format!("{before}\n\n{after}")
    };

    if record_line.len() > MAX_RECORD_BYTES {
        return ParsedNote::Invalid {
            visible_text,
            reason: "PDF source record exceeds size limit".into(),
        };
    }
    let Some(json) = record_line.strip_prefix(MARKER_V1_PREFIX) else {
        return ParsedNote::Invalid {
            visible_text,
            reason: "PDF source record header is malformed or unsupported".into(),
        };
    };
    let reference: PdfSourceReference = match serde_json::from_str(json) {
        Ok(reference) => reference,
        Err(_) => {
            return ParsedNote::Invalid {
                visible_text,
                reason: "PDF source record could not be parsed".into(),
            };
        }
    };
    if let Err(reason) = reference.validate() {
        return ParsedNote::Invalid {
            visible_text,
            reason: reason.into(),
        };
    }

    let user_note = extract_user_note(&visible_text, &reference);
    ParsedNote::Valid {
        visible_text,
        user_note,
        reference: Box::new(reference),
    }
}

fn extract_user_note(visible_text: &str, reference: &PdfSourceReference) -> String {
    if let Some(quote) = reference
        .display
        .quote
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        let quoted = format_blockquote(quote);
        if visible_text == quoted {
            return String::new();
        }
        let suffix = format!("\n\n{quoted}");
        if let Some(prefix) = visible_text.strip_suffix(&suffix) {
            return prefix.to_owned();
        }
    } else if visible_text == reference.source_line() {
        return String::new();
    }
    visible_text.to_owned()
}

/// One character in a PDF page's versioned character layer, used to validate or
/// relocate a saved highlight anchor on reopen.
#[derive(Clone, Debug, PartialEq)]
pub struct PageChar {
    pub offset: u32,
    pub ch: char,
    pub bounds: Option<PdfRect>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnchorResolution {
    /// Page geometry matched and the character span(s) were restored directly.
    Restored {
        rects: Vec<PdfRect>,
        char_span: Option<CharSpan>,
        char_spans: Vec<CharSpan>,
    },
    /// Text layer version changed, and quote + context + geometry uniquely
    /// identified the span(s) on the same page.
    Relocated {
        rects: Vec<PdfRect>,
        char_span: CharSpan,
        char_spans: Vec<CharSpan>,
    },
    /// Page opened, but the saved text selection could not be restored.
    /// `rects` is non-empty when geometry still matched and highlight boxes can
    /// still be drawn.
    Unresolved {
        rects: Vec<PdfRect>,
        reason: &'static str,
    },
}

pub fn resolve_anchor(
    anchor: &PdfHighlightAnchor,
    page_crop: PdfRect,
    page_rotation: u32,
    current_text_layer_version: u32,
    page_chars: &[PageChar],
) -> AnchorResolution {
    if !page_crop.approx_eq(anchor.crop, CROP_EPSILON)
        || page_rotation % 360 != anchor.rotation % 360
    {
        return AnchorResolution::Unresolved {
            rects: Vec::new(),
            reason: "Page crop or rotation changed; saved text selection could not be restored.",
        };
    }

    if anchor.text_layer_version == current_text_layer_version {
        let spans = anchor.effective_char_spans();
        if !spans.is_empty() {
            let all_present = spans.iter().all(|span| {
                page_chars
                    .iter()
                    .any(|c| c.offset >= span.start && c.offset < span.end)
            });
            if all_present {
                let char_span = (spans.len() == 1).then_some(spans[0]);
                return AnchorResolution::Restored {
                    rects: anchor.rects.clone(),
                    char_span,
                    char_spans: spans,
                };
            }
        } else {
            return AnchorResolution::Restored {
                rects: anchor.rects.clone(),
                char_span: None,
                char_spans: Vec::new(),
            };
        }
    }

    // Text layer changed or span no longer matches directly: reuse a span ONLY
    // when quote, surrounding context, and mapped geometry identify it uniquely.
    if anchor.exact_quote.is_empty() || page_chars.is_empty() {
        return AnchorResolution::Unresolved {
            rects: anchor.rects.clone(),
            reason: "The saved text selection could not be restored on this page.",
        };
    }

    let mut page_text = String::new();
    let mut byte_to_char_idx = Vec::new();
    for (idx, item) in page_chars.iter().enumerate() {
        let start_byte = page_text.len();
        page_text.push(item.ch);
        byte_to_char_idx.push((start_byte, idx));
    }

    // Keep only the fitted indices of the first viable occurrence. A second
    // viable occurrence makes the quote ambiguous, so stop there rather than
    // scanning (and building spans for) every repeat on a dense page.
    let mut found: Option<(usize, usize)> = None;
    let mut ambiguous = false;
    let mut search_from = 0usize;
    while let Some(rel) = page_text[search_from..].find(&anchor.exact_quote) {
        let match_start = search_from + rel;
        let match_end = match_start + anchor.exact_quote.len();

        let prefix_ok =
            anchor.prefix.is_empty() || page_text[..match_start].ends_with(&anchor.prefix);
        let suffix_ok =
            anchor.suffix.is_empty() || page_text[match_end..].starts_with(&anchor.suffix);

        if prefix_ok && suffix_ok {
            let start_idx = byte_to_char_idx
                .binary_search_by_key(&match_start, |(b, _)| *b)
                .ok()
                .map(|pos| byte_to_char_idx[pos].1);
            let end_idx = byte_to_char_idx
                .partition_point(|(b, _)| *b < match_end)
                .checked_sub(1)
                .map(|pos| byte_to_char_idx[pos].1);
            if let (Some(si), Some(ei)) = (start_idx, end_idx) {
                let geom_ok = if anchor.rects.is_empty() {
                    true
                } else {
                    let mut saw_bounds = false;
                    let mut any_intersects = false;
                    for item in &page_chars[si..=ei] {
                        if let Some(bounds) = item.bounds {
                            saw_bounds = true;
                            let rel_rect = bounds.relative_to(page_crop);
                            if anchor.rects.iter().any(|r| r.intersects(rel_rect)) {
                                any_intersects = true;
                                break;
                            }
                        }
                    }
                    !saw_bounds || any_intersects
                };
                if geom_ok {
                    if found.is_some() {
                        ambiguous = true;
                        break;
                    }
                    found = Some((si, ei));
                }
            }
        }
        search_from = match_start
            + page_text[match_start..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
        if search_from >= page_text.len() {
            break;
        }
    }

    let unique = if ambiguous { None } else { found };
    let spans = unique
        .map(|(si, ei)| spans_for_page_chars(page_chars, si, ei))
        .filter(|spans| !spans.is_empty() && spans.len() <= MAX_CHAR_SPANS);
    match spans {
        Some(spans) => AnchorResolution::Relocated {
            rects: anchor.rects.clone(),
            char_span: spans[0],
            char_spans: spans,
        },
        None => AnchorResolution::Unresolved {
            rects: anchor.rects.clone(),
            reason: "The saved text selection could not be restored on this page.",
        },
    }
}

fn spans_for_page_chars(
    page_chars: &[PageChar],
    start_idx: usize,
    end_idx: usize,
) -> Vec<CharSpan> {
    let mut selected = Vec::new();
    let mut unselected = Vec::new();
    for (idx, item) in page_chars.iter().enumerate() {
        if item.ch == '\n' && item.bounds.is_none() {
            continue;
        }
        if idx >= start_idx && idx <= end_idx {
            selected.push(item.offset);
        } else {
            unselected.push(item.offset);
        }
    }
    if selected.is_empty() {
        return Vec::new();
    }
    selected.sort_unstable();
    selected.dedup();
    unselected.sort_unstable();
    unselected.dedup();

    let mut spans = Vec::new();
    let mut run_start = selected[0];
    let mut run_end = selected[0];
    for &off in &selected[1..] {
        let pos = unselected.partition_point(|&u| u <= run_end);
        let has_gap = unselected.get(pos).is_some_and(|&u| u < off);
        if has_gap {
            if let Some(end) = run_end.checked_add(1) {
                spans.push(CharSpan {
                    start: run_start,
                    end,
                });
            }
            run_start = off;
            run_end = off;
        } else {
            run_end = off;
        }
    }
    if let Some(end) = run_end.checked_add(1) {
        spans.push(CharSpan {
            start: run_start,
            end,
        });
    }
    spans
}

pub fn is_valid_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn has_disallowed_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

fn has_disallowed_multiline_control(text: &str) -> bool {
    text.chars().any(|c| c.is_control() && c != '\n')
}

#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq)]
pub struct IndexedPdfReference {
    pub node: NodeId,
    pub visible_text: String,
    pub user_note: String,
    pub reference: PdfSourceReference,
}

#[cfg(feature = "runtime")]
pub(crate) mod projection {
    use rusqlite::{Connection, params};

    use super::{IndexedPdfReference, ParsedNote, PdfSourceReference, parse_note_body};
    use crate::model::NodeId;
    use crate::projection::Result;

    pub(crate) fn create_tables(db: &Connection) -> Result<()> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pdf_references(
                node TEXT PRIMARY KEY NOT NULL,
                work TEXT NOT NULL,
                edition_clock INTEGER NOT NULL,
                edition_device INTEGER NOT NULL,
                media_sha256 TEXT NOT NULL,
                page_index INTEGER NOT NULL,
                record TEXT NOT NULL,
                visible_text TEXT NOT NULL,
                user_note TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS pdf_references_page
                ON pdf_references(media_sha256, page_index);",
        )?;
        Ok(())
    }

    pub(crate) fn reset(db: &Connection) -> Result<()> {
        db.execute("DELETE FROM pdf_references", [])?;
        Ok(())
    }

    pub(crate) fn sync_note(db: &Connection, node: NodeId, body: &str) -> Result<()> {
        let key = serde_json::to_string(&node)?;
        match parse_note_body(body) {
            ParsedNote::Valid {
                visible_text,
                user_note,
                reference,
            } => {
                let work = serde_json::to_string(&reference.target.edition.work)?;
                let record = serde_json::to_string(&reference)?;
                db.prepare_cached(
                    "INSERT OR REPLACE INTO pdf_references(
                        node, work, edition_clock, edition_device, media_sha256,
                        page_index, record, visible_text, user_note
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?
                .execute(params![
                    key,
                    work,
                    reference.target.edition.edition.clock.cast_signed(),
                    reference.target.edition.edition.device.cast_signed(),
                    reference.target.media_sha256,
                    i64::from(reference.target.page_index),
                    record,
                    visible_text,
                    user_note,
                ])?;
            }
            ParsedNote::Plain(_) | ParsedNote::Invalid { .. } => {
                db.prepare_cached("DELETE FROM pdf_references WHERE node=?1")?
                    .execute([key])?;
            }
        }
        Ok(())
    }

    pub(crate) fn for_page(
        db: &Connection,
        media_sha256: &str,
        page_index: u32,
    ) -> Result<Vec<IndexedPdfReference>> {
        let mut stmt = db.prepare_cached(
            "SELECT node, record, visible_text, user_note
             FROM pdf_references
             WHERE media_sha256=?1 AND page_index=?2
             ORDER BY rowid ASC",
        )?;
        let mut rows = stmt.query(params![media_sha256, i64::from(page_index)])?;
        read_rows(&mut rows)
    }

    pub(crate) fn for_media(
        db: &Connection,
        media_sha256: &str,
    ) -> Result<Vec<IndexedPdfReference>> {
        let mut stmt = db.prepare_cached(
            "SELECT node, record, visible_text, user_note
             FROM pdf_references
             WHERE media_sha256=?1
             ORDER BY page_index ASC, rowid ASC",
        )?;
        let mut rows = stmt.query(params![media_sha256])?;
        read_rows(&mut rows)
    }

    fn read_rows(rows: &mut rusqlite::Rows<'_>) -> Result<Vec<IndexedPdfReference>> {
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let node: NodeId = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let reference: PdfSourceReference = serde_json::from_str(&row.get::<_, String>(1)?)?;
            let visible_text: String = row.get(2)?;
            let user_note: String = row.get(3)?;
            out.push(IndexedPdfReference {
                node,
                visible_text,
                user_note,
                reference,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NodeId, OpId};

    fn sample_ref(with_anchor: bool) -> PdfSourceReference {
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
        let crop = PdfRect {
            left: 36.0,
            bottom: 36.0,
            right: 576.0,
            top: 756.0,
        };
        PdfSourceReference {
            version: RECORD_VERSION,
            target: PdfSourceTarget {
                edition,
                media_sha256: "a".repeat(64),
                page_index: 3,
            },
            display: PdfSourceDisplay {
                title: "Along the Estuary".into(),
                credits: "Mira Rao".into(),
                page_label: Some("iv".into()),
                page_count: Some(96),
                quote: with_anchor.then(|| "The tide turns quietly.".into()),
            },
            anchor: with_anchor.then(|| PdfHighlightAnchor {
                anchor_version: ANCHOR_VERSION,
                text_layer_version: TEXT_LAYER_VERSION,
                crop,
                rotation: 0,
                rects: vec![PdfRect {
                    left: 10.0,
                    bottom: 200.0,
                    right: 140.0,
                    top: 212.0,
                }],
                char_span: Some(CharSpan { start: 10, end: 33 }),
                char_spans: Vec::new(),
                exact_quote: "The tide turns quietly.".into(),
                prefix: "before ".into(),
                suffix: " after".into(),
            }),
        }
    }

    #[test]
    fn round_trip_highlight_and_note_body() {
        let reference = sample_ref(true);
        let body = compose_note_body("Key observation.", &reference).unwrap();
        assert!(body.starts_with("Key observation.\n\n> The tide turns quietly."));
        let ParsedNote::Valid {
            visible_text,
            user_note,
            reference: decoded,
        } = parse_note_body(&body)
        else {
            panic!("expected valid parsed note");
        };
        assert_eq!(user_note, "Key observation.");
        assert_eq!(
            visible_text,
            "Key observation.\n\n> The tide turns quietly."
        );
        assert_eq!(*decoded, reference);
    }

    #[test]
    fn source_edits_preserve_note_spacing_and_refuse_invalid_pages() {
        let mut reference = sample_ref(true);
        let note = "  notes\n\n  with indentation\n";
        let body = compose_note_body(note, &reference).unwrap();
        assert!(
            matches!(parse_note_body(&body),ParsedNote::Valid{user_note,..} if user_note==note)
        );
        reference.target.page_index = u32::MAX;
        assert!(reference.validate().is_err());
    }

    #[test]
    fn corrupted_record_preserves_text_as_invalid() {
        let reference = sample_ref(true);
        let mut body = compose_note_body("Keep this note.", &reference).unwrap();
        body.push_str("corrupted");
        let ParsedNote::Invalid {
            visible_text,
            reason,
        } = parse_note_body(&body)
        else {
            panic!("expected invalid parsed note");
        };
        assert_eq!(visible_text, "Keep this note.\n\n> The tide turns quietly.");
        assert!(!reason.is_empty());
    }

    #[test]
    fn resolve_anchor_checks_crop_rotation_and_unique_relocation() {
        let reference = sample_ref(true);
        let anchor = reference.anchor.as_ref().unwrap();
        let crop = anchor.crop;
        let text = "before The tide turns quietly. after";
        let chars: Vec<PageChar> = text
            .chars()
            .enumerate()
            .map(|(i, ch)| PageChar {
                offset: (i as u32) + 3,
                ch,
                bounds: Some(PdfRect {
                    left: crop.left + 10.0 + (i as f32) * 3.0,
                    bottom: crop.bottom + 200.0,
                    right: crop.left + 13.0 + (i as f32) * 3.0,
                    top: crop.bottom + 212.0,
                }),
            })
            .collect();

        // Same layer version restores directly.
        assert!(matches!(
            resolve_anchor(anchor, crop, 0, TEXT_LAYER_VERSION, &chars),
            AnchorResolution::Restored {
                char_span: Some(CharSpan { start: 10, end: 33 }),
                ..
            }
        ));

        // Changed text layer version relocates uniquely via quote + context + geometry.
        assert!(matches!(
            resolve_anchor(anchor, crop, 0, TEXT_LAYER_VERSION + 1, &chars),
            AnchorResolution::Relocated {
                char_span: CharSpan { start: 10, end: 33 },
                ..
            }
        ));

        // Changed crop invalidates geometry and does not reuse stale rectangles.
        let shifted_crop = PdfRect {
            left: 0.0,
            bottom: 0.0,
            right: 612.0,
            top: 792.0,
        };
        assert!(matches!(
            resolve_anchor(anchor, shifted_crop, 0, TEXT_LAYER_VERSION, &chars),
            AnchorResolution::Unresolved { rects, .. } if rects.is_empty()
        ));
    }

    #[test]
    fn relocation_stops_at_the_second_match_on_a_dense_page() {
        let reference = sample_ref(true);
        let mut anchor = reference.anchor.clone().unwrap();
        anchor.exact_quote = "a".into();
        anchor.prefix.clear();
        anchor.suffix.clear();
        anchor.char_span = Some(CharSpan { start: 0, end: 1 });
        anchor.char_spans.clear();
        let crop = anchor.crop;
        let chars: Vec<PageChar> = (0..65_536u32)
            .map(|offset| PageChar {
                offset,
                ch: 'a',
                bounds: None,
            })
            .collect();

        let started = std::time::Instant::now();
        let resolution = resolve_anchor(&anchor, crop, 0, TEXT_LAYER_VERSION + 1, &chars);
        let elapsed = started.elapsed();

        assert!(matches!(resolution, AnchorResolution::Unresolved { .. }));
        // Building spans for every repeat took billions of steps; the search
        // must now give up as soon as the quote is known to be ambiguous.
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "ambiguous relocation took {elapsed:?}"
        );
    }

    #[test]
    fn relocation_still_finds_a_single_match_among_unrelated_text() {
        let reference = sample_ref(true);
        let mut anchor = reference.anchor.clone().unwrap();
        anchor.exact_quote = "b".into();
        anchor.prefix.clear();
        anchor.suffix.clear();
        anchor.char_span = Some(CharSpan { start: 0, end: 1 });
        anchor.char_spans.clear();
        let crop = anchor.crop;
        let chars: Vec<PageChar> = (0..4_096u32)
            .map(|offset| PageChar {
                offset,
                ch: if offset == 4_000 { 'b' } else { 'a' },
                bounds: None,
            })
            .collect();

        assert!(matches!(
            resolve_anchor(&anchor, crop, 0, TEXT_LAYER_VERSION + 1, &chars),
            AnchorResolution::Relocated {
                char_span: CharSpan {
                    start: 4_000,
                    end: 4_001
                },
                ..
            }
        ));
    }

    #[test]
    fn disjoint_char_spans_round_trip_and_restore_without_middle_column() {
        let mut reference = sample_ref(true);
        let crop = reference.anchor.as_ref().unwrap().crop;
        let l1_rect = PdfRect {
            left: 14.0,
            bottom: 664.0,
            right: 90.0,
            top: 676.0,
        };
        let l2_rect = PdfRect {
            left: 14.0,
            bottom: 644.0,
            right: 90.0,
            top: 656.0,
        };
        reference.display.quote = Some("Left one.\nLeft two.".into());
        reference.anchor = Some(PdfHighlightAnchor {
            anchor_version: ANCHOR_VERSION,
            text_layer_version: TEXT_LAYER_VERSION,
            crop,
            rotation: 0,
            rects: vec![l1_rect, l2_rect],
            char_span: None,
            char_spans: vec![
                CharSpan { start: 0, end: 9 },
                CharSpan { start: 21, end: 30 },
            ],
            exact_quote: "Left one.\nLeft two.".into(),
            prefix: String::new(),
            suffix: "\n\nRight one.".into(),
        });

        let body = compose_note_body("Column note.", &reference).unwrap();
        let ParsedNote::Valid {
            reference: decoded, ..
        } = parse_note_body(&body)
        else {
            panic!("expected valid disjoint-span PDF source note");
        };
        assert_eq!(*decoded, reference);

        // Build fitted-order PageChars for native order L1 (0..9), R1 (10..20), L2 (21..30), R2 (31..41).
        let mut chars = Vec::new();
        let push_line =
            |chars: &mut Vec<PageChar>, text: &str, start_off: u32, x0: f32, y0: f32| {
                for (i, ch) in text.chars().enumerate() {
                    chars.push(PageChar {
                        offset: start_off + i as u32,
                        ch,
                        bounds: Some(PdfRect {
                            left: crop.left + x0 + (i as f32) * 8.0,
                            bottom: crop.bottom + y0,
                            right: crop.left + x0 + (i as f32) * 8.0 + 7.0,
                            top: crop.bottom + y0 + 12.0,
                        }),
                    });
                }
            };
        push_line(&mut chars, "Left one.", 0, 14.0, 664.0);
        chars.push(PageChar {
            offset: 20,
            ch: '\n',
            bounds: None,
        });
        push_line(&mut chars, "Left two.", 21, 14.0, 644.0);
        chars.push(PageChar {
            offset: 9,
            ch: '\n',
            bounds: None,
        });
        chars.push(PageChar {
            offset: 9,
            ch: '\n',
            bounds: None,
        });
        push_line(&mut chars, "Right one.", 10, 314.0, 664.0);
        chars.push(PageChar {
            offset: 30,
            ch: '\n',
            bounds: None,
        });
        push_line(&mut chars, "Right two.", 31, 314.0, 644.0);

        let anchor = decoded.anchor.as_ref().unwrap();
        let expected = vec![
            CharSpan { start: 0, end: 9 },
            CharSpan { start: 21, end: 30 },
        ];
        assert!(matches!(
            resolve_anchor(anchor, crop, 0, TEXT_LAYER_VERSION, &chars),
            AnchorResolution::Restored {
                char_span: None,
                char_spans,
                ..
            } if char_spans == expected
        ));
        assert!(matches!(
            resolve_anchor(anchor, crop, 0, TEXT_LAYER_VERSION + 1, &chars),
            AnchorResolution::Relocated {
                char_spans,
                ..
            } if char_spans == expected
        ));
    }

    #[test]
    fn legacy_v1_record_without_char_spans_reopens_cleanly() {
        let reference = sample_ref(true);
        let body = compose_note_body("Legacy note.", &reference).unwrap();
        // Contiguous selections keep v1 JSON byte-compatible (no `char_spans` key emitted).
        assert!(!body.contains("char_spans"));
        let ParsedNote::Valid {
            reference: decoded, ..
        } = parse_note_body(&body)
        else {
            panic!("expected legacy v1 record to parse");
        };
        let anchor = decoded.anchor.as_ref().unwrap();
        assert_eq!(anchor.char_span, Some(CharSpan { start: 10, end: 33 }));
        assert!(anchor.char_spans.is_empty());
        assert_eq!(
            anchor.effective_char_spans(),
            vec![CharSpan { start: 10, end: 33 }]
        );
    }
}
