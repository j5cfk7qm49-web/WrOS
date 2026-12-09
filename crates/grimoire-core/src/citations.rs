//! Source ranges and the project citation marker grammar.

use crate::sources::valid_key;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

pub mod mla;

/// Maximum UTF-8 byte length of a decoded `%%wros-locator v1 ...%%` label or range.
pub const MAX_LOCATOR_BYTES: usize = 64;

/// Typed citation locator attached either from the marker itself (`p. 42`) or from an
/// immediately adjacent `%%wros-locator v1 ...%%` private manuscript note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CiteLocator {
    Page(String),
    Chapter(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cite<'a> {
    pub key: &'a str,
    pub page: Option<&'a str>,
    pub locator: Option<CiteLocator>,
    pub suppress_author: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker<'a> {
    pub range: Range<usize>,
    pub items: Result<Vec<Cite<'a>>, &'static str>,
}

/// Return markers in original source order. Escaped brackets and ranges
/// owned by links, images, HTML and code are skipped.
pub fn markers(text: &str) -> Vec<Marker<'_>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut excluded = 0usize;
    for (event, range) in Parser::new_ext(text, Options::ENABLE_FOOTNOTES).into_offset_iter() {
        match event {
            Event::Start(
                Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock,
            ) => {
                excluded += 1;
            }
            Event::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock | TagEnd::HtmlBlock) => {
                excluded -= 1;
            }
            Event::Text(_) if excluded == 0 => {
                if let Some(previous) = ranges.last_mut().filter(|prev| prev.end == range.start) {
                    previous.end = range.end;
                } else {
                    ranges.push(range);
                }
            }
            _ => (),
        }
    }
    let mut found = Vec::new();
    for range in ranges {
        let mut search = range.start;
        while let Some(pos) = text[search..range.end].find('[') {
            let start = search + pos;
            search = start + 1;
            let remaining = &text[search..range.end];
            if !(remaining.starts_with('@') || remaining.starts_with("-@")) || escaped(text, start)
            {
                continue;
            }
            let end = remaining
                .find([']', '\n', '['])
                .map_or(range.end, |offset| search + offset);
            let closed = text.as_bytes().get(end) == Some(&b']') && end < range.end;
            let items = if closed {
                parse(&text[search..end])
            } else {
                Err("Close the citation with ]")
            };
            search = end + usize::from(closed);
            found.push(Marker {
                range: start..search,
                items,
            });
        }
    }
    found
}

fn escaped(text: &str, index: usize) -> bool {
    text[..index]
        .bytes()
        .rev()
        .take_while(|&b| b == b'\\')
        .count()
        % 2
        == 1
}

fn parse(source: &str) -> Result<Vec<Cite<'_>>, &'static str> {
    source
        .split(';')
        .map(|item| {
            let item = item.trim();
            let (item, suppress_author) = item
                .strip_prefix('-')
                .map_or((item, false), |rest| (rest, true));
            let item = item
                .strip_prefix('@')
                .ok_or("Start each citation with @ or -@")?;
            let (key, page) = match item.split_once(',') {
                Some((key, locator)) => {
                    let locator = locator.trim();
                    let page = locator
                        .strip_prefix("p.")
                        .or_else(|| locator.strip_prefix("pp."))
                        .ok_or("Use p. or pp. before a page locator")?
                        .trim();
                    if !valid_page(page) {
                        return Err("Enter a page, a range or a list of pages");
                    }
                    (key.trim(), Some(page))
                }
                None => (item, None),
            };
            if !valid_key(key) {
                return Err("Use a project source key after @");
            }
            Ok(Cite {
                key,
                page,
                locator: None,
                suppress_author,
            })
        })
        .collect()
}

/// A page (194), a range (12–14), or a list of them for pages that aren't consecutive (54, 56),
/// as MLA 9 writes them.
pub fn valid_page(page: &str) -> bool {
    !page.is_empty()
        && page.len() <= 64
        && page.split(',').all(|item| {
            let item = item.trim();
            !item.is_empty()
                && item.split(['-', '–', '—']).all(|part| {
                    let part = part.trim();
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric())
                })
        })
}

/// Result of scanning a manuscript body for `%%wros-locator v1 ...%%` notes before
/// ordinary note stripping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedCitations {
    /// Text with all private `%% ... %%` notes stripped (matching `notes::strip_notes`).
    pub public_text: String,
    /// Each locator with the end of its citation in `public_text`.
    attached_locators: Vec<(usize, CiteLocator)>,
}

impl PreparedCitations {
    /// Extract valid `%%wros-locator v1 ...%%` notes attached to immediately preceding
    /// single locator-free citation markers in citation-eligible prose, then strip all
    /// private notes via `crate::notes::strip_notes`.
    pub fn from_raw(raw: &str) -> Self {
        let note_ranges = crate::notes::note_ranges(raw);
        let eligible = eligible_text_ranges(raw);
        let raw_markers = markers(raw);
        let mut attached_locators: Vec<(usize, Range<usize>, CiteLocator)> = Vec::new();

        for marker in raw_markers {
            // Skip markers inside any private note (they disappear during strip_notes).
            if note_ranges
                .iter()
                .any(|&(a, z)| marker.range.start < z && a < marker.range.end)
            {
                continue;
            }
            let mut attached: Option<CiteLocator> = None;
            if let Ok(items) = &marker.items
                && items.len() == 1
                && items[0].page.is_none()
                && items[0].locator.is_none()
                && let Some(&(ns, ne)) = note_ranges.iter().find(|&&(ns, _)| ns == marker.range.end)
                && ne >= ns + 4
                && raw[ns..ne].starts_with("%%")
                && raw[ns..ne].ends_with("%%")
                && range_within_eligible(&eligible, ns, ne)
            {
                attached = parse_wros_locator_note(&raw[ns + 2..ne - 2]);
            }
            if let Some(locator) = attached {
                // Where this citation ends once the private notes are gone.
                let public_end = crate::notes::strip_notes(&raw[..marker.range.end]).len();
                attached_locators.push((public_end, marker.range.clone(), locator));
            }
        }

        let public_text = crate::notes::strip_notes(raw).into_owned();
        // Keep a locator only when the same citation text ends there afterwards.
        let attached_locators = attached_locators
            .into_iter()
            .filter(|(end, range, _)| {
                let len = range.end - range.start;
                *end >= len && public_text.get(end - len..*end) == raw.get(range.clone())
            })
            .map(|(end, _, locator)| (end, locator))
            .collect();
        Self {
            public_text,
            attached_locators,
        }
    }

    /// Return citation markers over `self.public_text` with any validated `wros-locator`
    /// notes attached as typed `CiteLocator` values.
    pub fn markers(&self) -> Vec<Marker<'_>> {
        let mut out = markers(&self.public_text);
        for marker in &mut out {
            let loc = self
                .attached_locators
                .iter()
                .find(|(end, _)| *end == marker.range.end)
                .map(|(_, locator)| locator);
            if let (Ok(items), Some(locator)) = (&mut marker.items, loc)
                && items.len() == 1
                && items[0].page.is_none()
            {
                items[0].locator = Some(locator.clone());
            }
        }
        out
    }
}

fn eligible_text_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut excluded = 0usize;
    for (event, range) in Parser::new_ext(text, Options::ENABLE_FOOTNOTES).into_offset_iter() {
        match event {
            Event::Start(
                Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock,
            ) => {
                excluded += 1;
            }
            Event::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock | TagEnd::HtmlBlock) => {
                excluded -= 1;
            }
            Event::Text(_) if excluded == 0 => {
                // Emphasis marks split prose into several text events; they do
                // not make it code, a link or HTML, so bridge the gap.
                if let Some(previous) = ranges.last_mut().filter(|prev| {
                    prev.end == range.start
                        || (prev.end < range.start
                            && text[prev.end..range.start]
                                .chars()
                                .all(|c| matches!(c, '*' | '_' | '~')))
                }) {
                    previous.end = range.end;
                } else {
                    ranges.push(range);
                }
            }
            _ => (),
        }
    }
    ranges
}

fn range_within_eligible(eligible: &[Range<usize>], start: usize, end: usize) -> bool {
    eligible.iter().any(|r| r.start <= start && end <= r.end)
}

/// Parse the inner body of a `%% ... %%` note according to the exact `wros-locator v1`
/// grammar:
/// - `wros-locator v1 ch. <token-or-json-string>`
/// - `wros-locator v1 page "<json-string>"`
///
/// Rejects wrong versions, unquoted page labels, raw `%` inside the note (must be
/// `\u0025`), empty labels, and decoded labels exceeding [`MAX_LOCATOR_BYTES`] (64 UTF-8 bytes).
pub fn parse_wros_locator_note(inner: &str) -> Option<CiteLocator> {
    if inner.contains('%') {
        return None;
    }
    let rest = inner.strip_prefix("wros-locator v1 ")?;
    if let Some(ch_raw) = rest.strip_prefix("ch. ") {
        let decoded = if ch_raw.starts_with('"') {
            parse_json_locator_string(ch_raw)?
        } else if valid_chapter_token(ch_raw) {
            ch_raw.to_owned()
        } else {
            return None;
        };
        if !valid_locator_label(&decoded) {
            return None;
        }
        return Some(CiteLocator::Chapter(decoded));
    }
    if let Some(page_raw) = rest.strip_prefix("page ") {
        let decoded = parse_json_locator_string(page_raw)?;
        if !valid_locator_label(&decoded) {
            return None;
        }
        return Some(CiteLocator::Page(decoded));
    }
    None
}

fn parse_json_locator_string(raw: &str) -> Option<String> {
    if !(raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2) {
        return None;
    }
    serde_json::from_str::<String>(raw).ok()
}

fn valid_chapter_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_LOCATOR_BYTES
        && token.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(crate) fn valid_locator_label(label: &str) -> bool {
    !label.trim().is_empty()
        && label.len() <= MAX_LOCATOR_BYTES
        && !label.chars().any(char::is_control)
}

fn encode_json_locator_string(label: &str) -> Result<String, &'static str> {
    if !valid_locator_label(label) {
        return Err("Enter a locator label of at most 64 UTF-8 bytes with no control characters");
    }
    let json = serde_json::to_string(label).map_err(|_| "Could not encode locator label")?;
    // Keep the note in citation-eligible prose even when a printed label
    // contains code ticks, an HTML tag, a link or a literal note fence.
    let mut encoded = String::with_capacity(json.len());
    for c in json.chars() {
        encoded.push_str(match c {
            '%' => r"\u0025",
            '&' => r"\u0026",
            '*' => r"\u002A",
            '<' => r"\u003C",
            '>' => r"\u003E",
            '[' => r"\u005B",
            ']' => r"\u005D",
            '_' => r"\u005F",
            '`' => r"\u0060",
            '~' => r"\u007E",
            _ => {
                encoded.push(c);
                continue;
            }
        });
    }
    Ok(encoded)
}

/// Format an rc35-compatible citation marker (with an adjacent `%%wros-locator v1 ...%%`
/// note only for chapter locators or literal printed page labels outside `valid_page`).
pub fn format_citation_with_locator(
    key: &str,
    suppress_author: bool,
    locator: Option<&CiteLocator>,
) -> Result<String, &'static str> {
    if !valid_key(key) {
        return Err("Use a project source key after @");
    }
    let prefix = if suppress_author { "-@" } else { "@" };
    match locator {
        None => Ok(format!("[{prefix}{key}]")),
        Some(CiteLocator::Page(label)) => {
            let trimmed = label.trim();
            if valid_page(trimmed) {
                let kind = if trimmed.contains([',', '-', '–', '—']) {
                    "pp."
                } else {
                    "p."
                };
                Ok(format!("[{prefix}{key}, {kind} {trimmed}]"))
            } else {
                let quoted = encode_json_locator_string(trimmed)?;
                Ok(format!("[{prefix}{key}]%%wros-locator v1 page {quoted}%%"))
            }
        }
        Some(CiteLocator::Chapter(num)) => {
            let trimmed = num.trim();
            if valid_chapter_token(trimmed) {
                Ok(format!("[{prefix}{key}]%%wros-locator v1 ch. {trimmed}%%"))
            } else {
                let quoted = encode_json_locator_string(trimmed)?;
                Ok(format!("[{prefix}{key}]%%wros-locator v1 ch. {quoted}%%"))
            }
        }
    }
}

/// Encode literal percent signs in `%%` note delimiters as Markdown character references
/// (`&#37;`) so quoted text survives private note stripping and exports as written.
pub fn escape_quote_percent_delimiters(text: &str) -> String {
    if !text.contains("%%") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 8);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'%' {
                i += 1;
            }
            let run = i - start;
            if run >= 2 {
                for _ in 0..run {
                    out.push_str("&#37;");
                }
            } else {
                out.push('%');
            }
        } else if let Some(ch) = text[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locator_label_with_markdown_delimiters_is_kept() {
        let prepared =
            PreparedCitations::from_raw(r#"A [@a]%%wros-locator v1 ch. "Part *One*"%% here."#);
        let markers = prepared.markers();
        let items = markers[0].items.as_ref().unwrap();
        assert_eq!(
            items[0].locator,
            Some(CiteLocator::Chapter("Part *One*".into()))
        );
        let in_code = PreparedCitations::from_raw("`[@a]%%wros-locator v1 ch. \"Part *One*\"%%`");
        assert!(in_code.markers().is_empty());
    }

    #[test]
    fn a_locator_stays_with_its_own_citation_when_an_earlier_one_holds_a_private_note() {
        let prepared = PreparedCitations::from_raw("[@%%private%%a] [@b]%%wros-locator v1 ch. 3%%");
        let markers = prepared.markers();
        assert_eq!(markers.len(), 2);
        assert_eq!(markers[0].items.as_ref().unwrap()[0].locator, None);
        assert_eq!(
            markers[1].items.as_ref().unwrap()[0].locator,
            Some(CiteLocator::Chapter("3".into()))
        );
    }

    #[test]
    fn pages_can_be_a_list_of_pages_and_ranges() {
        for good in [
            "194",
            "12–14",
            "54, 56",
            "54,56",
            "12–14, 20",
            "xii, 3",
            "1-2, 4-5, 9",
        ] {
            assert!(valid_page(good), "{good}");
        }
        for bad in [
            "",
            "54,",
            ",56",
            "54,,56",
            "54; 56",
            "54, 56–",
            "54 56",
            "p. 54",
        ] {
            assert!(!valid_page(bad), "{bad}");
        }
        let marks = markers("Café [@freud, pp. 54, 56] and [@freud, p. 12].");
        assert_eq!(marks[0].items.as_ref().unwrap()[0].page, Some("54, 56"));
        assert_eq!(marks[1].items.as_ref().unwrap()[0].page, Some("12"));
    }

    #[test]
    fn recognizes_clusters_and_keeps_original_source_ranges() {
        let source = "Café [@one, pp. 12–14; -@two, p. 5].";
        let marks = markers(source);
        assert_eq!(marks.len(), 1);
        assert_eq!(
            &source[marks[0].range.clone()],
            "[@one, pp. 12–14; -@two, p. 5]"
        );
        assert_eq!(marks[0].items.as_ref().unwrap()[0].page, Some("12–14"));
        assert!(marks[0].items.as_ref().unwrap()[1].suppress_author);
    }

    #[test]
    fn respects_markdown_context_and_reports_broken_syntax() {
        let source = r#"name@somewhere.example [@label](/url) ![@picture](/image)
\[@escaped] `[@code]`

~~~md
[@fence]
~~~

[@bad, time 1] and [@ok] and [-@missing
"#;
        let marks = markers(source);
        assert_eq!(marks.len(), 3, "{marks:?}");
        assert!(marks[0].items.is_err());
        assert_eq!(marks[1].items.as_ref().unwrap()[0].key, "ok");
        assert!(marks[2].items.is_err());
    }

    #[test]
    fn literal_page_labels_round_trip_even_with_markdown_punctuation() {
        let label = CiteLocator::Page("α [Note] `v` <a> 50%".into());
        let marker = format_citation_with_locator("rao2023", true, Some(&label)).unwrap();
        let prepared = PreparedCitations::from_raw(&format!("Rao writes {marker}."));
        let markers = prepared.markers();
        let citation = &markers[0].items.as_ref().unwrap()[0];
        assert_eq!(citation.locator.as_ref(), Some(&label));
        assert!(citation.suppress_author);
        assert!(
            format_citation_with_locator("rao2023", false, Some(&CiteLocator::Page("1\n2".into())))
                .is_err()
        );
        assert_eq!(
            parse_wros_locator_note(r#"wros-locator v1 page "1\n2""#),
            None
        );
    }

    #[test]
    fn wros_locator_note_grammar_valid_and_invalid_forms() {
        // Valid forms: Arabic chapter, Roman chapter, JSON-quoted literal page, percent via \u0025, 64-byte label.
        assert_eq!(
            parse_wros_locator_note("wros-locator v1 ch. 3"),
            Some(CiteLocator::Chapter("3".into()))
        );
        assert_eq!(
            parse_wros_locator_note("wros-locator v1 ch. IV"),
            Some(CiteLocator::Chapter("IV".into()))
        );
        assert_eq!(
            parse_wros_locator_note(r#"wros-locator v1 page "α′""#),
            Some(CiteLocator::Page("α′".into()))
        );
        assert_eq!(
            parse_wros_locator_note(r#"wros-locator v1 page "50\u0025 mark""#),
            Some(CiteLocator::Page("50% mark".into()))
        );
        let exact_64 = "a".repeat(64);
        assert_eq!(
            parse_wros_locator_note(&format!(r#"wros-locator v1 page "{exact_64}""#)),
            Some(CiteLocator::Page(exact_64))
        );

        // Invalid forms: wrong version, unquoted page label, 65-byte label, raw %, empty label.
        assert_eq!(parse_wros_locator_note("wros-locator v2 ch. 3"), None);
        assert_eq!(parse_wros_locator_note("wros-locator ch. 3"), None);
        assert_eq!(parse_wros_locator_note("wros-locator v1 page 42"), None);
        assert_eq!(parse_wros_locator_note("wros-locator v1 page α′"), None);
        let over_65 = "a".repeat(65);
        assert_eq!(
            parse_wros_locator_note(&format!(r#"wros-locator v1 page "{over_65}""#)),
            None
        );
        assert_eq!(
            parse_wros_locator_note(r#"wros-locator v1 page "50%""#),
            None
        );
        assert_eq!(parse_wros_locator_note(r#"wros-locator v1 page """#), None);
        assert_eq!(parse_wros_locator_note("ordinary writer note"), None);
    }

    #[test]
    fn prepared_citations_enforces_adjacency_single_marker_and_code_exclusion() {
        // Attached: immediately adjacent to one locator-free marker.
        let p = PreparedCitations::from_raw(
            r#"A [@rao2023]%%wros-locator v1 ch. 3%% and B [@rao2023]%%wros-locator v1 page "α′"%%."#,
        );
        let m = p.markers();
        assert_eq!(m.len(), 2);
        assert_eq!(
            m[0].items.as_ref().unwrap()[0].locator,
            Some(CiteLocator::Chapter("3".into()))
        );
        assert_eq!(
            m[1].items.as_ref().unwrap()[0].locator,
            Some(CiteLocator::Page("α′".into()))
        );

        // Not adjacent (space between ] and %%) -> ignored.
        let spaced = PreparedCitations::from_raw("A [@rao2023] %%wros-locator v1 ch. 3%%.");
        let ms = spaced.markers();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].items.as_ref().unwrap()[0].locator, None);

        // Two markers in one cluster -> ignored.
        let two = PreparedCitations::from_raw("A [@rao2023; @baron]%%wros-locator v1 ch. 3%%.");
        let mt = two.markers();
        assert_eq!(mt.len(), 1);
        assert_eq!(mt[0].items.as_ref().unwrap()[0].locator, None);
        assert_eq!(mt[0].items.as_ref().unwrap()[1].locator, None);

        // Marker already has a page locator -> ignored.
        let existing = PreparedCitations::from_raw("A [@rao2023, p. 12]%%wros-locator v1 ch. 3%%.");
        let me = existing.markers();
        assert_eq!(me[0].items.as_ref().unwrap()[0].page, Some("12"));
        assert_eq!(me[0].items.as_ref().unwrap()[0].locator, None);

        // Inside an inline code span -> ignored completely.
        let in_code = PreparedCitations::from_raw("`[@rao2023]%%wros-locator v1 ch. 3%%`");
        assert!(in_code.markers().is_empty());

        // Formatting helpers: ordinary pages produce no note; chapter and literal page use note.
        assert_eq!(
            format_citation_with_locator("rao2023", false, Some(&CiteLocator::Page("42".into())))
                .unwrap(),
            "[@rao2023, p. 42]"
        );
        assert_eq!(
            format_citation_with_locator("rao2023", false, Some(&CiteLocator::Chapter("3".into())))
                .unwrap(),
            "[@rao2023]%%wros-locator v1 ch. 3%%"
        );
        assert_eq!(
            format_citation_with_locator(
                "rao2023",
                false,
                Some(&CiteLocator::Page("50% α′".into()))
            )
            .unwrap(),
            r#"[@rao2023]%%wros-locator v1 page "50\u0025 α′"%%"#
        );

        // Literal %% in quote text is encoded so note stripping preserves it.
        let escaped = escape_quote_percent_delimiters("Rate rose 100%% today and 5% later.");
        assert_eq!(escaped, "Rate rose 100&#37;&#37; today and 5% later.");
        assert_eq!(crate::notes::strip_notes(&escaped), escaped);
    }
}
