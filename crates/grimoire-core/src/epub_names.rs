//! Portable, underscore-based file and folder names for filed EPUBs.
//!
//! Pure functions only (no filesystem access). Rules follow the rc36 EPUB reader
//! design (`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`):
//!
//! - Path shape: `Books/<Author>/<Title>.epub`, e.g. `Books/Rao_Mira/Along_the_Estuary.epub`.
//! - Author folder: surname first, then given names, joined by underscores; several
//!   authors append `_et_al`; none usable falls back to `Unknown_author`.
//! - Title stem: words joined by underscores; empty after cleaning falls back to `Untitled`.
//! - Cleaning: Unicode NFC, non-Latin scripts kept as written (e.g. `村上_春樹`),
//!   punctuation / control / bidi formatting / reserved characters removed, hyphens
//!   kept inside words, repeated underscores collapsed, leading and trailing underscores
//!   and dots trimmed, Windows device names prefixed with `_`, and at most 80 characters
//!   per name cut on a grapheme boundary while leaving room for any suffix.

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// Maximum characters per filed name (author folder, or title stem plus collision
/// suffix before `.epub`).
pub const MAX_NAME_CHARS: usize = 80;

/// Fallback folder name when an edition has no usable author credit.
pub const UNKNOWN_AUTHOR: &str = "Unknown_author";

/// Fallback file stem when a title is empty after cleaning.
pub const UNTITLED: &str = "Untitled";

/// A single credited author as supplied by EPUB metadata or writer confirmation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthorName {
    /// Explicit sort name accompanying the confirmed author (e.g. `"Rao, Mira"`).
    pub sort_name: Option<String>,
    /// Structured surname / family name (e.g. `"Rao"` or `"村上"`).
    pub family: Option<String>,
    /// Structured given name(s) (e.g. `"Mira"` or `"春樹"`).
    pub given: Option<String>,
    /// Single literal string when neither sort name nor structured names are present.
    pub literal: Option<String>,
}

impl AuthorName {
    /// Structured author with surname and given name(s).
    pub fn structured(family: impl Into<String>, given: impl Into<String>) -> Self {
        Self {
            family: Some(family.into()),
            given: Some(given.into()),
            ..Self::default()
        }
    }

    /// Author with an explicit sort name (for example `"Rao, Mira"`).
    pub fn with_sort_name(sort_name: impl Into<String>) -> Self {
        Self {
            sort_name: Some(sort_name.into()),
            ..Self::default()
        }
    }

    /// Author entered or imported as a single literal string.
    pub fn literal(name: impl Into<String>) -> Self {
        Self {
            literal: Some(name.into()),
            ..Self::default()
        }
    }

    fn cleaned_raw(&self) -> Option<String> {
        if let Some(sort) = self.sort_name.as_deref() {
            let cleaned = clean_component(sort);
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
        let family = self
            .family
            .as_deref()
            .map(clean_component)
            .unwrap_or_default();
        let given = self
            .given
            .as_deref()
            .map(clean_component)
            .unwrap_or_default();
        match (family.is_empty(), given.is_empty()) {
            (false, false) => return Some(format!("{family}_{given}")),
            (false, true) => return Some(family),
            (true, false) => return Some(given),
            (true, true) => {}
        }
        if let Some(literal) = self.literal.as_deref() {
            let cleaned = clean_component(literal);
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
        None
    }
}

/// Build the author folder name for an edition's credits.
///
/// Uses the first usable author (surname first, then given names, joined by
/// underscores). Several usable authors append `_et_al`. No usable author
/// returns [`UNKNOWN_AUTHOR`].
pub fn author_folder(credits: &[AuthorName]) -> String {
    let mut usable = credits.iter().filter_map(AuthorName::cleaned_raw);
    let Some(first) = usable.next() else {
        return UNKNOWN_AUTHOR.to_owned();
    };
    let suffix = if usable.next().is_some() {
        "_et_al"
    } else {
        ""
    };
    finalize_name(&first, suffix, MAX_NAME_CHARS, UNKNOWN_AUTHOR)
}

/// Build the cleaned title stem (without `.epub`), falling back to [`UNTITLED`].
pub fn title_stem(title: &str) -> String {
    let cleaned = clean_component(title);
    finalize_name(&cleaned, "", MAX_NAME_CHARS, UNTITLED)
}

/// Yield the collision candidate filenames (`<Title>.epub`, `<Title>_<year>.epub`,
/// `<Title>_<year>_<edition>.epub` or `<Title>_<edition>.epub`, then `_2`, `_3`, ...),
/// each staying within [`MAX_NAME_CHARS`] before `.epub`.
pub fn candidates(
    stem: &str,
    year: Option<i32>,
    edition: Option<&str>,
) -> impl Iterator<Item = String> {
    let base = clean_component(stem);
    let edition = edition
        .map(clean_component)
        .filter(|cleaned| !cleaned.is_empty());

    let mut initial = Vec::with_capacity(3);
    initial.push(format!(
        "{}.epub",
        finalize_name(&base, "", MAX_NAME_CHARS, UNTITLED)
    ));

    let year_suffix = year.map(|y| format!("_{y}"));
    if let Some(ys) = &year_suffix {
        let candidate = format!(
            "{}.epub",
            finalize_name(&base, ys, MAX_NAME_CHARS, UNTITLED)
        );
        if !initial.contains(&candidate) {
            initial.push(candidate);
        }
    }

    if let Some(ed) = &edition {
        let suffix = match &year_suffix {
            Some(ys) => format!("{ys}_{ed}"),
            None => format!("_{ed}"),
        };
        let candidate = format!(
            "{}.epub",
            finalize_name(&base, &suffix, MAX_NAME_CHARS, UNTITLED)
        );
        if !initial.contains(&candidate) {
            initial.push(candidate);
        }
    }

    CandidateIter {
        base,
        year_suffix,
        initial: initial.into_iter(),
        next_number: 2,
    }
}

struct CandidateIter {
    base: String,
    year_suffix: Option<String>,
    initial: std::vec::IntoIter<String>,
    next_number: u64,
}

impl Iterator for CandidateIter {
    type Item = String;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(item) = self.initial.next() {
            return Some(item);
        }
        let n = self.next_number;
        self.next_number = self.next_number.saturating_add(1);
        let suffix = match &self.year_suffix {
            Some(ys) => format!("{ys}_{n}"),
            None => format!("_{n}"),
        };
        Some(format!(
            "{}.epub",
            finalize_name(&self.base, &suffix, MAX_NAME_CHARS, UNTITLED)
        ))
    }
}

/// Apply NFC normalization, character filtering, hyphen preservation inside words,
/// underscore collapsing, and edge trimming. Does not apply length capping,
/// Windows device-name prefixing, or fallback substitution.
fn clean_component(input: &str) -> String {
    let composed: String = input.nfc().collect();
    let mut filtered = String::with_capacity(composed.len());

    for ch in composed.chars() {
        if ch.is_control() || is_bidi_format(ch) {
            continue;
        }
        if ch.is_whitespace() {
            filtered.push('_');
            continue;
        }
        if ch == '_' || ch == '-' {
            filtered.push(ch);
            continue;
        }
        if is_removed_char(ch) {
            continue;
        }
        filtered.push(ch);
    }

    // Keep hyphens only when strictly inside a word (between two non-separator chars).
    let chars: Vec<char> = filtered.chars().collect();
    let mut kept = String::with_capacity(filtered.len());
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '-' {
            let prev_ok = i > 0 && chars[i - 1] != '_' && chars[i - 1] != '-';
            let next_ok = i + 1 < chars.len() && chars[i + 1] != '_' && chars[i + 1] != '-';
            if prev_ok && next_ok {
                kept.push('-');
            }
        } else {
            kept.push(ch);
        }
    }

    collapse_and_trim(&kept)
}

fn collapse_and_trim(s: &str) -> String {
    let mut collapsed = String::with_capacity(s.len());
    let mut prev_underscore = false;
    for ch in s.chars() {
        if ch == '_' {
            if !prev_underscore {
                collapsed.push('_');
            }
            prev_underscore = true;
        } else {
            collapsed.push(ch);
            prev_underscore = false;
        }
    }
    collapsed.trim_matches(['_', '.', '-']).to_owned()
}

fn finalize_name(cleaned_base: &str, suffix: &str, max_chars: usize, fallback: &str) -> String {
    let base = if cleaned_base.is_empty() {
        fallback
    } else {
        cleaned_base
    };

    // Reserve room for the suffix (truncating the suffix itself only if it alone exceeds max_chars).
    let suffix_trimmed = truncate_graphemes(suffix, max_chars);
    let suffix_chars = suffix_trimmed.chars().count();
    let base_budget = max_chars.saturating_sub(suffix_chars);

    let mut head = truncate_graphemes(base, base_budget);
    head = head.trim_end_matches(['_', '.', '-']).to_owned();

    if head.is_empty() && suffix_trimmed.is_empty() {
        head = fallback.to_owned();
    }

    let mut combined = format!("{head}{suffix_trimmed}");
    if combined.is_empty() {
        combined = fallback.to_owned();
    }

    if is_windows_device_name(&combined) {
        if combined.chars().count() >= max_chars {
            let shrunk = truncate_graphemes(&head, base_budget.saturating_sub(1));
            let shrunk = shrunk.trim_end_matches(['_', '.', '-']);
            combined = format!("_{shrunk}{suffix_trimmed}");
        } else {
            combined.insert(0, '_');
        }
    }

    combined
}

/// Truncate `s` to at most `max_chars` Unicode scalar values without ever cutting
/// inside an extended grapheme cluster.
fn truncate_graphemes(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for g in s.graphemes(true) {
        let g_len = g.chars().count();
        if count + g_len > max_chars {
            break;
        }
        out.push_str(g);
        count += g_len;
    }
    out
}

fn is_bidi_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

fn is_removed_char(ch: char) -> bool {
    if ch.is_alphanumeric() {
        return false;
    }
    if matches!(
        ch,
        '~' | '!'
            | '@'
            | '#'
            | '$'
            | '%'
            | '^'
            | '&'
            | '*'
            | '('
            | ')'
            | '`'
            | ';'
            | '<'
            | '>'
            | ','
            | ':'
            | '\\'
            | '/'
            | '?'
            | '"'
            | '|'
            | '\''
            | '['
            | ']'
            | '{'
            | '}'
            | '='
            | '.'
            | '+'
    ) {
        return true;
    }
    // Common Unicode punctuation blocks (general punctuation, CJK punctuation,
    // fullwidth punctuation, Latin-1 punctuation/symbols such as inverted !/?,
    // guillemets, middle dot). Letters and digits in every script pass through.
    matches!(
        ch,
        '\u{00A1}'..='\u{00BF}'
            | '\u{2010}'..='\u{2027}'
            | '\u{2030}'..='\u{205E}'
            | '\u{3001}'..='\u{3003}'
            | '\u{3008}'..='\u{301F}'
            | '\u{30FB}'
            | '\u{FE10}'..='\u{FE19}'
            | '\u{FE30}'..='\u{FE6B}'
            | '\u{FF01}'..='\u{FF0F}'
            | '\u{FF1A}'..='\u{FF20}'
            | '\u{FF3B}'..='\u{FF40}'
            | '\u{FF5B}'..='\u{FF65}'
    )
}

/// Whether Windows reserves `name` (up to its first dot) for a device, including
/// `COM`/`LPT` followed by ASCII `1`..`9` or superscript `¹`, `²`, `³`.
fn is_windows_device_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    let upper = base.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = upper.strip_prefix(prefix) {
            let mut chars = rest.chars();
            if let (Some(digit), None) = (chars.next(), chars.next())
                && matches!(digit, '1'..='9' | '\u{00B9}' | '\u{00B2}' | '\u{00B3}')
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_examples_match_exactly() {
        assert_eq!(
            author_folder(&[AuthorName::structured("Rao", "Mira")]),
            "Rao_Mira"
        );
        assert_eq!(
            author_folder(&[AuthorName::with_sort_name("Rao, Mira")]),
            "Rao_Mira"
        );
        assert_eq!(title_stem("Along the Estuary"), "Along_the_Estuary");
        let seq: Vec<_> = candidates("Along the Estuary", Some(2019), Some("2nd ed."))
            .take(4)
            .collect();
        assert_eq!(
            seq,
            vec![
                "Along_the_Estuary.epub",
                "Along_the_Estuary_2019.epub",
                "Along_the_Estuary_2019_2nd_ed.epub",
                "Along_the_Estuary_2019_2.epub",
            ]
        );
    }

    #[test]
    fn every_forbidden_character_control_and_bidi_is_removed() {
        let forbidden = [
            '~', '!', '@', '#', '$', '%', '^', '&', '*', '(', ')', '`', ';', '<', '>', ',', ':',
            '\\', '/', '?', '"', '|', '\'', '[', ']', '{', '}', '=', '.',
        ];
        for ch in forbidden {
            let input = format!("Alpha{ch}Beta");
            assert_eq!(
                title_stem(&input),
                "AlphaBeta",
                "character {ch:?} was not removed"
            );
        }
        // Control characters (C0, DEL, C1) and bidi formatting characters.
        let hostile =
            "A\u{0000}B\u{0007}C\u{001F}D\u{007F}E\u{0085}F\u{200E}G\u{202E}H\u{2066}I\u{061C}J";
        assert_eq!(title_stem(hostile), "ABCDEFGHIJ");
        // Only a period before .epub in candidates.
        let cand = candidates("Dr. J. Smith: Vol. 2", None, None)
            .next()
            .unwrap();
        assert_eq!(cand, "Dr_J_Smith_Vol_2.epub");
        assert_eq!(cand.matches('.').count(), 1);
    }

    #[test]
    fn hyphens_kept_inside_words_and_edges_or_repeated_underscores_trimmed() {
        assert_eq!(title_stem("Well-Known Co-Op"), "Well-Known_Co-Op");
        assert_eq!(title_stem("Part 1 - Intro"), "Part_1_Intro");
        assert_eq!(title_stem("-Leading and Trailing-"), "Leading_and_Trailing");
        assert_eq!(
            title_stem("...___Too   Many___Spaces___..."),
            "Too_Many_Spaces"
        );
        assert_eq!(title_stem("a--b"), "ab");
    }

    #[test]
    fn author_et_al_unknown_and_untitled_fallbacks() {
        assert_eq!(
            author_folder(&[
                AuthorName::structured("Rao", "Mira"),
                AuthorName::structured("Chen", "Lin"),
            ]),
            "Rao_Mira_et_al"
        );
        // Unusable credits are skipped; one usable credit does not get _et_al.
        assert_eq!(
            author_folder(&[
                AuthorName::literal("   ...!!!   "),
                AuthorName::structured("Rao", "Mira"),
            ]),
            "Rao_Mira"
        );
        assert_eq!(author_folder(&[]), "Unknown_author");
        assert_eq!(
            author_folder(&[AuthorName::literal("???///")]),
            "Unknown_author"
        );
        assert_eq!(title_stem(""), "Untitled");
        assert_eq!(title_stem("   ...///???   "), "Untitled");
    }

    #[test]
    fn cjk_and_nfc_scripts_stay_as_written() {
        assert_eq!(
            author_folder(&[AuthorName::structured("村上", "春樹")]),
            "村上_春樹"
        );
        // Decomposed NFD input normalizes to NFC.
        let nfd = "Cafe\u{0301} de Pari\u{0301}s";
        assert_eq!(title_stem(nfd), "Café_de_París");
    }

    #[test]
    fn truncates_to_80_chars_on_grapheme_boundaries() {
        // 1. Emoji with skin-tone modifier + ZWJ (4 chars in 1 grapheme: 👩🏽‍🔬).
        let emoji = "\u{1F469}\u{1F3FD}\u{200D}\u{1F52C}";
        assert_eq!(emoji.chars().count(), 4);
        assert_eq!(emoji.graphemes(true).count(), 1);
        let input = format!("{}{}", "a".repeat(78), emoji);
        let out = title_stem(&input);
        assert_eq!(out, "a".repeat(78));
        assert!(out.chars().count() <= MAX_NAME_CHARS);

        // 2. Combining accent that does not compose in NFC (q + combining acute = 2 chars, 1 grapheme).
        let uncomposed = "q\u{0301}";
        assert_eq!(uncomposed.nfc().count(), 2);
        assert_eq!(uncomposed.graphemes(true).count(), 1);
        let input = format!("{}{}", "a".repeat(79), uncomposed);
        let out = title_stem(&input);
        assert_eq!(out, "a".repeat(79));
        assert!(!out.ends_with('q'));

        // 3. Long CJK name (90 chars -> 80 chars).
        let cjk = "漢".repeat(90);
        let out = title_stem(&cjk);
        assert_eq!(out.chars().count(), 80);
        assert_eq!(out, "漢".repeat(80));

        // 4. Author with _et_al stays within 80 chars.
        let long_author = AuthorName::literal("a".repeat(95));
        let folder = author_folder(&[long_author, AuthorName::literal("Second")]);
        assert!(folder.chars().count() <= MAX_NAME_CHARS);
        assert!(folder.ends_with("_et_al"));
    }

    #[test]
    fn windows_device_names_are_prefixed_with_underscore() {
        for name in [
            "CON", "con", "PRN", "AUX", "NUL", "COM1", "COM9", "LPT1", "LPT9", "COM¹", "COM²",
            "COM³", "LPT¹", "LPT²", "LPT³", "com²", "lpt³",
        ] {
            assert_eq!(
                title_stem(name),
                format!("_{name}"),
                "expected underscore prefix for {name}"
            );
            assert_eq!(
                author_folder(&[AuthorName::literal(name)]),
                format!("_{name}"),
                "expected underscore prefix for author {name}"
            );
            let first = candidates(name, None, None).next().unwrap();
            assert_eq!(first, format!("_{name}.epub"));
        }
        // Device name with extension in raw input (`.` is stripped, so `CON.txt` -> `CONtxt`,
        // while `is_windows_device_name` directly also recognizes dotted forms).
        assert!(is_windows_device_name("CON.txt"));
        assert!(is_windows_device_name("COM1.epub"));
        assert!(is_windows_device_name("LPT².epub"));
        assert!(!is_windows_device_name("COM0"));
        assert!(!is_windows_device_name("CONSOLE"));
    }

    #[test]
    fn collision_sequence_with_and_without_year_and_edition_respects_cap() {
        // Without year or edition.
        let plain: Vec<_> = candidates("Along the Estuary", None, None)
            .take(4)
            .collect();
        assert_eq!(
            plain,
            vec![
                "Along_the_Estuary.epub",
                "Along_the_Estuary_2.epub",
                "Along_the_Estuary_3.epub",
                "Along_the_Estuary_4.epub",
            ]
        );

        // Edition without year.
        let ed_only: Vec<_> = candidates("Along the Estuary", None, Some("Revised"))
            .take(4)
            .collect();
        assert_eq!(
            ed_only,
            vec![
                "Along_the_Estuary.epub",
                "Along_the_Estuary_Revised.epub",
                "Along_the_Estuary_2.epub",
                "Along_the_Estuary_3.epub",
            ]
        );

        // Year without edition.
        let year_only: Vec<_> = candidates("Along the Estuary", Some(2019), None)
            .take(4)
            .collect();
        assert_eq!(
            year_only,
            vec![
                "Along_the_Estuary.epub",
                "Along_the_Estuary_2019.epub",
                "Along_the_Estuary_2019_2.epub",
                "Along_the_Estuary_2019_3.epub",
            ]
        );

        // Very long title stays within 80 chars before `.epub` on every candidate.
        let long_title = "a".repeat(100);
        for item in candidates(&long_title, Some(2019), Some("2nd ed.")).take(5) {
            let stem_part = item.strip_suffix(".epub").unwrap();
            assert!(
                stem_part.chars().count() <= MAX_NAME_CHARS,
                "{item} exceeded cap"
            );
        }
    }
}
