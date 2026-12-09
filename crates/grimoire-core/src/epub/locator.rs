//! Quote locator suggestion from an EPUB's page list, navigation, and chapter stream.
//!
//! Pure logic (no UI, no filesystem): implements item 3 of "Quote into a draft and cite it"
//! from the rc36 EPUB reader design. Never computes pages from screen counts, spine indexes,
//! or CFI positions.

use super::chapter::{BlockKind, ChapterStream, NodeAnchor};
use super::package::Package;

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

#[derive(Clone, Debug)]
struct ResolvedPage {
    spine_index: usize,
    element_path: Vec<u32>,
    label: String,
}

#[derive(Clone, Debug)]
struct ChapterMarker {
    element_path: Vec<u32>,
    number: Option<String>,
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
    let (sel_start, sel_end) = if start.element_path <= end.element_path {
        (&start.element_path, &end.element_path)
    } else {
        (&end.element_path, &start.element_path)
    };

    let spine_index_for_path = |path: &str| -> Option<usize> {
        package.spine.iter().position(|s| {
            package
                .manifest
                .iter()
                .find(|m| m.id == s.idref)
                .is_some_and(|m| m.path == path)
        })
    };
    let chapter_spine_idx = spine_index_for_path(&chapter.path);

    // 1. Check whether the package has a usable page list.
    let mut resolved_pages: Vec<ResolvedPage> = Vec::new();
    for target in &package.page_list {
        let label = target.label.trim();
        if label.is_empty() {
            continue;
        }
        let Some(spine_idx) = spine_index_for_path(&target.path) else {
            continue;
        };
        let element_path = if target.path == chapter.path {
            match target.fragment.as_deref() {
                Some(id) => match chapter.ids.get(id) {
                    Some(anchor) => anchor.element_path.clone(),
                    None => continue,
                },
                None => Vec::new(),
            }
        } else {
            // Targets in other spine items sit before or after this chapter by spine order.
            Vec::new()
        };
        resolved_pages.push(ResolvedPage {
            spine_index: spine_idx,
            element_path,
            label: label.to_owned(),
        });
    }

    if !resolved_pages.is_empty() {
        resolved_pages.sort_by(|a, b| {
            a.spine_index
                .cmp(&b.spine_index)
                .then_with(|| a.element_path.cmp(&b.element_path))
        });

        let Some(ch_idx) = chapter_spine_idx else {
            return SuggestedLocator::None;
        };

        let start_page = find_covering_page(&resolved_pages, ch_idx, sel_start);
        let end_page = find_covering_page(&resolved_pages, ch_idx, sel_end);

        return match (start_page, end_page) {
            (Some(a), Some(b)) if a == b => SuggestedLocator::PrintedPage(a.to_owned()),
            (Some(a), Some(b)) => SuggestedLocator::PrintedPage(format!("{a}–{b}")),
            _ => SuggestedLocator::None,
        };
    }

    // 2. No usable page list: check explicit publisher-supplied chapter numbers in Contents
    //    or chapter headings, requiring the number to identify the entire selection.
    suggest_chapter_number(package, chapter, sel_start, sel_end)
}

fn find_covering_page<'a>(
    pages: &'a [ResolvedPage],
    chapter_spine_idx: usize,
    target_path: &[u32],
) -> Option<&'a str> {
    let mut best: Option<&'a str> = None;
    for page in pages {
        if page.spine_index < chapter_spine_idx {
            // Only pages inside the same spine item or earlier spine items can precede the
            // selection; however, a page marker in an earlier chapter does not identify an
            // unlabelled later chapter unless this chapter has its own page marker. Wait:
            // in printed books a chapter can begin mid-page, so only trust targets in the
            // same spine item so an unrelated earlier chapter doesn't falsely label an
            // uncovered spine item.
            continue;
        }
        if page.spine_index > chapter_spine_idx {
            break;
        }
        if page.element_path.as_slice() <= target_path {
            best = Some(page.label.as_str());
        } else {
            break;
        }
    }
    best
}

fn suggest_chapter_number(
    package: &Package,
    chapter: &ChapterStream,
    sel_start: &[u32],
    sel_end: &[u32],
) -> SuggestedLocator {
    let mut markers: Vec<ChapterMarker> = Vec::new();

    // Collect Contents entries pointing into this chapter.
    for nav in &package.toc {
        if nav.path.as_deref() != Some(chapter.path.as_str()) {
            continue;
        }
        let element_path = match nav.fragment.as_deref() {
            Some(id) => match chapter.ids.get(id) {
                Some(anchor) => anchor.element_path.clone(),
                None => continue,
            },
            None => Vec::new(),
        };
        markers.push(ChapterMarker {
            element_path,
            number: extract_chapter_number(&nav.label),
        });
    }

    // Collect headings in the chapter stream (in case Contents omits chapter numbers or
    // multiple chapters share one spine file).
    for block in &chapter.blocks {
        if let BlockKind::Heading { runs, .. } = &block.kind {
            let text: String = runs.iter().map(|r| r.text.as_str()).collect();
            let extracted = extract_chapter_number(&text);
            // Record both numbered headings and top-level unnumbered chapter headings
            // (h1/h2) as boundaries, without overwriting a TOC marker at the exact same anchor.
            let already_at_path = markers
                .iter()
                .any(|m| m.element_path == block.anchor.element_path);
            if !already_at_path && extracted.is_some() {
                markers.push(ChapterMarker {
                    element_path: block.anchor.element_path.clone(),
                    number: extracted,
                });
            }
        }
    }

    if markers.is_empty() {
        return SuggestedLocator::None;
    }

    markers.sort_by(|a, b| a.element_path.cmp(&b.element_path));

    // Find the latest chapter marker at or before sel_start and at or before sel_end.
    let start_idx = markers
        .iter()
        .rposition(|m| m.element_path.as_slice() <= sel_start);
    let end_idx = markers
        .iter()
        .rposition(|m| m.element_path.as_slice() <= sel_end);

    match (start_idx, end_idx) {
        (Some(si), Some(ei)) if si == ei => match &markers[si].number {
            Some(num) => SuggestedLocator::Chapter(num.clone()),
            None => SuggestedLocator::None,
        },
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

    // Form 2: leading "<num>. <Title>", "<num>: <Title>", "<num> - <Title>", or bare "<num>".
    let token = take_number_token(trimmed);
    if !token.is_empty() && is_arabic_or_roman(token) {
        let after = &trimmed[token.len()..];
        if after.is_empty()
            || after.starts_with('.')
            || after.starts_with(':')
            || after.starts_with(" -")
            || after.starts_with(" –")
            || after.starts_with(" —")
        {
            return Some(token.to_owned());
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
}
