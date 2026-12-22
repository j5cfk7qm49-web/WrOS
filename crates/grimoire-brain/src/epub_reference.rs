//! Versioned, bounded EPUB source references stored inside ordinary Brain notes
//! and indexed as a disposable SQLite projection.
//!
//! The envelope matches the PDF record (edition key and attachment SHA-256),
//! with its own marker and locator version. A point reuses the reader's
//! width-independent `reading::Place` JSON shape. A highlight adds a second
//! logical endpoint in the same spine item and the exact quote with context.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::library::EditionKey;
#[cfg(feature = "runtime")]
use crate::model::NodeId;
use crate::pdf_reference::is_valid_sha256;

pub const RECORD_VERSION: u32 = 1;
pub const LOCATOR_VERSION: u32 = 1;

pub const MAX_RECORD_BYTES: usize = 12_288;
pub const MAX_TITLE_BYTES: usize = 256;
pub const MAX_CREDITS_BYTES: usize = 256;
pub const MAX_SECTION_BYTES: usize = 256;
pub const MAX_QUOTE_BYTES: usize = 2048;
pub const MAX_EXACT_QUOTE_BYTES: usize = 2048;
pub const MAX_CONTEXT_BYTES: usize = 128;
pub const MAX_HREF_BYTES: usize = 1024;
pub const MAX_CFI_BYTES: usize = 1024;
pub const MAX_ELEMENT_DEPTH: usize = 256;
pub const MAX_CAPTURE_ID_BYTES: usize = 32;
/// The reader keeps at most 12 graphemes, 256 bytes, before a place.
pub const MAX_PLACE_BEFORE_BYTES: usize = 256;
/// The reader's excerpt and the text after it share 768 bytes.
pub const MAX_PLACE_AFTER_BYTES: usize = 768;

const MARKER_TAG: &str = "[wros-epub-source";
const MARKER_V1_PREFIX: &str = "[wros-epub-source v1] ";

/// The reader's width-independent place, field for field. The app converts it
/// to and from `grimoire_core::epub::reading::Place` through serde.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpubPlace {
    /// The normalized spine href inside the package.
    pub href: String,
    pub version: u32,
    pub block: u64,
    pub grapheme: u64,
    pub element: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfi: Option<String>,
    pub before: String,
    pub excerpt: String,
    pub after: String,
}

impl EpubPlace {
    fn validate(&self) -> Result<(), &'static str> {
        if self.href.is_empty() || self.href.len() > MAX_HREF_BYTES || has_control(&self.href) {
            return Err("Invalid EPUB spine href");
        }
        if self.version == 0 {
            return Err("Invalid EPUB text version");
        }
        if self.block > u64::from(u32::MAX) || self.grapheme > u64::from(u32::MAX) {
            return Err("Invalid EPUB place");
        }
        if self.element.len() > MAX_ELEMENT_DEPTH {
            return Err("Invalid EPUB element path");
        }
        if let Some(cfi) = &self.cfi
            && (cfi.len() > MAX_CFI_BYTES || has_control(cfi) || !cfi.starts_with("epubcfi("))
        {
            return Err("Invalid EPUB CFI");
        }
        if self.before.len() > MAX_PLACE_BEFORE_BYTES
            || self.excerpt.len() + self.after.len() > MAX_PLACE_AFTER_BYTES
            || [&self.before, &self.excerpt, &self.after]
                .into_iter()
                .any(|text| has_multiline_control(text))
        {
            return Err("Invalid EPUB place context");
        }
        Ok(())
    }

    /// Logical order within one spine item.
    pub fn order(&self) -> (u64, u64) {
        (self.block, self.grapheme)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpubSourceTarget {
    pub edition: EditionKey,
    pub media_sha256: String,
}

/// The second endpoint of a highlight and the evidence that validates it.
/// `end` is the place of the last selected grapheme, inclusive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpubSpan {
    pub end: EpubPlace,
    pub exact_quote: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpubLocator {
    pub locator_version: u32,
    pub start: EpubPlace,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<EpubSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpubSourceDisplay {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub credits: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpubSourceReference {
    pub version: u32,
    pub target: EpubSourceTarget,
    pub display: EpubSourceDisplay,
    pub locator: EpubLocator,
    /// The capture form's identity, so a retried save finds its first write.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub capture: String,
}

impl EpubSourceReference {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != RECORD_VERSION {
            return Err("Unsupported EPUB source reference version");
        }
        if !is_valid_sha256(&self.target.media_sha256) {
            return Err("Invalid EPUB attachment hash");
        }
        if self.display.title.len() > MAX_TITLE_BYTES || has_control(&self.display.title) {
            return Err("Invalid EPUB source title");
        }
        if self.display.credits.len() > MAX_CREDITS_BYTES || has_control(&self.display.credits) {
            return Err("Invalid EPUB source credits");
        }
        if let Some(section) = &self.display.section
            && (section.len() > MAX_SECTION_BYTES || has_control(section))
        {
            return Err("Invalid EPUB section label");
        }
        if let Some(quote) = &self.display.quote
            && (quote.len() > MAX_QUOTE_BYTES || has_multiline_control(quote))
        {
            return Err("Invalid EPUB quote");
        }
        if self.capture.len() > MAX_CAPTURE_ID_BYTES
            || !self.capture.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid EPUB capture identity");
        }
        let locator = &self.locator;
        if locator.locator_version != LOCATOR_VERSION {
            return Err("Unsupported EPUB locator version");
        }
        locator.start.validate()?;
        if let Some(span) = &locator.span {
            span.end.validate()?;
            if span.end.href != locator.start.href {
                return Err("An EPUB highlight must stay in one spine item");
            }
            if span.end.order() < locator.start.order() {
                return Err("An EPUB highlight ends before it starts");
            }
            if span.exact_quote.is_empty()
                || span.exact_quote.len() > MAX_EXACT_QUOTE_BYTES
                || has_multiline_control(&span.exact_quote)
            {
                return Err("Invalid EPUB exact quote");
            }
            if span.prefix.len() > MAX_CONTEXT_BYTES
                || span.suffix.len() > MAX_CONTEXT_BYTES
                || has_multiline_control(&span.prefix)
                || has_multiline_control(&span.suffix)
            {
                return Err("Invalid EPUB quote context");
            }
        }
        Ok(())
    }

    pub fn is_highlight(&self) -> bool {
        self.locator.span.is_some()
    }

    pub fn source_line(&self) -> String {
        let mut parts = Vec::new();
        for text in [&self.display.title, &self.display.credits] {
            let text = text.trim();
            if !text.is_empty() {
                parts.push(text.to_owned());
            }
        }
        match self
            .display
            .section
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(section) => parts.push(format!("EPUB · {section}")),
            None => parts.push("EPUB place".to_owned()),
        }
        parts.join(" · ")
    }

    /// The quote the writer saw at capture, for recovery and missing media.
    pub fn saved_quote(&self) -> Option<&str> {
        self.display
            .quote
            .as_deref()
            .or(self
                .locator
                .span
                .as_ref()
                .map(|span| span.exact_quote.as_str()))
            .map(str::trim)
            .filter(|quote| !quote.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParsedEpubNote {
    /// No EPUB source marker. The note may still carry another source.
    Plain(String),
    Valid {
        visible_text: String,
        user_note: String,
        reference: Box<EpubSourceReference>,
    },
    Invalid {
        visible_text: String,
        reason: String,
    },
}

#[derive(Serialize, Deserialize)]
struct NoteRecord {
    #[serde(flatten)]
    reference: EpubSourceReference,
    // Older readers ignore this extra field. Absence keeps the original inference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generated_source_v1: Option<bool>,
}

pub fn compose_note_body(
    user_note: &str,
    reference: &EpubSourceReference,
) -> Result<String, &'static str> {
    reference.validate()?;
    let record = NoteRecord {
        reference: reference.clone(),
        generated_source_v1: trimmed_quote(reference)
            .is_none()
            .then_some(user_note.is_empty()),
    };
    let json = serde_json::to_string(&record).map_err(|_| "Could not encode EPUB source")?;
    let record_line = format!("{MARKER_V1_PREFIX}{json}");
    if record_line.len() > MAX_RECORD_BYTES {
        return Err("EPUB source record exceeds size limit");
    }
    let quote = trimmed_quote(reference);
    let mut body = String::new();
    match (user_note.is_empty(), quote) {
        (false, Some(quote)) => {
            body.push_str(user_note);
            body.push_str("\n\n");
            push_blockquote(&mut body, quote);
        }
        (false, None) => body.push_str(user_note),
        (true, Some(quote)) => push_blockquote(&mut body, quote),
        (true, None) => body.push_str(&reference.source_line()),
    }
    let _ = write!(body, "\n\n{record_line}");
    Ok(body)
}

fn trimmed_quote(reference: &EpubSourceReference) -> Option<&str> {
    reference
        .display
        .quote
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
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

pub fn parse_note_body(body: &str) -> ParsedEpubNote {
    let mut marker_start = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        if line.starts_with(MARKER_TAG) {
            marker_start = Some(offset);
        }
        offset += line.len();
    }
    let Some(start) = marker_start else {
        return ParsedEpubNote::Plain(body.to_owned());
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
    let invalid = |reason: &str| ParsedEpubNote::Invalid {
        visible_text: body.to_owned(),
        reason: reason.to_owned(),
    };
    if record_line.len() > MAX_RECORD_BYTES {
        return invalid("EPUB source record exceeds size limit");
    }
    let Some(json) = record_line.strip_prefix(MARKER_V1_PREFIX) else {
        return invalid("EPUB source record header is malformed or unsupported");
    };
    let Ok(NoteRecord {
        reference,
        generated_source_v1,
    }) = serde_json::from_str(json)
    else {
        return invalid("EPUB source record could not be parsed");
    };
    if let Err(reason) = reference.validate() {
        return invalid(reason);
    }
    let user_note = if generated_source_v1 == Some(false) && trimmed_quote(&reference).is_none() {
        visible_text.clone()
    } else {
        extract_user_note(&visible_text, &reference)
    };
    ParsedEpubNote::Valid {
        visible_text,
        user_note,
        reference: Box::new(reference),
    }
}

fn extract_user_note(visible_text: &str, reference: &EpubSourceReference) -> String {
    if let Some(quote) = trimmed_quote(reference) {
        let mut quoted = String::new();
        push_blockquote(&mut quoted, quote);
        if visible_text == quoted {
            return String::new();
        }
        if let Some(prefix) = visible_text.strip_suffix(&format!("\n\n{quoted}")) {
            return prefix.to_owned();
        }
    } else if visible_text == reference.source_line() {
        return String::new();
    }
    visible_text.to_owned()
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

fn has_multiline_control(text: &str) -> bool {
    text.chars().any(|c| c.is_control() && c != '\n')
}

#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq)]
pub struct IndexedEpubReference {
    pub node: NodeId,
    pub visible_text: String,
    pub user_note: String,
    pub reference: EpubSourceReference,
}

#[cfg(feature = "runtime")]
pub(crate) mod projection {
    use rusqlite::{Connection, params};

    use super::{EpubSourceReference, IndexedEpubReference, ParsedEpubNote, parse_note_body};
    use crate::model::NodeId;
    use crate::projection::Result;

    pub(crate) fn create_tables(db: &Connection) -> Result<()> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS epub_references(
                node TEXT PRIMARY KEY NOT NULL,
                work TEXT NOT NULL,
                edition_clock INTEGER NOT NULL,
                edition_device INTEGER NOT NULL,
                media_sha256 TEXT NOT NULL,
                href TEXT NOT NULL,
                capture TEXT NOT NULL,
                record TEXT NOT NULL,
                visible_text TEXT NOT NULL,
                user_note TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS epub_references_media
                ON epub_references(media_sha256, href);
             CREATE INDEX IF NOT EXISTS epub_references_capture
                ON epub_references(capture);",
        )?;
        Ok(())
    }

    pub(crate) fn reset(db: &Connection) -> Result<()> {
        db.execute("DELETE FROM epub_references", [])?;
        Ok(())
    }

    pub(crate) fn sync_note(db: &Connection, node: NodeId, body: &str) -> Result<()> {
        let key = serde_json::to_string(&node)?;
        match parse_note_body(body) {
            ParsedEpubNote::Valid {
                visible_text,
                user_note,
                reference,
            } => {
                let work = serde_json::to_string(&reference.target.edition.work)?;
                let record = serde_json::to_string(&reference)?;
                db.prepare_cached(
                    "INSERT OR REPLACE INTO epub_references(
                        node, work, edition_clock, edition_device, media_sha256,
                        href, capture, record, visible_text, user_note
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )?
                .execute(params![
                    key,
                    work,
                    reference.target.edition.edition.clock.cast_signed(),
                    reference.target.edition.edition.device.cast_signed(),
                    reference.target.media_sha256,
                    reference.locator.start.href,
                    reference.capture,
                    record,
                    visible_text,
                    user_note,
                ])?;
            }
            ParsedEpubNote::Plain(_) | ParsedEpubNote::Invalid { .. } => {
                db.prepare_cached("DELETE FROM epub_references WHERE node=?1")?
                    .execute([key])?;
            }
        }
        Ok(())
    }

    pub(crate) fn for_media(
        db: &Connection,
        media_sha256: &str,
    ) -> Result<Vec<IndexedEpubReference>> {
        let mut stmt = db.prepare_cached(
            "SELECT node, record, visible_text, user_note
             FROM epub_references
             WHERE media_sha256=?1
             ORDER BY href ASC, rowid ASC",
        )?;
        let mut rows = stmt.query(params![media_sha256])?;
        read_rows(&mut rows)
    }

    pub(crate) fn for_capture(db: &Connection, capture: &str) -> Result<Vec<IndexedEpubReference>> {
        let mut stmt = db.prepare_cached(
            "SELECT node, record, visible_text, user_note
             FROM epub_references
             WHERE capture=?1
             ORDER BY rowid ASC",
        )?;
        let mut rows = stmt.query(params![capture])?;
        read_rows(&mut rows)
    }

    fn read_rows(rows: &mut rusqlite::Rows<'_>) -> Result<Vec<IndexedEpubReference>> {
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let node: NodeId = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let reference: EpubSourceReference = serde_json::from_str(&row.get::<_, String>(1)?)?;
            out.push(IndexedEpubReference {
                node,
                visible_text: row.get(2)?,
                user_note: row.get(3)?,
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

    fn place(block: u64, grapheme: u64, excerpt: &str) -> EpubPlace {
        EpubPlace {
            href: "OEBPS/ch1.xhtml".into(),
            version: 1,
            block,
            grapheme,
            element: vec![1, 2, block as u32 + 1],
            cfi: Some(format!("epubcfi(/6/2!/4/{}/1:{grapheme})", 2 * (block + 1))),
            before: "along ".into(),
            excerpt: excerpt.into(),
            after: " bank".into(),
        }
    }

    fn sample(highlight: bool) -> EpubSourceReference {
        let edition = EditionKey {
            work: NodeId::Note(OpId {
                clock: 1,
                device: 7,
            }),
            edition: OpId {
                clock: 2,
                device: 7,
            },
        };
        EpubSourceReference {
            version: RECORD_VERSION,
            target: EpubSourceTarget {
                edition,
                media_sha256: "a".repeat(64),
            },
            display: EpubSourceDisplay {
                title: "Along the Estuary".into(),
                credits: "Mira Rao".into(),
                section: Some("Section 1".into()),
                quote: highlight.then(|| "The tide turned".into()),
            },
            locator: EpubLocator {
                locator_version: LOCATOR_VERSION,
                start: place(0, 0, "The tide turned"),
                span: highlight.then(|| EpubSpan {
                    end: place(0, 14, "d along"),
                    exact_quote: "The tide turned".into(),
                    prefix: String::new(),
                    suffix: " along the bank.".into(),
                }),
            },
            capture: "0123456789abcdef".into(),
        }
    }

    #[test]
    fn highlight_and_point_round_trip_through_the_note_body() {
        for highlight in [true, false] {
            let reference = sample(highlight);
            let body = compose_note_body("Tides matter.", &reference).unwrap();
            let ParsedEpubNote::Valid {
                user_note,
                reference: decoded,
                visible_text,
            } = parse_note_body(&body)
            else {
                panic!("expected a valid EPUB note");
            };
            assert_eq!(user_note, "Tides matter.");
            assert_eq!(*decoded, reference);
            assert_eq!(decoded.is_highlight(), highlight);
            if highlight {
                assert_eq!(visible_text, "Tides matter.\n\n> The tide turned");
            }
        }
        // A point with no words shows its source line and keeps an empty note.
        let reference = sample(false);
        let body = compose_note_body("", &reference).unwrap();
        assert!(body.starts_with("Along the Estuary · Mira Rao · EPUB · Section 1"));
        assert!(matches!(
            parse_note_body(&body),
            ParsedEpubNote::Valid { user_note, .. } if user_note.is_empty()
        ));
    }

    #[test]
    fn rc36_cr251_004_literal_source_is_a_note() {
        let reference = sample(false);
        let line = reference.source_line();
        let literal = compose_note_body(&line, &reference).unwrap();
        let generated = compose_note_body("", &reference).unwrap();
        assert_ne!(literal, generated);
        assert!(
            matches!(parse_note_body(&literal), ParsedEpubNote::Valid { user_note, .. } if user_note == line)
        );
        assert!(
            matches!(parse_note_body(&generated), ParsedEpubNote::Valid { user_note, .. } if user_note.is_empty())
        );
        let legacy = format!(
            "{line}\n\n{MARKER_V1_PREFIX}{}",
            serde_json::to_string(&reference).unwrap()
        );
        assert!(
            matches!(parse_note_body(&legacy), ParsedEpubNote::Valid { user_note, .. } if user_note.is_empty())
        );
    }

    #[test]
    fn rc36_cr251_005_broken_marker_preserves_every_line() {
        let prose = "Notes\n\n[wros-epub-source is prose\n  Keep this line.  \n";
        assert!(
            matches!(parse_note_body(prose), ParsedEpubNote::Invalid { visible_text, .. } if visible_text == prose)
        );
    }

    #[test]
    fn epub_and_pdf_markers_never_read_each_other() {
        let body = compose_note_body("Note", &sample(true)).unwrap();
        assert!(matches!(
            crate::pdf_reference::parse_note_body(&body),
            crate::pdf_reference::ParsedNote::Plain(_)
        ));
        assert!(matches!(
            parse_note_body("A plain note"),
            ParsedEpubNote::Plain(_)
        ));
    }

    #[test]
    fn validation_bounds_every_field() {
        let mut bad = sample(true);
        bad.locator.span.as_mut().unwrap().end.href = "OEBPS/ch2.xhtml".into();
        assert!(bad.validate().is_err(), "a span crosses spine items");

        let mut bad = sample(true);
        bad.locator.start.grapheme = 20;
        assert!(bad.validate().is_err(), "a span ends before it starts");

        let mut bad = sample(true);
        bad.locator.span.as_mut().unwrap().exact_quote = "x".repeat(MAX_EXACT_QUOTE_BYTES + 1);
        assert!(bad.validate().is_err());

        let mut bad = sample(true);
        bad.locator.span.as_mut().unwrap().exact_quote.clear();
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.locator.start.element = vec![1; MAX_ELEMENT_DEPTH + 1];
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.locator.start.cfi = Some("not a cfi".into());
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.locator.locator_version = LOCATOR_VERSION + 1;
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.capture = "not hex!".into();
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.display.title = "Tab\there".into();
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.target.media_sha256 = "short".into();
        assert!(bad.validate().is_err());

        let mut bad = sample(false);
        bad.locator.start.excerpt = "x".repeat(MAX_PLACE_AFTER_BYTES + 1);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn a_broken_record_keeps_the_note_text_and_reports_why() {
        let mut body = compose_note_body("Keep this.", &sample(true)).unwrap();
        body.push_str("garbage");
        let ParsedEpubNote::Invalid {
            visible_text,
            reason,
        } = parse_note_body(&body)
        else {
            panic!("expected an invalid EPUB note");
        };
        assert_eq!(visible_text, body);
        assert!(!reason.is_empty());

        let future = "Words\n\n[wros-epub-source v2] {}";
        assert!(matches!(
            parse_note_body(future),
            ParsedEpubNote::Invalid { visible_text, .. } if visible_text == future
        ));
    }

    #[test]
    fn the_point_serializes_like_the_reader_place() {
        let json = serde_json::to_value(&sample(false).locator.start).unwrap();
        let keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        for key in [
            "href", "version", "block", "grapheme", "element", "cfi", "before", "excerpt", "after",
        ] {
            assert!(keys.iter().any(|k| k == key), "missing {key}");
        }
        let mut no_cfi = sample(false).locator.start;
        no_cfi.cfi = None;
        assert!(
            serde_json::to_string(&no_cfi)
                .unwrap()
                .find("cfi")
                .is_none()
        );
    }
}
