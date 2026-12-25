//! Bounded, public-source footnote parsing shared by native publishing adapters.
use crate::notes;
use super::{Side, signs};
use anyhow::{Result, ensure};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;

/// What the signs before a paragraph's words say about it.
#[derive(Default)]
pub(super) struct Sign {
    pub side: Side,
    /// The dot or number of an item.
    pub mark: Option<String>,
}

impl Sign {
    /// The sign at the start of a paragraph's text, and the rest of the text.
    pub fn take(text: &str) -> Option<(Sign, &str)> {
        // The words may only come after it, in italics.
        let padded = format!("{text}a");
        let (side, mark, words) = signs(&padded);
        let front = padded.len() - words.len();
        let mark = mark.map(str::to_string);
        (front > 0).then(|| (Sign { side, mark }, &text[front..]))
    }
}

/// The lists an event stands in. A list with hyphens is dialogue as often as
/// not, so a hyphen stays a hyphen.
#[derive(Default)]
pub(super) struct Lists(Vec<Option<u64>>);

impl Lists {
    pub fn open(&mut self, start: Option<u64>) {
        self.0.push(start);
    }

    pub fn close(&mut self) {
        self.0.pop();
    }

    /// What stands before the next item: its sign, or signs to print as typed.
    pub fn next(&mut self) -> (Option<Sign>, String) {
        let Some(Some(n)) = self.0.last_mut() else {
            return (None, "- ".into());
        };
        let mark = format!("{n}.");
        *n += 1;
        match Sign::take(&format!("{mark} ")) {
            Some((sign, _)) => (Some(sign), String::new()),
            None => (None, format!("{mark} ")),
        }
    }
}

pub(super) fn with_scene<T>(
    source: &str,
    render: impl for<'a> FnOnce(&[Event<'a>], &HashMap<String, Vec<Event<'a>>>) -> Result<T>,
) -> Result<Option<T>> {
    if !source.contains("[^") {
        return Ok(None);
    }
    ensure!(
        source.len() <= 2 * 1024 * 1024 && source.matches("[^").count() <= 8192,
        "footnoted scene exceeds 2 MiB or 8192 markers; choose Markdown only"
    );
    let public = notes::strip_notes(source);
    let analysis = crate::footnotes::analyze_footnotes(&public);
    if analysis.references.is_empty() && analysis.definitions.is_empty() {
        return Ok(None);
    }
    ensure!(
        analysis.missing_definitions.is_empty() && analysis.duplicate_definitions.is_empty(),
        "resolve missing or duplicate scene footnotes before rich export; choose Markdown only to preserve source"
    );
    ensure!(
        analysis.unused_definitions.is_empty(),
        "unreferenced footnote definitions cannot become page footnotes; cite or remove them, or choose Markdown only"
    );
    ensure!(
        analysis
            .definitions
            .values()
            .all(|d| d.content.len() <= 64 * 1024),
        "footnote definition exceeds 64 KiB; choose Markdown only"
    );
    let mut definitions: HashMap<String, Vec<Event<'_>>> = HashMap::new();
    let mut body = Vec::new();
    let mut capture: Option<(String, Vec<Event<'_>>)> = None;
    // Recognize tables so the unsupported-structure branch refuses them
    // rather than emitting pipe-delimited text as a successful layout.
    for event in Parser::new_ext(&public, Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::FootnoteDefinition(label)) => {
                ensure!(
                    capture.is_none(),
                    "nested footnote definition is not supported"
                );
                capture = Some((crate::footnotes::normalize(&label), Vec::new()));
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                let (key, events) = capture
                    .take()
                    .ok_or_else(|| anyhow::anyhow!("footnote definition unavailable"))?;
                definitions.insert(key, events);
            }
            event => {
                if let Some((_, events)) = &mut capture {
                    events.push(event);
                } else {
                    body.push(event);
                }
            }
        }
    }
    Ok(Some(render(&body, &definitions)?))
}
