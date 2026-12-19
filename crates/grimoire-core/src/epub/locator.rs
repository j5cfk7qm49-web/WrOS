//! Quote locator suggestion from an EPUB's page list, navigation, and chapter stream.
//!
//! Pure logic (no UI, no filesystem): implements item 3 of "Quote into a draft and cite it"
//! from the rc36 EPUB reader design. Never computes pages from screen counts, spine indexes,
//! or CFI positions.

use std::collections::{BTreeMap, HashMap};

use super::chapter::{BlockKind, ChapterStream, NodeAnchor};
use super::package::Package;
use crate::citations::{MAX_LOCATOR_BYTES, valid_locator_label};

/// Suggested locator for a contiguous quote selection inside one EPUB spine item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuggestedLocator {
    /// Printed page label or range (`"42"`, `"42–43"`, `"α′"`) from EPUB 3 `page-list`
    /// or EPUB 2 NCX `pageList`.
    PrintedPage(String),
    /// Publisher-supplied chapter number (`"3"`, `"IV"`) when no usable page list exists
    /// and the number identifies the entire selection.
    Chapter(String),
    /// No trustworthy printed page or chapter locator applies.
    None,
}

fn source_order(anchor: &NodeAnchor) -> Vec<u32> {
    anchor
        .element_path
        .iter()
        .map(|step| step * 2)
        .chain(anchor.text_step)
        .collect()
}

fn element_order(path: &[u32]) -> Vec<u32> {
    path.iter().map(|step| step * 2).collect()
}

/// Suggest a citation locator for a selection spanning `start`..=`end` inside `chapter`.
///
/// Rules:
/// 1. If `package.page_list` is usable (at least one entry resolves into the spine with a
///    non-empty label), resolve targets in spine and document order (including isolated
///    `pagebreak` elements whose `id` is in `chapter.ids`). Return `PrintedPage(label)` or
///    `PrintedPage("start–end")` when trustworthy labels cover both ends. If a usable page
///    list does not identify the selection, return `SuggestedLocator::None` (never fall back
///    to chapter).
/// 2. Only when no usable page list exists, inspect `package.toc` and `chapter.blocks`
///    headings for an explicit publisher-supplied chapter number (Arabic or Roman) that covers
///    the entire selection without crossing into another chapter.
/// 3. Otherwise return `SuggestedLocator::None`.
pub fn suggest_locator(
    package: &Package,
    chapter: &ChapterStream,
    start: &NodeAnchor,
    end: &NodeAnchor,
) -> SuggestedLocator {
    let paths = spine_paths(package);
    let Some(chapter_index) = paths.get(chapter.path.as_str()).copied() else {
        return SuggestedLocator::None;
    };
    let (start_order, end_order) = (source_order(start), source_order(end));
    let (sel_start, sel_end) = if start_order <= end_order {
        (&start_order, &end_order)
    } else {
        (&end_order, &start_order)
    };

    let mut usable_elsewhere = false;
    let mut pages: BTreeMap<Vec<u32>, Option<&str>> = BTreeMap::new();
    for target in &package.page_list {
        let label = target.label.trim();
        let Some(&index) = paths.get(target.path.as_str()) else {
            continue;
        };
        if label.is_empty() {
            continue;
        }
        if index != chapter_index {
            // Without parsing that item, a fragment elsewhere cannot label this item.
            // Its presence still prevents substituting a chapter number.
            usable_elsewhere = true;
            continue;
        }
        let path = match target.fragment.as_deref() {
            Some(id) => match chapter.ids.get(id) {
                Some(anchor) => element_order(&anchor.element_path),
                None => continue,
            },
            None => Vec::new(),
        };
        let label = valid_locator_label(label).then_some(label);
        pages
            .entry(path)
            .and_modify(|previous| {
                if *previous != label {
                    *previous = None;
                }
            })
            .or_insert(label);
    }

    if !pages.is_empty() || usable_elsewhere {
        // A whole-block anchor (such as a flattened table) cannot distinguish
        // source text before and after a page break inside the block.
        let covers = |anchor: &NodeAnchor| {
            let order = source_order(anchor);
            if anchor.text_step.is_none()
                && pages
                    .keys()
                    .any(|target| target.len() > order.len() && target.starts_with(&order))
            {
                return None;
            }
            pages
                .range(..=order)
                .next_back()
                .and_then(|(_, label)| *label)
        };
        let (first, last) = if start_order <= end_order {
            (start, end)
        } else {
            (end, start)
        };
        return match (covers(first), covers(last)) {
            (Some(a), Some(b)) if a == b => SuggestedLocator::PrintedPage(a.to_owned()),
            (Some(a), Some(b)) if a.len() + '–'.len_utf8() + b.len() <= MAX_LOCATOR_BYTES => {
                SuggestedLocator::PrintedPage(format!("{a}–{b}"))
            }
            _ => SuggestedLocator::None,
        };
    }
    suggest_chapter_number(package, chapter, sel_start, sel_end)
}

fn spine_paths(package: &Package) -> HashMap<&str, usize> {
    let manifest: HashMap<_, _> = package
        .manifest
        .iter()
        .map(|item| (item.id.as_str(), item.path.as_str()))
        .collect();
    let mut paths = HashMap::new();
    for (index, spine) in package.spine.iter().enumerate() {
        if let Some(&path) = manifest.get(spine.idref.as_str()) {
            paths.entry(path).or_insert(index);
        }
    }
    paths
}

fn suggest_chapter_number(
    package: &Package,
    chapter: &ChapterStream,
    sel_start: &[u32],
    sel_end: &[u32],
) -> SuggestedLocator {
    let mut markers: BTreeMap<Vec<u32>, Option<String>> = BTreeMap::new();

    for nav in &package.toc {
        if nav.path.as_deref() != Some(chapter.path.as_str()) {
            continue;
        }
        let number = if nav.depth == 0 {
            extract_chapter_number(&nav.label)
        } else {
            let explicit = extract_explicit_chapter_number(&nav.label);
            if explicit.is_none() {
                continue;
            }
            explicit
        };
        let element_path = match nav.fragment.as_deref() {
            Some(id) => match chapter.ids.get(id) {
                Some(anchor) => element_order(&anchor.element_path),
                None => continue,
            },
            None => Vec::new(),
        };
        if number.is_some() {
            markers.insert(element_path, number);
        } else {
            markers.entry(element_path).or_insert(None);
        }
    }

    let mut chapter_heading_level: Option<u8> = None;
    for block in &chapter.blocks {
        if let BlockKind::Heading { level, runs } = &block.kind {
            let text: String = runs.iter().map(|r| r.text.as_str()).collect();
            let number = extract_chapter_number(&text);
            let path = element_order(&block.anchor.element_path);
            let effective_level = chapter_heading_level.unwrap_or(2);
            if *level <= effective_level || number.is_some() || markers.contains_key(&path) {
                let marker = markers.entry(path).or_insert(None);
                if marker.is_none() {
                    *marker = number;
                }
                if marker.is_some() {
                    chapter_heading_level = Some(*level);
                } else {
                    chapter_heading_level = Some(match chapter_heading_level {
                        Some(prev) => prev.min(*level),
                        None => *level,
                    });
                }
            }
        }
    }

    let start = markers.range(..=sel_start.to_vec()).next_back();
    let end = markers.range(..=sel_end.to_vec()).next_back();
    match (start, end) {
        (Some((start_path, Some(number))), Some((end_path, _))) if start_path == end_path => {
            SuggestedLocator::Chapter(number.clone())
        }
        _ => SuggestedLocator::None,
    }
}

/// Extract an explicit publisher-supplied chapter number (Arabic or Roman numeral)
/// from a Contents label or heading text.
///
/// Accepts forms such as `"Chapter 3"`, `"Chapter III: Low Tide"`, `"Ch. 12"`,
/// `"CH 4"`, `"3. Along the Estuary"`, `"IV. The Crossing"`, `"XII"`.
/// Returns `None` for unnumbered titles such as `"Introduction"` or `"Along the Estuary"`.
pub(crate) fn extract_chapter_number(label: &str) -> Option<String> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Form 1: explicit "Chapter <num>" or "Ch. <num>" / "Ch <num>" (case-insensitive).
    if let Some(num) = extract_explicit_chapter_number(trimmed) {
        return Some(num);
    }

    // Form 2: leading "<num>. <Title>", "<num>: <Title>", "<num> - <Title>", or bare "<num>".
    let token = take_number_token(trimmed);
    if !token.is_empty() && is_arabic_or_roman(token) {
        let after = &trimmed[token.len()..];
        let is_decimal_subsection =
            after.starts_with('.') && after.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
        if !is_decimal_subsection
            && (after.is_empty()
                || after.starts_with('.')
                || after.starts_with(':')
                || after.starts_with(" -")
                || after.starts_with(" –")
                || after.starts_with(" —"))
        {
            return Some(token.to_owned());
        }
    }

    None
}

fn extract_explicit_chapter_number(label: &str) -> Option<String> {
    let trimmed = label.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["chapter ", "ch. ", "ch "] {
        if let Some(rest_lower) = lower.strip_prefix(prefix) {
            let offset = trimmed.len() - rest_lower.len();
            let rest = trimmed[offset..].trim_start();
            let token = take_number_token(rest);
            if is_arabic_or_roman(token) {
                return Some(token.to_owned());
            }
        }
    }
    None
}

fn take_number_token(s: &str) -> &str {
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(s.len());
    &s[..end]
}

fn is_arabic_or_roman(token: &str) -> bool {
    if token.is_empty() || token.len() > 16 {
        return false;
    }
    if token.bytes().all(|b| b.is_ascii_digit()) {
        return token.bytes().any(|b| b != b'0');
    }
    is_valid_roman(token)
}

fn is_valid_roman(token: &str) -> bool {
    // Require uppercase or lowercase Roman numerals made strictly of I, V, X, L, C, D, M
    // (avoiding mixed-case words like "Mix" or "Dim").
    let all_upper = token.bytes().all(|b| b.is_ascii_uppercase());
    let all_lower = token.bytes().all(|b| b.is_ascii_lowercase());
    if !(all_upper || all_lower) {
        return false;
    }
    let upper = token.to_ascii_uppercase();
    if !upper
        .bytes()
        .all(|b| matches!(b, b'I' | b'V' | b'X' | b'L' | b'C' | b'D' | b'M'))
    {
        return false;
    }
    // Validate canonical Roman numeral syntax (1..=3999) so random strings like "IIX" are rejected.
    let mut rest = upper.as_str();
    let groups: &[&[&str]] = &[
        &["MMM", "MM", "M"],
        &["CM", "DCCC", "DCC", "DC", "D", "CD", "CCC", "CC", "C"],
        &["XC", "LXXX", "LXX", "LX", "L", "XL", "XXX", "XX", "X"],
        &["IX", "VIII", "VII", "VI", "V", "IV", "III", "II", "I"],
    ];
    for group in groups {
        for &pat in *group {
            if let Some(after) = rest.strip_prefix(pat) {
                rest = after;
                break;
            }
        }
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;
    use crate::epub::chapter::parse_xhtml_chapter;
    use crate::epub::package::{
        EpubVersion, ManifestItem, Metadata, NavPoint, PageTarget, SpineItem,
    };

    fn make_pkg(spine_paths: &[&str], toc: Vec<NavPoint>, page_list: Vec<PageTarget>) -> Package {
        Package {
            version: EpubVersion::V3,
            opf_path: "OEBPS/content.opf".into(),
            fixed_layout: false,
            metadata: Metadata::default(),
            manifest: spine_paths
                .iter()
                .enumerate()
                .map(|(i, path)| ManifestItem {
                    id: format!("s{i}"),
                    href: (*path).into(),
                    path: (*path).into(),
                    media_type: "application/xhtml+xml".into(),
                    properties: Vec::new(),
                })
                .collect(),
            spine: spine_paths
                .iter()
                .enumerate()
                .map(|(i, _)| SpineItem {
                    idref: format!("s{i}"),
                    linear: true,
                    properties: Vec::new(),
                })
                .collect(),
            toc,
            page_list,
            spine_steps: Vec::new(),
        }
    }

    fn parse_ch(path: &str, xhtml: &str) -> ChapterStream {
        let mut entries = HashSet::new();
        entries.insert(path.to_owned());
        parse_xhtml_chapter(path, xhtml, false, &entries).expect("parse xhtml")
    }

    #[test]
    fn page_list_covering_both_ends_range_and_isolated_pagebreak() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <p id="p0">Unnumbered epigraph before first page marker.</p>
  <span id="pg-42" epub:type="pagebreak"/>
  <p id="p1">First paragraph on page 42.</p>
  <p id="p2">Second paragraph on page 42.</p>
  <span id="pg-43" epub:type="pagebreak"/>
  <p id="p3">Paragraph on page 43.</p>
</body>
</html>"#;
        let ch = parse_ch("OEBPS/ch1.xhtml", xhtml);
        let pkg = make_pkg(
            &["OEBPS/ch1.xhtml"],
            vec![NavPoint {
                label: "Chapter 3".into(),
                path: Some("OEBPS/ch1.xhtml".into()),
                fragment: None,
                depth: 0,
            }],
            vec![
                PageTarget {
                    label: "42".into(),
                    path: "OEBPS/ch1.xhtml".into(),
                    fragment: Some("pg-42".into()),
                },
                PageTarget {
                    label: "43".into(),
                    path: "OEBPS/ch1.xhtml".into(),
                    fragment: Some("pg-43".into()),
                },
            ],
        );

        let a0 = ch.ids.get("p0").unwrap();
        let a1 = ch.ids.get("p1").unwrap();
        let a2 = ch.ids.get("p2").unwrap();
        let a3 = ch.ids.get("p3").unwrap();

        // Isolated empty <span id="pg-42" epub:type="pagebreak"/> is resolved and covers p1..p2.
        assert_eq!(
            suggest_locator(&pkg, &ch, a1, a2),
            SuggestedLocator::PrintedPage("42".into())
        );
        // Selection crossing pg-43 produces a printed page range.
        assert_eq!(
            suggest_locator(&pkg, &ch, a1, a3),
            SuggestedLocator::PrintedPage("42–43".into())
        );
        // Usable page list exists, but p0 sits before the first page marker -> blank (None),
        // never falling back to Chapter 3.
        assert_eq!(suggest_locator(&pkg, &ch, a0, a0), SuggestedLocator::None);
    }

    #[test]
    fn inline_page_break_orders_text_on_both_sides() {
        let ch = parse_ch(
            "chapter.xhtml",
            r#"<html><body>
            <p id="p41">Before the tide.<span id="p42"/> After the tide.</p>
            </body></html>"#,
        );
        let pkg = make_pkg(
            &["chapter.xhtml"],
            vec![],
            ["41", "42"]
                .into_iter()
                .map(|label| PageTarget {
                    label: label.to_owned(),
                    path: ch.path.clone(),
                    fragment: Some(format!("p{label}")),
                })
                .collect(),
        );
        let BlockKind::Paragraph { runs } = &ch.blocks[0].kind else {
            panic!("missing paragraph")
        };
        assert_eq!(runs.len(), 2);
        let (before, after) = (&runs[0].anchor, &runs[1].anchor);
        assert_eq!(
            suggest_locator(&pkg, &ch, before, before),
            SuggestedLocator::PrintedPage("41".into())
        );
        assert_eq!(
            suggest_locator(&pkg, &ch, after, after),
            SuggestedLocator::PrintedPage("42".into())
        );
        assert_eq!(
            suggest_locator(&pkg, &ch, before, after),
            SuggestedLocator::PrintedPage("41–42".into())
        );
    }

    #[test]
    fn a_page_range_must_fit_the_manuscript_locator_budget() {
        let ch = parse_ch(
            "chapter.xhtml",
            r#"<html><body>
            <h1>Chapter 3</h1><p id="first">First page</p><p id="last">Last page</p>
            </body></html>"#,
        );
        let labels = [("first", "α".repeat(20)), ("last", "β".repeat(20))];
        let pkg = make_pkg(
            &["chapter.xhtml"],
            vec![],
            labels
                .iter()
                .map(|(id, label)| PageTarget {
                    label: label.clone(),
                    path: ch.path.clone(),
                    fragment: Some((*id).into()),
                })
                .collect(),
        );
        let (first, last) = (&ch.ids["first"], &ch.ids["last"]);
        assert_eq!(
            suggest_locator(&pkg, &ch, first, first),
            SuggestedLocator::PrintedPage(labels[0].1.clone())
        );
        assert_eq!(
            suggest_locator(&pkg, &ch, first, last),
            SuggestedLocator::None
        );
    }

    #[test]
    fn numbered_heading_refines_contents_and_stops_at_the_next_unnumbered_heading() {
        let ch = parse_ch(
            "chapter.xhtml",
            r#"<html><body>
            <h1 id="opening">Chapter IV: Low tide</h1><h2>Equipment</h2><p id="first">The tide fell.</p>
            <h1>The next tide</h1><p id="next">The tide rose.</p></body></html>"#,
        );
        let pkg = make_pkg(
            &["chapter.xhtml"],
            vec![NavPoint {
                label: "Low tide".into(),
                path: Some(ch.path.clone()),
                fragment: Some("opening".into()),
                depth: 0,
            }],
            vec![],
        );
        let (first, next) = (&ch.ids["first"], &ch.ids["next"]);
        assert_eq!(
            suggest_locator(&pkg, &ch, first, first),
            SuggestedLocator::Chapter("IV".into())
        );
        assert_eq!(
            suggest_locator(&pkg, &ch, first, next),
            SuggestedLocator::None
        );
        assert_eq!(
            suggest_locator(&pkg, &ch, next, next),
            SuggestedLocator::None
        );
    }

    #[test]
    fn no_page_list_numbered_chapters_arabic_roman_unnumbered_and_two_chapters() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h1 id="c1">Chapter 3: The Estuary</h1>
  <p id="p1">Inside chapter 3.</p>
  <h1 id="c2">Chapter IV: Low Tide</h1>
  <p id="p2">Inside chapter IV.</p>
</body>
</html>"#;
        let ch = parse_ch("OEBPS/ch.xhtml", xhtml);
        let pkg = make_pkg(
            &["OEBPS/ch.xhtml"],
            vec![
                NavPoint {
                    label: "Chapter 3: The Estuary".into(),
                    path: Some("OEBPS/ch.xhtml".into()),
                    fragment: Some("c1".into()),
                    depth: 0,
                },
                NavPoint {
                    label: "Chapter IV: Low Tide".into(),
                    path: Some("OEBPS/ch.xhtml".into()),
                    fragment: Some("c2".into()),
                    depth: 0,
                },
            ],
            Vec::new(),
        );

        let p1 = ch.ids.get("p1").unwrap();
        let p2 = ch.ids.get("p2").unwrap();

        // Arabic chapter number.
        assert_eq!(
            suggest_locator(&pkg, &ch, p1, p1),
            SuggestedLocator::Chapter("3".into())
        );
        // Roman chapter number.
        assert_eq!(
            suggest_locator(&pkg, &ch, p2, p2),
            SuggestedLocator::Chapter("IV".into())
        );
        // Selection spanning two chapters -> None.
        assert_eq!(suggest_locator(&pkg, &ch, p1, p2), SuggestedLocator::None);

        // Unnumbered chapter with no page list -> None.
        let unnumbered_xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h1 id="intro">Introduction</h1>
  <p id="ip1">Some opening text.</p>
</body>
</html>"#;
        let un_ch = parse_ch("OEBPS/intro.xhtml", unnumbered_xhtml);
        let un_pkg = make_pkg(
            &["OEBPS/intro.xhtml"],
            vec![NavPoint {
                label: "Introduction".into(),
                path: Some("OEBPS/intro.xhtml".into()),
                fragment: None,
                depth: 0,
            }],
            Vec::new(),
        );
        let ip1 = un_ch.ids.get("ip1").unwrap();
        assert_eq!(
            suggest_locator(&un_pkg, &un_ch, ip1, ip1),
            SuggestedLocator::None
        );

        // Ensure unused HashMap import isn't needed if not used.
        let _ = HashMap::<String, NodeAnchor>::new();
    }

    #[test]
    fn rc36_cr214_022_nested_toc_chapter_entry_suggests_chapter_number() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h1 id="h1">The Journey</h1>
  <p id="p1">Opening sentence.</p>
</body>
</html>"#;
        let ch = parse_ch("OEBPS/ch2.xhtml", xhtml);
        let pkg = make_pkg(
            &["OEBPS/ch2.xhtml"],
            vec![
                NavPoint {
                    label: "Part I".into(),
                    path: None,
                    fragment: None,
                    depth: 0,
                },
                NavPoint {
                    label: "Chapter 2: The Journey".into(),
                    path: Some("OEBPS/ch2.xhtml".into()),
                    fragment: Some("h1".into()),
                    depth: 1,
                },
            ],
            Vec::new(),
        );
        let p1 = ch.ids.get("p1").unwrap();
        assert_eq!(
            suggest_locator(&pkg, &ch, p1, p1),
            SuggestedLocator::Chapter("2".into())
        );
    }

    #[test]
    fn rc36_cr214_059_decimal_subsection_does_not_clear_enclosing_chapter() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h2 id="c3">Chapter 3: Tides</h2>
  <h3 id="s31">3.1 Intro</h3>
  <h3 id="bg">Background</h3>
  <p id="p1">Still in chapter 3.</p>
</body>
</html>"#;
        let ch = parse_ch("OEBPS/ch3.xhtml", xhtml);
        let pkg = make_pkg(&["OEBPS/ch3.xhtml"], Vec::new(), Vec::new());
        let p1 = ch.ids.get("p1").unwrap();
        assert_eq!(
            suggest_locator(&pkg, &ch, p1, p1),
            SuggestedLocator::Chapter("3".into())
        );
    }

    #[test]
    fn cr259_4955345425_unnumbered_peer_heading_after_part_clears_chapter() {
        let xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h1 id="part1">Part I</h1>
  <h2 id="c3">Chapter 3: Tides</h2>
  <p id="p1">Inside chapter 3.</p>
  <h2 id="epi">Epilogue</h2>
  <p id="p2">After chapter 3.</p>
</body>
</html>"#;
        let ch = parse_ch("OEBPS/part1.xhtml", xhtml);
        let pkg = make_pkg(&["OEBPS/part1.xhtml"], Vec::new(), Vec::new());
        let p1 = ch.ids.get("p1").unwrap();
        let p2 = ch.ids.get("p2").unwrap();
        assert_eq!(
            suggest_locator(&pkg, &ch, p1, p1),
            SuggestedLocator::Chapter("3".into())
        );
        assert_eq!(suggest_locator(&pkg, &ch, p2, p2), SuggestedLocator::None);
    }
}
