//! Width-independent positions and text search for the EPUB reading desk.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use super::{Block, BlockKind, ChapterStream, LogicalPosition};

pub const MAX_QUERY_GRAPHEMES: usize = 128;
pub const MAX_HITS: usize = 200;
pub const UNRESOLVED_PLACE_NOTICE: &str =
    "Could not find that place. Open Contents or move to the passage again.";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Place {
    pub href: String,
    version: u32,
    block: usize,
    grapheme: usize,
    element: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cfi: Option<String>,
    before: String,
    excerpt: String,
    after: String,
}

impl Place {
    pub fn capture(chapter: &ChapterStream, position: &LogicalPosition) -> Option<Self> {
        if chapter.blocks.is_empty() && position.block_index == 0 {
            // A fixed page with no readable text still has a start to return to.
            return Some(Self {
                href: chapter.path.clone(),
                version: chapter.version,
                block: 0,
                grapheme: 0,
                element: Vec::new(),
                cfi: None,
                before: String::new(),
                excerpt: String::new(),
                after: String::new(),
            });
        }
        let block = chapter.blocks.get(position.block_index)?;
        let text = match &block.kind {
            BlockKind::Figure(fig) if position.anchor == block.anchor => {
                figure_description(fig).unwrap_or_else(|| block_text(block))
            }
            _ => block_text(block),
        };
        let byte = position.byte_offset.min(text.len());
        let grapheme = text.get(..byte)?.graphemes(true).count();
        let (before, excerpt, after) = context(&text, byte)?;
        Some(Self {
            href: chapter.path.clone(),
            version: chapter.version,
            block: position.block_index,
            grapheme,
            element: block.anchor.element_path.clone(),
            cfi: cfi(chapter, block, byte),
            before,
            excerpt,
            after,
        })
    }

    pub fn resolve(&self, chapter: &ChapterStream) -> Option<LogicalPosition> {
        if self.href != chapter.path {
            return None;
        }
        if chapter.blocks.is_empty() && self.block == 0 && self.element.is_empty() {
            return Some(LogicalPosition {
                block_index: 0,
                anchor: super::NodeAnchor {
                    element_path: vec![1],
                    id: None,
                    text_step: None,
                },
                byte_offset: 0,
            });
        }
        if self.version == chapter.version
            && let Some(block) = chapter.blocks.get(self.block)
            && block.anchor.element_path == self.element
        {
            let text = block_text(block);
            let byte = text
                .grapheme_indices(true)
                .nth(self.grapheme)
                .map(|(i, _)| i);
            if let Some(byte) =
                byte.or_else(|| (text.is_empty() && self.grapheme == 0).then_some(0))
                && self.agrees(&text, byte)
            {
                return Some(position(block, self.block, byte));
            }
            if let BlockKind::Figure(fig) = &block.kind
                && let Some(desc) = figure_description(fig)
                && let Some((byte, _)) = desc.grapheme_indices(true).nth(self.grapheme)
                && self.agrees(&desc, byte)
            {
                return Some(LogicalPosition {
                    block_index: self.block,
                    anchor: block.anchor.clone(),
                    byte_offset: byte,
                });
            }
        }
        if self.excerpt.is_empty() {
            return None;
        }
        let mut found = None;
        for (index, block) in chapter.blocks.iter().enumerate() {
            let text = block_text(block);
            // Overlapping matches count too: `aba` is ambiguous in `ababa`.
            for (byte, _) in text.grapheme_indices(true) {
                if !text[byte..].starts_with(&self.excerpt) || !self.agrees(&text, byte) {
                    continue;
                }
                if found.is_some() {
                    return None;
                }
                found = Some(position(block, index, byte));
            }
            if let BlockKind::Figure(fig) = &block.kind
                && let Some(desc) = figure_description(fig)
            {
                for (byte, _) in desc.grapheme_indices(true) {
                    if !desc[byte..].starts_with(&self.excerpt) || !self.agrees(&desc, byte) {
                        continue;
                    }
                    if found.is_some() {
                        return None;
                    }
                    found = Some(LogicalPosition {
                        block_index: index,
                        anchor: block.anchor.clone(),
                        byte_offset: byte,
                    });
                }
            }
        }
        found
    }

    pub fn resolve_or_section_start(
        &self,
        chapter: &ChapterStream,
    ) -> (LogicalPosition, Option<&'static str>) {
        if let Some(found) = self.resolve(chapter) {
            return (found, None);
        }
        let start = chapter.blocks.first().map_or_else(
            || LogicalPosition {
                block_index: 0,
                anchor: super::NodeAnchor {
                    element_path: vec![1],
                    id: None,
                    text_step: None,
                },
                byte_offset: 0,
            },
            |block| position(block, 0, 0),
        );
        (start, Some(UNRESOLVED_PLACE_NOTICE))
    }

    pub fn excerpt(&self) -> &str {
        &self.excerpt
    }

    fn agrees(&self, text: &str, byte: usize) -> bool {
        text.get(..byte)
            .is_some_and(|prefix| prefix.ends_with(&self.before))
            && text.get(byte..).is_some_and(|tail| {
                tail.strip_prefix(&self.excerpt)
                    .is_some_and(|rest| rest.starts_with(&self.after))
            })
    }
}

fn context(text: &str, byte: usize) -> Option<(String, String, String)> {
    fn within<'a>(
        clusters: impl Iterator<Item = &'a str>,
        count: usize,
        mut bytes: usize,
    ) -> impl Iterator<Item = &'a str> {
        clusters.take(count).take_while(move |cluster| {
            if let Some(left) = bytes.checked_sub(cluster.len()) {
                bytes = left;
                true
            } else {
                false
            }
        })
    }
    let before: Vec<_> = within(text.get(..byte)?.graphemes(true).rev(), 12, 256).collect();
    let before = before.into_iter().rev().collect::<String>();
    let tail = text.get(byte..)?;
    let excerpt: String = within(tail.graphemes(true), 24, 512).collect();
    let after = within(
        tail[excerpt.len()..].graphemes(true),
        12,
        768 - excerpt.len(),
    )
    .collect();
    Some((before, excerpt, after))
}

pub fn is_figure_description(block: &Block, anchor: &super::NodeAnchor) -> bool {
    matches!(block.kind, BlockKind::Figure(_)) && *anchor == block.anchor
}

pub fn description_position(
    block: &Block,
    block_index: usize,
    byte_offset: usize,
) -> LogicalPosition {
    LogicalPosition {
        block_index,
        anchor: block.anchor.clone(),
        byte_offset,
    }
}

pub fn position(block: &Block, block_index: usize, byte_offset: usize) -> LogicalPosition {
    let anchor = match &block.kind {
        BlockKind::Figure(fig) => {
            let mut offset = byte_offset;
            fig.caption
                .iter()
                .find(|run| {
                    if offset < run.text.len() {
                        true
                    } else {
                        offset -= run.text.len();
                        false
                    }
                })
                .or_else(|| fig.caption.first())
                .map_or_else(|| block.anchor.clone(), |run| run.anchor.clone())
        }
        _ => block.anchor.clone(),
    };
    LogicalPosition {
        block_index,
        anchor,
        byte_offset,
    }
}

fn cfi(chapter: &ChapterStream, block: &Block, byte: usize) -> Option<String> {
    let (spine, item) = chapter.package_steps?;
    let mut path = format!("epubcfi(/{spine}/{item}!");
    let mut append_element = |steps: &[u32]| {
        for step in steps.iter().skip(1) {
            let _ = write!(path, "/{}", 2 * step);
        }
    };
    match &block.kind {
        BlockKind::Figure(_) => append_element(&block.anchor.element_path),
        BlockKind::Heading { runs, .. }
        | BlockKind::Paragraph { runs }
        | BlockKind::ListItem { runs, .. }
        | BlockKind::BlockQuote { runs, .. } => {
            let mut offset = byte;
            let run = runs.iter().find(|run| {
                if offset < run.text.len() {
                    true
                } else {
                    offset -= run.text.len();
                    false
                }
            })?;
            let (step, bytes) = chapter
                .text_steps
                .get(&run.anchor.element_path)
                .copied()
                .flatten()?;
            if bytes != run.text.len() {
                return None;
            }
            let units = run.text.get(..offset)?.encode_utf16().count();
            append_element(&run.anchor.element_path);
            let _ = write!(path, "/{step}:{units}");
        }
        _ => return None,
    }
    path.push(')');
    Some(path)
}

pub fn block_text(block: &Block) -> String {
    match &block.kind {
        BlockKind::Heading { runs, .. }
        | BlockKind::Paragraph { runs }
        | BlockKind::ListItem { runs, .. }
        | BlockKind::BlockQuote { runs, .. } => runs.iter().map(|run| run.text.as_str()).collect(),
        BlockKind::Preformatted { lines } => {
            let mut text = String::new();
            for (index, line) in lines.iter().enumerate() {
                if index != 0 {
                    text.push('\n');
                }
                for run in &line.runs {
                    text.push_str(&run.text);
                }
            }
            text
        }
        BlockKind::Table(table) => {
            let mut text = String::new();
            if let Some(caption) = &table.caption {
                text.push_str(caption);
                text.push('\n');
            }
            for field in table.rows.iter().flat_map(|row| &row.fields) {
                if let Some(header) = &field.header {
                    text.push_str(header);
                    text.push_str(": ");
                }
                text.push_str(&field.value);
                text.push('\n');
            }
            text
        }
        BlockKind::Figure(figure) => figure.caption.iter().map(|run| run.text.as_str()).collect(),
    }
}

pub fn heading(chapter: &ChapterStream) -> Option<String> {
    chapter.blocks.iter().find_map(|block| {
        matches!(block.kind, BlockKind::Heading { .. })
            .then(|| short_label(&block_text(block), 100))
            .filter(|title| !title.is_empty())
    })
}

pub fn short_label(text: &str, limit: usize) -> String {
    let mut label = String::new();
    for cluster in text.trim().graphemes(true).take(limit) {
        if label.len() + cluster.len() > 1024 {
            break;
        }
        if cluster.chars().all(char::is_whitespace) {
            label.push(' ');
        } else {
            label.push_str(cluster);
        }
    }
    label
}

pub fn figure_description(fig: &super::FigureBlock) -> Option<String> {
    let has_caption = fig.caption.iter().any(|run| !run.text.is_empty());
    if !has_caption
        || fig.alt.as_deref().is_some_and(|alt| {
            !alt.bytes()
                .eq(fig.caption.iter().flat_map(|run| run.text.bytes()))
        })
    {
        Some(match fig.alt.as_deref() {
            Some(alt) => format!("[Image: {alt}]"),
            None => "[Image]".into(),
        })
    } else {
        None
    }
}

pub fn valid_label(text: &str, limit: usize) -> bool {
    text.len() <= 1024 && text.graphemes(true).take(limit + 1).count() <= limit
}

fn trim_graphemes(text: &str) -> (usize, &str) {
    let mut start = None;
    let mut end = 0;
    for (idx, cluster) in text.grapheme_indices(true) {
        if !cluster.chars().all(char::is_whitespace) {
            if start.is_none() {
                start = Some(idx);
            }
            end = idx + cluster.len();
        }
    }
    match start {
        Some(s) => (s, &text[s..end]),
        None => (0, ""),
    }
}

pub fn query(text: &str) -> String {
    let mut result = String::new();
    let (_, trimmed) = trim_graphemes(text);
    fold(trimmed, |_, cluster| result.push_str(cluster));
    result
}

#[derive(Clone)]
pub struct Hit {
    pub block: usize,
    pub range: Range<usize>,
    pub excerpt: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ScanEnd {
    Complete,
    Interrupted,
    MoreMatches,
}

fn kmp_prefix_table(pat: &[u8]) -> Vec<usize> {
    let mut pi = vec![0usize; pat.len()];
    let mut k = 0usize;
    for i in 1..pat.len() {
        while k > 0 && pat[k] != pat[i] {
            k = pi[k - 1];
        }
        if pat[k] == pat[i] {
            k += 1;
        }
        pi[i] = k;
    }
    pi
}

/// Scan one block at a time in a single streaming KMP pass over folded
/// graphemes, keeping only the source offsets a match ending at the current
/// grapheme could still reach.
pub fn scan(
    chapter: &ChapterStream,
    needle: &str,
    remaining: usize,
    mut keep_going: impl FnMut() -> bool,
) -> (Vec<Hit>, ScanEnd) {
    let mut hits = Vec::new();
    if needle.is_empty() {
        return (hits, ScanEnd::Complete);
    }
    let pat = needle.as_bytes();
    let pi = kmp_prefix_table(pat);

    for (index, block) in chapter.blocks.iter().enumerate() {
        if !keep_going() {
            return (hits, ScanEnd::Interrupted);
        }
        let text = block_text(block);
        let (lead, trimmed) = trim_graphemes(&text);
        let mut folded_byte = 0usize;
        let mut starts = VecDeque::new();
        let mut matched = 0usize;
        let mut next_allowed_start = 0usize;
        let mut more = false;
        let mut interrupted = false;
        let mut steps = 0usize;

        fold_while(trimmed, |source, value| {
            steps += 1;
            if steps.is_multiple_of(256) && !keep_going() {
                interrupted = true;
                return false;
            }
            let end = folded_byte + value.len();
            starts.push_back((folded_byte, lead + source.start));
            let oldest = end.saturating_sub(pat.len());
            while starts.front().is_some_and(|&(at, _)| at < oldest) {
                starts.pop_front();
            }

            let bytes = value.as_bytes();
            let mut matched_at_end = false;
            for (offset, &b) in bytes.iter().enumerate() {
                while matched > 0 && pat[matched] != b {
                    matched = pi[matched - 1];
                }
                if pat[matched] == b {
                    matched += 1;
                }
                if matched == pat.len() {
                    if offset + 1 == bytes.len() {
                        matched_at_end = true;
                    }
                    matched = pi[matched - 1];
                }
            }

            if matched_at_end {
                let match_start = end - pat.len();
                if match_start >= next_allowed_start
                    && let Some(&(_, source_start)) =
                        starts.front().filter(|&&(at, _)| at == match_start)
                {
                    if hits.len() == remaining {
                        more = true;
                        return false;
                    }
                    let source_end = lead + source.end;
                    hits.push(Hit {
                        block: index,
                        range: source_start..source_end,
                        excerpt: short_label(&text[source_start..], 80),
                    });
                    next_allowed_start = end;
                }
            }

            folded_byte = end;
            true
        });
        if interrupted {
            return (hits, ScanEnd::Interrupted);
        }
        if more {
            return (hits, ScanEnd::MoreMatches);
        }
    }
    (hits, ScanEnd::Complete)
}

fn fold(text: &str, mut emit: impl FnMut(Range<usize>, &str)) {
    fold_while(text, |range, cluster| {
        emit(range, cluster);
        true
    });
}

fn fold_while(text: &str, mut emit: impl FnMut(Range<usize>, &str) -> bool) {
    let mut space = None;
    let mut folded = String::new();
    let mut normalized = String::new();
    for (start, cluster) in text.grapheme_indices(true) {
        if cluster.chars().all(char::is_whitespace) {
            space = Some(space.unwrap_or(start));
            continue;
        }
        if let Some(first) = space.take()
            && !emit(first..start, " ")
        {
            return;
        }
        normalized.clear();
        if cluster.is_ascii() {
            normalized.extend(
                cluster
                    .bytes()
                    .map(|byte| char::from(byte.to_ascii_lowercase())),
            );
        } else {
            folded.clear();
            for ch in cluster.nfc() {
                crate::epub_names::fold_scalar(ch, &mut folded);
            }
            normalized.extend(folded.nfc());
        }
        if !emit(start..start + cluster.len(), &normalized) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::parse_xhtml_chapter;

    #[test]
    fn search_does_not_skip_whole_overlapping_matches_and_folds_sigma() {
        let chapter = parse_xhtml_chapter(
            "chapter.xhtml",
            "<html><body><p>İİi ΟΣ</p><p>İİİi</p></body></html>",
            false,
            &Default::default(),
        )
        .unwrap();
        for (needle, expected, count) in [
            ("i\u{307}i", "İi", 2),
            ("i\u{307}i\u{307}i", "İİi", 2),
            ("ος", "ΟΣ", 1),
        ] {
            let (hits, end) = scan(&chapter, &query(needle), 200, || true);
            assert_eq!(end, ScanEnd::Complete);
            assert_eq!(hits.len(), count);
            for hit in hits {
                let text = block_text(&chapter.blocks[hit.block]);
                assert_eq!(&text[hit.range], expected);
            }
        }
    }

    #[test]
    fn place_caps_context_without_losing_a_grapheme_heavy_position() {
        let emoji = "👨‍👩‍👧‍👦";
        let body = format!("<html><body><p>{}</p></body></html>", emoji.repeat(60));
        let chapter =
            parse_xhtml_chapter("chapter.xhtml", &body, false, &Default::default()).unwrap();
        let pos = position(&chapter.blocks[0], 0, 12 * emoji.len());
        let place = Place::capture(&chapter, &pos).unwrap();
        assert!(place.before.len() + place.excerpt.len() + place.after.len() <= 1024);
        assert!(
            [&place.before, &place.excerpt, &place.after]
                .iter()
                .all(|s| s.len().is_multiple_of(emoji.len()))
        );
        assert_eq!(place.resolve(&chapter), Some(pos));
    }

    #[test]
    fn search_folds_styled_text_and_breaks_with_exact_source_bytes() {
        let chapter = parse_xhtml_chapter(
            "chapter.xhtml",
            "<html><body><p>A <em>CAFÉ</em><br/>tide.</p></body></html>",
            false,
            &Default::default(),
        )
        .unwrap();
        let (hits, end) = scan(&chapter, &query("cafe\u{301}  tide"), 200, || true);
        assert_eq!(end, ScanEnd::Complete);
        let text = block_text(&chapter.blocks[0]);
        assert_eq!(&text[hits[0].range.clone()], "CAFÉ\ntide");
        assert!(
            scan(&chapter, &query("cafe tide"), 200, || true)
                .0
                .is_empty()
        );
        let (hits, end) = scan(&chapter, &query("café tide"), 200, || false);
        assert!(hits.is_empty());
        assert_eq!(end, ScanEnd::Interrupted);
    }

    #[test]
    fn place_recovers_only_one_match_with_context() {
        let chapter = |body: &str| {
            parse_xhtml_chapter(
                "chapter.xhtml",
                &format!("<html><body>{body}</body></html>"),
                false,
                &Default::default(),
            )
            .unwrap()
        };
        let original = chapter("<p>The moon over the estuary</p>");
        let saved = Place::capture(&original, &position(&original.blocks[0], 0, 4)).unwrap();
        let mut moved = chapter("<p>New preface</p><p>The moon over the estuary</p>");
        moved.version += 1;
        assert_eq!(saved.resolve(&moved).unwrap().block_index, 1);
        let mut duplicate =
            chapter("<p>The moon over the estuary</p><p>The moon over the estuary</p>");
        duplicate.version += 1;
        assert!(saved.resolve(&duplicate).is_none());
    }

    #[test]
    fn place_rejects_an_ambiguous_excerpt_even_when_its_matches_overlap() {
        let chapter = |body: &str| {
            parse_xhtml_chapter(
                "chapter.xhtml",
                &format!("<html><body>{body}</body></html>"),
                false,
                &Default::default(),
            )
            .unwrap()
        };
        let original = chapter("<p>aba</p>");
        let saved = Place::capture(&original, &position(&original.blocks[0], 0, 0)).unwrap();
        let mut overlapping = chapter("<p>ababa</p>");
        overlapping.version += 1;
        assert!(saved.resolve(&overlapping).is_none());
        let mut single = chapter("<p>xxaba</p>");
        single.version += 1;
        assert_eq!(saved.resolve(&single).unwrap().byte_offset, 2);
    }

    #[test]
    fn search_hits_only_whole_folded_letters() {
        let chapter = parse_xhtml_chapter(
            "chapter.xhtml",
            "<html><body><p>\u{130}</p><p>I</p></body></html>",
            false,
            &Default::default(),
        )
        .unwrap();
        let (hits, _) = scan(&chapter, &query("i"), 200, || true);
        assert_eq!(hits.iter().map(|hit| hit.block).collect::<Vec<_>>(), [1]);
        let (hits, _) = scan(&chapter, &query("\u{130}"), 200, || true);
        assert_eq!(hits.iter().map(|hit| hit.block).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn a_page_without_readable_text_can_still_hold_a_place() {
        let chapter = parse_xhtml_chapter(
            "page.xhtml",
            "<html><body></body></html>",
            false,
            &Default::default(),
        )
        .unwrap();
        assert!(chapter.blocks.is_empty());
        let top = LogicalPosition {
            block_index: 0,
            anchor: super::super::NodeAnchor {
                element_path: vec![1],
                id: None,
                text_step: None,
            },
            byte_offset: 0,
        };
        let saved = Place::capture(&chapter, &top).unwrap();
        assert_eq!(saved.resolve(&chapter), Some(top));
    }

    #[test]
    fn plain_text_cfi_uses_source_steps_and_utf16_offsets() {
        let fixture = "<html><head/><body><p><strong>𐐀tide</strong></p></body></html>";
        let mut chapter =
            parse_xhtml_chapter("chapter.xhtml", fixture, false, &Default::default()).unwrap();
        chapter.package_steps = Some((8, 4));
        let place = Place::capture(&chapter, &position(&chapter.blocks[0], 0, "𐐀".len())).unwrap();
        assert_eq!(place.cfi.as_deref(), Some("epubcfi(/8/4!/4/2/2/1:2)"));
    }

    #[test]
    fn search_caps_hits_and_reports_an_extra_match() {
        let fixture = format!(
            "<html><body><p>{}tide</p></body></html>",
            "tide ".repeat(MAX_HITS)
        );
        let chapter =
            parse_xhtml_chapter("chapter.xhtml", &fixture, false, &Default::default()).unwrap();
        let (hits, end) = scan(&chapter, &query("Tide"), MAX_HITS, || true);
        assert_eq!(hits.len(), MAX_HITS);
        assert_eq!(end, ScanEnd::MoreMatches);
        assert_eq!(hits.last().unwrap().range, 995..999);
    }

    #[test]
    fn moved_place_recovers_only_with_unique_context_and_unresolved_falls_back_to_section_start() {
        let chapter = |body: &str| {
            parse_xhtml_chapter(
                "chapter.xhtml",
                &format!("<html><body>{body}</body></html>"),
                false,
                &Default::default(),
            )
            .unwrap()
        };
        let original = chapter("<p>North pier. The tide turned at dusk. Lanterns lit.</p>");
        let start_byte = "North pier. ".len();
        let saved =
            Place::capture(&original, &position(&original.blocks[0], 0, start_byte)).unwrap();

        // Excerpt appears twice, but surrounding context makes the second occurrence unique.
        let mut unique_context = chapter(
            "<p>South pier. The tide turned at dusk. Fog rolled in.</p>\
             <p>North pier. The tide turned at dusk. Lanterns lit.</p>",
        );
        unique_context.version += 1;
        let (recovered, notice) = saved.resolve_or_section_start(&unique_context);
        assert_eq!(notice, None);
        assert_eq!(recovered.block_index, 1);
        assert_eq!(recovered.byte_offset, start_byte);

        // Both occurrences share the same before/excerpt/after context -> ambiguous, refused.
        let mut ambiguous = chapter(
            "<p>Prelude.</p>\
             <p>North pier. The tide turned at dusk. Lanterns lit.</p>\
             <p>North pier. The tide turned at dusk. Lanterns lit.</p>",
        );
        ambiguous.version += 1;
        assert!(saved.resolve(&ambiguous).is_none());
        let (fallback, notice) = saved.resolve_or_section_start(&ambiguous);
        assert_eq!(fallback.block_index, 0);
        assert_eq!(fallback.byte_offset, 0);
        assert_eq!(
            notice,
            Some("Could not find that place. Open Contents or move to the passage again.")
        );
        let layout = crate::epub::ChapterLayout::layout_chapter(
            &ambiguous,
            crate::epub::LayoutOptions::for_width(80),
        )
        .unwrap();
        assert_eq!(layout.line_for_position(&fallback), Some(0));

        // Unresolvable place on an empty chapter also falls back cleanly with the same notice.
        let empty = chapter("");
        let (empty_fallback, empty_notice) = saved.resolve_or_section_start(&empty);
        assert_eq!(empty_fallback.block_index, 0);
        assert_eq!(empty_fallback.byte_offset, 0);
        assert_eq!(empty_notice, Some(UNRESOLVED_PLACE_NOTICE));
    }

    #[test]
    fn place_inside_a_figure_anchors_on_the_figure_element_not_text() {
        let fixture = r#"<html><head/><body><p>Opening paragraph.</p><figure><img src="map.png" alt="Harbor map"/></figure><figure><img src="pier.png" alt="Pier"/><figcaption>North pier at dusk</figcaption></figure></body></html>"#;
        let mut chapter =
            parse_xhtml_chapter("chapter.xhtml", fixture, false, &Default::default()).unwrap();
        chapter.package_steps = Some((8, 4));
        assert!(matches!(chapter.blocks[1].kind, BlockKind::Figure(_)));
        assert!(matches!(chapter.blocks[2].kind, BlockKind::Figure(_)));

        // Captionless figure: anchored to the figure element, no text step, resolves directly.
        let fig_pos = position(&chapter.blocks[1], 1, 0);
        let fig_place = Place::capture(&chapter, &fig_pos).unwrap();
        assert_eq!(fig_place.element, chapter.blocks[1].anchor.element_path);
        let fig_cfi = fig_place.cfi.as_deref().expect("figure CFI");
        assert!(fig_cfi.starts_with("epubcfi(/8/4!"));
        assert!(
            !fig_cfi.contains(':'),
            "figure CFI must not use a text offset: {fig_cfi}"
        );
        assert_eq!(fig_place.resolve(&chapter), Some(fig_pos));

        // Captioned figure: even at a non-zero byte offset inside the caption, CFI anchors on the figure element.
        let cap_pos = position(&chapter.blocks[2], 2, "North ".len());
        let cap_place = Place::capture(&chapter, &cap_pos).unwrap();
        assert_eq!(cap_place.element, chapter.blocks[2].anchor.element_path);
        let cap_cfi = cap_place.cfi.as_deref().expect("captioned figure CFI");
        assert!(cap_cfi.starts_with("epubcfi(/8/4!"));
        assert!(
            !cap_cfi.contains(':'),
            "figure CFI must anchor on figure element, not text: {cap_cfi}"
        );
        assert_eq!(cap_place.resolve(&chapter), Some(cap_pos));
    }

    #[test]
    fn search_query_128_grapheme_boundary_and_whole_grapheme_hit_ranges() {
        let flag = "\u{1F1FA}\u{1F1F8}"; // 🇺🇸 (2 code points, 8 bytes)
        let zwj = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}"; // 👩‍👩‍👧‍👦 (7 code points, 25 bytes)
        let marks = "x\u{0327}\u{0301}"; // x + cedilla + acute (3 code points even in NFC, 5 bytes)

        // Build exactly 128 multi-code-point graphemes (within the 1024-byte guard).
        let mut q128 = String::new();
        for _ in 0..10 {
            q128.push_str(flag);
        }
        for _ in 0..10 {
            q128.push_str(zwj);
        }
        for _ in 0..108 {
            q128.push_str(marks);
        }
        assert_eq!(q128.graphemes(true).count(), MAX_QUERY_GRAPHEMES);
        assert!(valid_label(&q128, MAX_QUERY_GRAPHEMES));

        let mut q129 = q128.clone();
        q129.push_str(flag);
        assert_eq!(q129.graphemes(true).count(), MAX_QUERY_GRAPHEMES + 1);
        assert!(!valid_label(&q129, MAX_QUERY_GRAPHEMES));

        // Hit range covers whole multi-code-point graphemes and refuses partial grapheme hits.
        let body = format!("<p>A {marks} {flag} {zwj} Z</p><p>B {q128} Y</p>");
        let chapter = parse_xhtml_chapter(
            "chapter.xhtml",
            &format!("<html><body>{body}</body></html>"),
            false,
            &Default::default(),
        )
        .unwrap();

        // Full multi-code-point match (uppercase + reversed combining marks against NFC text).
        let (hits, end) = scan(
            &chapter,
            &query(&format!("X\u{0301}\u{0327} {flag} {zwj}")),
            MAX_HITS,
            || true,
        );
        assert_eq!(end, ScanEnd::Complete);
        assert_eq!(hits.len(), 1);
        let text0 = block_text(&chapter.blocks[0]);
        let hit_range = hits[0].range.clone();
        let boundaries: Vec<usize> = text0
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(text0.len()))
            .collect();
        assert!(boundaries.contains(&hit_range.start));
        assert!(boundaries.contains(&hit_range.end));
        assert_eq!(&text0[hit_range], format!("{marks} {flag} {zwj}"));

        // Partial grapheme queries must not match inside any multi-code-point cluster.
        for partial in [
            "x",
            "x\u{0327}",
            "\u{0301}",
            "\u{1F1FA}",
            "\u{1F469}",
            "\u{1F467}",
        ] {
            let (partial_hits, _) = scan(&chapter, &query(partial), MAX_HITS, || true);
            assert!(
                partial_hits.is_empty(),
                "partial grapheme {partial:?} should not match"
            );
        }

        // The 128-grapheme multi-code-point query itself matches block 1 on whole grapheme bounds.
        let (long_hits, _) = scan(&chapter, &query(&q128), MAX_HITS, || true);
        assert_eq!(long_hits.len(), 1);
        assert_eq!(long_hits[0].block, 1);
        let text1 = block_text(&chapter.blocks[1]);
        assert_eq!(&text1[long_hits[0].range.clone()], q128);
    }

    #[test]
    fn rc36_cr214_009_place_capture_and_resolve_on_wrapped_figure_description() {
        let long_alt = "Detailed bathymetric chart of the northern sound showing shoals and deep water passages";
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <figure>
    <img src="map.png" alt="{long_alt}"/>
    <figcaption>Map</figcaption>
  </figure>
</body>
</html>"#
        );
        let chapter = crate::epub::chapter::parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &xhtml,
            false,
            &Default::default(),
        )
        .unwrap();
        let mut opts = crate::epub::LayoutOptions::for_width(24);
        opts.default_figure_height = 0;
        let layout = crate::epub::ChapterLayout::layout_chapter(&chapter, opts).unwrap();
        let desc_line = layout
            .lines
            .iter()
            .position(|l| l.cells.first().is_some_and(|c| c.byte_offset() > 20))
            .expect("wrapped figure description line");
        let pos = layout.first_visible_position(desc_line).unwrap();
        let place = Place::capture(&chapter, &pos);
        let resolved = place
            .expect("captured place")
            .resolve(&chapter)
            .expect("resolved position");
        assert_eq!(resolved.byte_offset, pos.byte_offset);
        assert_eq!(resolved.anchor, pos.anchor);
    }

    #[test]
    fn rc36_cr214_025_trim_preserves_leading_nbsp_combining_grapheme() {
        let text = "\u{00A0}\u{0301}word";
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><pre>{text}</pre></body></html>"#
        );
        let chapter = crate::epub::chapter::parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &xhtml,
            false,
            &Default::default(),
        )
        .unwrap();
        let q = query(text);
        let (hits, end) = scan(&chapter, &q, MAX_HITS, || true);
        assert_eq!(end, ScanEnd::Complete);
        assert_eq!(
            hits.len(),
            1,
            "leading nbsp+combining mark should match whole grapheme"
        );
        assert_eq!(hits[0].range, 0..text.len());
    }

    #[test]
    fn rc36_cr214_060_scan_combining_mark_chain_is_linear() {
        let marks = "\u{0301}".repeat(120_000);
        let body = format!("<p>a{marks}x</p>");
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>{body}</body></html>"#
        );
        let chapter = crate::epub::chapter::parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &xhtml,
            false,
            &Default::default(),
        )
        .unwrap();
        let needle = query(&"\u{0301}".repeat(400));
        let started = std::time::Instant::now();
        let (hits, end) = scan(&chapter, &needle, MAX_HITS, || true);
        assert_eq!(end, ScanEnd::Complete);
        assert!(hits.is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "scan took {:?} on combining-mark chain",
            started.elapsed()
        );
    }

    #[test]
    fn rc36_cr233_002_scan_dotted_i_chain_is_linear() {
        let text = "\u{0130}".repeat(120_000);
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p>{text}</p></body></html>"#
        );
        let chapter = crate::epub::chapter::parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &xhtml,
            false,
            &Default::default(),
        )
        .unwrap();
        let needle = query(&format!("{}i", "\u{0130}".repeat(127)));
        let started = std::time::Instant::now();
        let (hits, end) = scan(&chapter, &needle, MAX_HITS, || true);
        assert_eq!(end, ScanEnd::Complete);
        assert!(hits.is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "scan took {:?} on dotted-I chain",
            started.elapsed()
        );
    }

    #[test]
    fn cr259_4955345442_resolved_figure_caption_keeps_caption_identity_on_recapture() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <figure>
    <img src="map.png" alt="Map of the estuary at low tide"/>
    <figcaption>Figure 1. West bank sounding.</figcaption>
  </figure>
</body>
</html>"#;
        let chapter = crate::epub::chapter::parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            xhtml,
            false,
            &Default::default(),
        )
        .unwrap();
        let fig_block = &chapter.blocks[0];
        let BlockKind::Figure(fig) = &fig_block.kind else {
            panic!("expected figure block");
        };
        let cap_pos = LogicalPosition {
            block_index: 0,
            anchor: fig.caption[0].anchor.clone(),
            byte_offset: 0,
        };
        let saved = Place::capture(&chapter, &cap_pos).expect("capture caption");
        assert!(saved.excerpt().starts_with("Figure 1."));
        let resolved = saved.resolve(&chapter).expect("resolve caption");
        assert_ne!(
            resolved.anchor, fig_block.anchor,
            "resolved caption position must keep caption anchor, not figure anchor"
        );
        let recaptured = Place::capture(&chapter, &resolved).expect("recapture caption");
        assert_eq!(
            recaptured.excerpt(),
            saved.excerpt(),
            "re-saving an opened caption highlight must keep caption text, not alt text"
        );
    }
}
