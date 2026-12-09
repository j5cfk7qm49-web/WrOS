//! Width-independent positions and text search for the EPUB reading desk.

use std::fmt::Write as _;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use super::{Block, BlockKind, ChapterStream, LogicalPosition};

pub const MAX_QUERY_GRAPHEMES: usize = 128;
pub const MAX_HITS: usize = 200;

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
        let text = block_text(block);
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
        }
        found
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
    let before = text.get(..byte)?.graphemes(true).rev().take(12);
    let mut after = text.get(byte..)?.graphemes(true);
    let excerpt = after.by_ref().take(24).collect::<String>();
    let after = after.take(12).collect::<String>();
    let before: Vec<&str> = before.collect();
    let before = before.into_iter().rev().collect::<String>();
    // Extremely large combining clusters are legal. Avoid writing them into a local record.
    if before.len() + excerpt.len() + after.len() > 1024 {
        return None;
    }
    Some((before, excerpt, after))
}

fn position(block: &Block, block_index: usize, byte_offset: usize) -> LogicalPosition {
    LogicalPosition {
        block_index,
        anchor: block.anchor.clone(),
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

pub fn valid_label(text: &str, limit: usize) -> bool {
    text.len() <= 1024 && text.graphemes(true).take(limit + 1).count() <= limit
}

pub fn query(text: &str) -> String {
    let mut result = String::new();
    fold(text.trim(), |_, cluster| result.push_str(cluster));
    result
}

#[derive(Clone)]
pub struct Hit {
    pub block: usize,
    pub range: Range<usize>,
    pub excerpt: String,
}

/// Scan one block at a time. The second fold maps normalized hits back to source bytes
/// without allocating a lookup entry for every character in the source.
pub fn scan(
    chapter: &ChapterStream,
    needle: &str,
    remaining: usize,
    mut keep_going: impl FnMut() -> bool,
) -> (Vec<Hit>, bool) {
    let mut hits = Vec::new();
    if needle.is_empty() {
        return (hits, false);
    }
    for (index, block) in chapter.blocks.iter().enumerate() {
        if !keep_going() {
            break;
        }
        let text = block_text(block);
        let haystack = query(&text);
        let mut ranges = haystack
            .match_indices(needle)
            .map(|(start, _)| start..start + needle.len())
            .peekable();
        if ranges.peek().is_none() {
            continue;
        }
        let mut folded_byte = 0;
        let mut source_start = 0;
        let mut more = false;
        let trimmed = text.trim();
        let lead = text.len() - text.trim_start().len();
        fold(trimmed, |source, value| {
            let end = folded_byte + value.len();
            while let Some(range) = ranges.peek()
                && range.start < end
            {
                if range.start >= folded_byte {
                    if range.start != folded_byte {
                        // Starts inside a letter's folded form (`i` in `İ`).
                        ranges.next();
                        continue;
                    }
                    source_start = lead + source.start;
                }
                if range.end > end {
                    break;
                }
                if range.end != end {
                    ranges.next();
                    continue;
                }
                if hits.len() == remaining {
                    more = true;
                    break;
                }
                let source_end = lead + source.end;
                hits.push(Hit {
                    block: index,
                    range: source_start..source_end,
                    excerpt: short_label(&text[source_start..], 80),
                });
                ranges.next();
            }
            folded_byte = end;
        });
        if more {
            return (hits, true);
        }
    }
    (hits, false)
}

fn fold(text: &str, mut emit: impl FnMut(Range<usize>, &str)) {
    let mut space = None;
    let mut folded = String::new();
    for (start, cluster) in text.grapheme_indices(true) {
        if cluster.chars().all(char::is_whitespace) {
            space = Some(space.unwrap_or(start));
            continue;
        }
        if let Some(first) = space.take() {
            emit(first..start, " ");
        }
        folded.clear();
        folded.extend(cluster.nfc().flat_map(char::to_lowercase));
        emit(start..start + cluster.len(), &folded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::parse_xhtml_chapter;

    #[test]
    fn search_folds_styled_text_and_breaks_with_exact_source_bytes() {
        let chapter = parse_xhtml_chapter(
            "chapter.xhtml",
            "<html><body><p>A <em>CAFÉ</em><br/>tide.</p></body></html>",
            false,
            &Default::default(),
        )
        .unwrap();
        let (hits, more) = scan(&chapter, &query("cafe\u{301}  tide"), 200, || true);
        assert!(!more);
        let text = block_text(&chapter.blocks[0]);
        assert_eq!(&text[hits[0].range.clone()], "CAFÉ\ntide");
        assert!(
            scan(&chapter, &query("cafe tide"), 200, || true)
                .0
                .is_empty()
        );
        assert!(
            scan(&chapter, &query("café tide"), 200, || false)
                .0
                .is_empty()
        );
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
        let (hits, more) = scan(&chapter, &query("Tide"), MAX_HITS, || true);
        assert_eq!(hits.len(), MAX_HITS);
        assert!(more);
        assert_eq!(hits.last().unwrap().range, 995..999);
    }
}
