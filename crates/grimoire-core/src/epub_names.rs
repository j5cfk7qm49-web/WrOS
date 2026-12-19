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
//!   before `.epub` and 255 bytes of UTF-8 per path component, cut on a grapheme boundary
//!   while leaving room for any suffix and `.epub`.

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

mod unicode;
pub(crate) use unicode::fold as fold_scalar;

/// Maximum characters per filed name (author folder, or title stem plus collision
/// suffix before `.epub`).
pub const MAX_NAME_CHARS: usize = 80;

/// Maximum UTF-8 bytes per filed path component (author folder, or title stem plus
/// collision suffix and `.epub`), matching the 255-byte limit of ext4, exFAT, and
/// most filesystems.
pub const MAX_COMPONENT_BYTES: usize = 255;

/// Maximum UTF-8 bytes for a title stem (including any collision suffix) before `.epub`.
const MAX_STEM_BYTES: usize = MAX_COMPONENT_BYTES - ".epub".len();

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
            // A comma marks the surname boundary, with or without a space after it.
            let cleaned = clean_base(&sort.replace(',', ", "));
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
        let family = self.family.as_deref().map(clean_base).unwrap_or_default();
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
            let cleaned = clean_base(literal);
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
    author_candidate(credits, None)
}

/// Numbered author folder for a name taken by an unrelated or ambiguous entry.
pub fn author_candidate(credits: &[AuthorName], number: Option<u32>) -> String {
    let mut usable = credits.iter().filter_map(AuthorName::cleaned_raw);
    let first = usable.next().unwrap_or_else(|| UNKNOWN_AUTHOR.to_owned());
    let multiple = if usable.next().is_some() {
        "_et_al"
    } else {
        ""
    };
    let suffix = number.map_or_else(|| multiple.to_owned(), |n| format!("{multiple}_{n}"));
    finalize_name(
        &first,
        &suffix,
        MAX_NAME_CHARS,
        MAX_COMPONENT_BYTES,
        UNKNOWN_AUTHOR,
    )
}

/// Build the cleaned title stem (without `.epub`), falling back to [`UNTITLED`].
pub fn title_stem(title: &str) -> String {
    let cleaned = clean_base(title);
    finalize_name(&cleaned, "", MAX_NAME_CHARS, MAX_STEM_BYTES, UNTITLED)
}

/// Yield the collision candidate filenames (`<Title>.epub`, `<Title>_<year>.epub`,
/// `<Title>_<year>_<edition>.epub` or `<Title>_<edition>.epub`, then `_2`, `_3`, ...),
/// each staying within [`MAX_NAME_CHARS`] before `.epub`. Supply the confirmed title.
pub fn candidates(
    title: &str,
    year: Option<i32>,
    edition: Option<&str>,
) -> impl Iterator<Item = String> {
    let base = clean_base(title);
    let edition = edition
        .map(clean_component)
        .filter(|cleaned| !cleaned.is_empty());

    let mut initial = Vec::with_capacity(3);
    initial.push(format!(
        "{}.epub",
        finalize_name(&base, "", MAX_NAME_CHARS, MAX_STEM_BYTES, UNTITLED)
    ));

    let year_suffix = year.map(|y| format!("_{y}"));
    if let Some(ys) = &year_suffix {
        let candidate = format!(
            "{}.epub",
            finalize_name(&base, ys, MAX_NAME_CHARS, MAX_STEM_BYTES, UNTITLED)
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
            finalize_name(&base, &suffix, MAX_NAME_CHARS, MAX_STEM_BYTES, UNTITLED)
        );
        if !initial.contains(&candidate) {
            initial.push(candidate);
        }
    }

    CandidateIter {
        base,
        year_suffix,
        initial: initial.into_iter(),
        next_number: Some(2),
    }
}

struct CandidateIter {
    base: String,
    year_suffix: Option<String>,
    initial: std::vec::IntoIter<String>,
    next_number: Option<u64>,
}

impl Iterator for CandidateIter {
    type Item = String;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(item) = self.initial.next() {
            return Some(item);
        }
        let n = self.next_number?;
        self.next_number = n.checked_add(1);
        let suffix = match &self.year_suffix {
            Some(ys) => format!("{ys}_{n}"),
            None => format!("_{n}"),
        };
        Some(format!(
            "{}.epub",
            finalize_name(
                &self.base,
                &suffix,
                MAX_NAME_CHARS,
                MAX_STEM_BYTES,
                UNTITLED
            )
        ))
    }
}

/// Comparison key for an existing or proposed file or directory name.
/// Unicode 16.0.0 full default case folding (`CaseFolding.txt` status `C` + `F`,
/// locale-independent) followed by NFC normalization.
pub(crate) fn fold_case(s: &str) -> String {
    let mut folded = String::with_capacity(s.len());
    for ch in s.chars() {
        unicode::fold(ch, &mut folded);
    }
    folded.nfc().collect()
}

pub fn collision_key(name: &str) -> String {
    let mut folded = String::with_capacity(name.len());
    for ch in name.nfkc() {
        unicode::fold(ch, &mut folded);
    }
    folded.nfkc().collect()
}

fn clean_base(input: &str) -> String {
    let cleaned = clean_component(input);
    if input
        .split_once('.')
        .is_some_and(|(stem, _)| is_windows_device_name(&clean_component(stem)))
    {
        format!("_{cleaned}")
    } else {
        cleaned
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

    collapse_and_trim(&kept).nfc().collect()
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

fn finalize_name(
    cleaned_base: &str,
    suffix: &str,
    max_chars: usize,
    max_bytes: usize,
    fallback: &str,
) -> String {
    let base = if cleaned_base.is_empty() {
        fallback
    } else {
        cleaned_base
    };

    // A long edition label cannot consume the filename's title. If the first
    // title grapheme alone will not fit with the suffix, leave room for a fallback.
    let suffix = truncate_graphemes(
        suffix,
        max_chars - fallback.chars().count(),
        max_bytes - fallback.len(),
    );
    let suffix = suffix.trim_end_matches(['_', '-']);
    let head = truncate_graphemes(
        base,
        max_chars - suffix.chars().count(),
        max_bytes - suffix.len(),
    );
    let head = head.trim_end_matches(['_', '-']);
    let head = if head.is_empty() { fallback } else { head };
    let mut combined = format!("{head}{suffix}");

    if is_windows_device_name(&combined) {
        combined.insert(0, '_');
    }

    combined
}

/// Truncate `s` to at most `max_chars` Unicode scalar values and `max_bytes` UTF-8
/// bytes without ever cutting inside an extended grapheme cluster.
fn truncate_graphemes(s: &str, max_chars: usize, max_bytes: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for g in s.graphemes(true) {
        let g_len = g.chars().count();
        if count + g_len > max_chars || out.len() + g.len() > max_bytes {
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
            | '\u{2066}'..='\u{206F}'
    )
}

fn is_removed_char(ch: char) -> bool {
    matches!(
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
    ) || unicode::is_punctuation(ch)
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
    fn a_sort_name_comma_files_the_same_with_or_without_a_space() {
        let spaced = author_folder(&[AuthorName::with_sort_name("Rao, Mira")]);
        assert_eq!(spaced, "Rao_Mira");
        assert_eq!(
            author_folder(&[AuthorName::with_sort_name("Rao,Mira")]),
            spaced
        );
        assert_eq!(
            author_folder(&[AuthorName::with_sort_name("Rao Mira")]),
            spaced
        );
    }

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
        assert_eq!(title_stem("CON.txt"), "_CONtxt");
        assert_eq!(
            candidates("COM1.txt", None, None).next().unwrap(),
            "_COM1txt.epub"
        );
        assert_eq!(
            author_folder(&[AuthorName::literal("LPT².txt")]),
            "_LPT²txt"
        );
        assert!(!is_windows_device_name("COM0"));
        assert!(!is_windows_device_name("CONSOLE"));
    }

    #[test]
    fn strips_punctuation_across_scripts_and_recomposes_the_result() {
        assert_eq!(title_stem("a[\u{0301} ס־פר فصل، भाग।"), "á_ספר_فصل_भाग");
    }

    #[test]
    fn collision_keys_handle_equivalent_forms_and_full_case_folding() {
        for (a, b) in [
            ("Café.epub", "CAFE\u{301}.EPUB"),
            ("Ｓtraße", "STRASSE"),
            ("Σίσυφος", "ΣΊΣΥΦΟΣ"),
            ("ᎠᎡ", "ꭰꭱ"),
        ] {
            assert_eq!(collision_key(a), collision_key(b));
        }
        assert_ne!(collision_key("Cafe"), collision_key("Café"));
    }

    #[test]
    fn a_truncated_title_keeps_a_stem_with_an_edition_suffix() {
        let enormous_grapheme = format!("q{}", "\u{0301}".repeat(100));
        let files: Vec<_> = candidates(&enormous_grapheme, Some(2019), Some("Revised"))
            .take(3)
            .collect();
        assert_eq!(
            files,
            [
                "Untitled.epub",
                "Untitled_2019.epub",
                "Untitled_2019_Revised.epub"
            ]
        );
        let edition = candidates("Book", Some(2019), Some(&"改".repeat(100)))
            .nth(2)
            .unwrap();
        assert!(edition.starts_with("Book_2019_"));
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

    #[test]
    fn enforces_255_byte_utf8_cap_on_grapheme_boundaries() {
        // 1. 80 four-byte supplementary-plane letters (320 UTF-8 bytes) fit in 255 bytes.
        let four_byte = "\u{10400}".repeat(80);
        assert_eq!(four_byte.chars().count(), 80);
        assert_eq!(four_byte.len(), 320);

        let folder = author_folder(&[AuthorName::literal(four_byte.clone())]);
        assert!(folder.len() <= MAX_COMPONENT_BYTES);
        assert_eq!(folder.chars().count(), 63);
        assert_eq!(folder.len(), 252);

        let folder_et_al = author_folder(&[
            AuthorName::literal(four_byte.clone()),
            AuthorName::literal("Second"),
        ]);
        assert!(folder_et_al.len() <= MAX_COMPONENT_BYTES);
        assert!(folder_et_al.ends_with("_et_al"));
        assert_eq!(folder_et_al.len(), 254);

        let stem = title_stem(&four_byte);
        assert!(stem.len() + ".epub".len() <= MAX_COMPONENT_BYTES);
        assert_eq!(stem.chars().count(), 62);
        assert_eq!(stem.len(), 248);

        // 2. Long CJK title (3 bytes per char): 90 chars -> 80 chars (240 bytes + 5 = 245 <= 255),
        // and with a long CJK edition collision suffix stays within both 80 chars and 255 bytes.
        let long_cjk = "漢".repeat(90);
        let cjk_stem = title_stem(&long_cjk);
        assert_eq!(cjk_stem.chars().count(), 80);
        assert_eq!(cjk_stem.len(), 240);
        assert!(cjk_stem.len() + ".epub".len() <= MAX_COMPONENT_BYTES);

        for cand in candidates(&long_cjk, Some(2019), Some(&"改訂版".repeat(10))).take(4) {
            assert!(
                cand.len() <= MAX_COMPONENT_BYTES,
                "{cand} exceeded 255 bytes"
            );
            let s_part = cand.strip_suffix(".epub").unwrap();
            assert!(
                s_part.chars().count() <= MAX_NAME_CHARS,
                "{cand} exceeded 80 chars"
            );
        }

        // 3. Long name with combining marks: byte cap hits inside a multi-codepoint grapheme
        // (62 * 4 = 248 bytes + `q\u{0301}` = 3 bytes -> 251 > 250) and drops the whole grapheme.
        let combining_boundary = format!("{}q\u{0301}", "\u{10400}".repeat(62));
        assert_eq!(combining_boundary.chars().count(), 64);
        assert_eq!(combining_boundary.len(), 251);
        let trimmed = title_stem(&combining_boundary);
        assert_eq!(trimmed, "\u{10400}".repeat(62));
        assert!(!trimmed.ends_with('q'));
        assert!(trimmed.len() + ".epub".len() <= MAX_COMPONENT_BYTES);

        // 4. Longest collision suffix (year + long multi-byte edition, and year + large number)
        // stays at or under 255 bytes including `.epub`.
        let long_edition = "\u{10400}".repeat(70);
        let cands: Vec<_> = candidates(&four_byte, Some(-2147483648), Some(&long_edition))
            .take(5)
            .collect();
        assert_eq!(cands.len(), 5);
        for cand in &cands {
            assert!(cand.ends_with(".epub"));
            assert!(
                cand.len() <= MAX_COMPONENT_BYTES,
                "{cand} was {} bytes (> {MAX_COMPONENT_BYTES})",
                cand.len()
            );
            let stem_part = cand.strip_suffix(".epub").unwrap();
            assert!(
                stem_part.chars().count() <= MAX_NAME_CHARS,
                "{cand} exceeded {MAX_NAME_CHARS} chars"
            );
        }
        // Also verify numeric collision suffix at u64::MAX stays under 255 bytes.
        let max_num_suffix = format!("_{}_{}", i32::MIN, u64::MAX);
        let max_num_file = format!(
            "{}.epub",
            finalize_name(
                &four_byte,
                &max_num_suffix,
                MAX_NAME_CHARS,
                MAX_STEM_BYTES,
                UNTITLED
            )
        );
        assert!(max_num_file.len() <= MAX_COMPONENT_BYTES);
        assert!(max_num_file.ends_with(&format!("{max_num_suffix}.epub")));
    }
}
