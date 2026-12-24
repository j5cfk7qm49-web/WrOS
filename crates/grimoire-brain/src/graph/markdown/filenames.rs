//! Readable Markdown filenames with deterministic collision handling and stable
//! item anchor identifiers.

use std::collections::BTreeSet;

use crate::model::NodeId;

/// Reserved top-level filenames (lowercase) that ordinary pages never claim.
const RESERVED_FILENAMES: &[&str] = &["index.md", "unfiled.md"];

/// Windows / cross-platform reserved base stems (lowercase).
const RESERVED_STEMS: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

const MAX_SLUG_LEN: usize = 64;

/// Stable HTML anchor identifier for any Brain item.
///
/// Uses `NodeId::external_id()` directly so anchors stay unchanged across
/// renames, moves, and filename disambiguation.
pub fn anchor_id(id: NodeId) -> String {
    id.external_id()
}

/// Deterministic filename allocator for a single Markdown export.
///
/// Tracks allocated filenames case-insensitively so exports stay collision-free
/// even on case-insensitive filesystems (macOS, Windows, FAT/exFAT).
#[derive(Debug, Default)]
pub struct FilenameAllocator {
    used_lower: BTreeSet<String>,
}

impl FilenameAllocator {
    pub fn new() -> Self {
        let mut used_lower = BTreeSet::new();
        for reserved in RESERVED_FILENAMES {
            used_lower.insert((*reserved).to_owned());
        }
        Self { used_lower }
    }

    /// Allocate a readable, unique `.md` filename for a root page.
    pub fn allocate_page(&mut self, id: NodeId, heading: &str) -> String {
        let external = id.external_id();
        let stem = slug_for_page(id, heading);
        let candidate = if stem.is_empty() || is_reserved_stem(&stem) {
            format!("{external}.md")
        } else {
            format!("{stem}.md")
        };

        let lower = candidate.to_ascii_lowercase();
        if self.used_lower.insert(lower) {
            return candidate;
        }

        // Collision: append the globally unique external ID.
        let disambiguated = if stem.is_empty() || is_reserved_stem(&stem) {
            format!("{external}.md")
        } else {
            format!("{stem}-{external}.md")
        };
        let lower_disambiguated = disambiguated.to_ascii_lowercase();
        if self.used_lower.insert(lower_disambiguated) {
            return disambiguated;
        }

        // Defensive fallback (should be unreachable because external_id is unique).
        let mut suffix = 2usize;
        loop {
            let fallback = format!("{external}-{suffix}.md");
            if self.used_lower.insert(fallback.to_ascii_lowercase()) {
                return fallback;
            }
            suffix += 1;
        }
    }
}

fn slug_for_page(id: NodeId, heading: &str) -> String {
    match id {
        NodeId::Today(date) => date.to_string(),
        NodeId::Builtin(tag) if heading.trim().is_empty() => slugify(tag.name()),
        _ => slugify(heading),
    }
}

fn is_reserved_stem(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    lower == "index" || lower == "unfiled" || RESERVED_STEMS.contains(&lower.as_str())
}

/// Convert a heading into a clean, ASCII-safe lowercase filename slug.
pub fn slugify(input: &str) -> String {
    let first_line = input
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let mut out = String::new();
    let mut prev_dash = false;

    for ch in first_line.chars() {
        if out.len() >= MAX_SLUG_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }

    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Sanitize an item title for use inside Markdown link brackets `[...]`.
pub fn sanitize_link_label(label: &str) -> String {
    let first_line = label
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    first_line
        .replace('\\', r"\\")
        .replace('[', r"\[")
        .replace(']', r"\]")
        .replace('\r', "")
        .replace('\n', " ")
}

#[cfg(test)]
mod rc36_tests {
    use super::*;

    #[test]
    fn rc36_cr250_067() {
        assert_eq!(sanitize_link_label("Path\\"), "Path\\\\");
        assert_eq!(sanitize_link_label("[a]"), r"\[a\]");
        assert_eq!(sanitize_link_label("a\\[b]\\"), "a\\\\\\[b\\]\\\\");
    }
}
