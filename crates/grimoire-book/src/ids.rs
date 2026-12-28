//! Which paragraph is which, after the words around it changed.
//!
//! A paragraph is a run of lines with something on them. Its ID is a mark on
//! the last line end before it. The ID belongs to the words: when a text
//! changes, each paragraph takes the ID that most of its surviving words had.

use similar::{Algorithm, DiffOp, capture_diff_slices};
use std::collections::{BTreeMap, HashSet};

/// The paragraphs of a text, as places in its letters.
pub fn spans(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    let mut i = 0;
    while i <= chars.len() {
        let end = chars[i..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(chars.len(), |n| i + n);
        if chars[i..end].iter().all(|c| c.is_whitespace()) {
            out.extend(open.take());
        } else {
            open = Some((open.map_or(i, |p| p.0), end));
        }
        i = end + 1;
    }
    out.extend(open);
    out
}

/// One change to a text: at a letter of the old one, so many go and these come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub gone: usize,
    pub come: String,
}

/// Words, spaces and signs, each by itself: what an edit is made of.
fn pieces(chars: &[char]) -> Vec<&[char]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let word = chars[i].is_alphanumeric();
        let len = if word {
            chars[i..]
                .iter()
                .take_while(|c| c.is_alphanumeric())
                .count()
        } else {
            1
        };
        out.push(&chars[i..i + len]);
        i += len;
    }
    out
}

/// How `old` becomes `new`, by whole paragraphs first and by words in those
/// that differ. Edits come in the order of the text.
pub fn edits(old: &[char], new: &[char]) -> Vec<Edit> {
    let lines = |c: &[char]| -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut start = 0;
        for (i, &c) in c.iter().enumerate() {
            if c == '\n' {
                out.push((start, i + 1));
                start = i + 1;
            }
        }
        if start < c.len() {
            out.push((start, c.len()));
        }
        out
    };
    let (a, b) = (lines(old), lines(new));
    let slice = |c: &[char], l: &[(usize, usize)]| -> Vec<String> {
        l.iter().map(|&(s, e)| c[s..e].iter().collect()).collect()
    };
    let place = |l: &[(usize, usize)], i: usize, len: usize| l.get(i).map_or(len, |p| p.0);
    let mut out = Vec::new();
    for op in capture_diff_slices(Algorithm::Patience, &slice(old, &a), &slice(new, &b)) {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (was, now) = (op.old_range(), op.new_range());
        let (s, e) = (
            place(&a, was.start, old.len()),
            place(&a, was.end, old.len()),
        );
        let (ns, ne) = (
            place(&b, now.start, new.len()),
            place(&b, now.end, new.len()),
        );
        let (x, y) = (pieces(&old[s..e]), pieces(&new[ns..ne]));
        let mut at = s;
        for op in capture_diff_slices(Algorithm::Myers, &x, &y) {
            let gone: usize = x[op.old_range()].iter().map(|p| p.len()).sum();
            if !matches!(op, DiffOp::Equal { .. }) {
                out.push(Edit {
                    at,
                    gone,
                    come: y[op.new_range()].iter().flat_map(|p| p.iter()).collect(),
                });
            }
            at += gone;
        }
    }
    out
}

/// The ID of each paragraph of `new`: the one most of its words had in `old`.
/// None where nothing of an old paragraph is left in it.
pub fn follow(
    old: &[char],
    old_ids: &[(usize, usize, String)],
    new: &[char],
    edits: &[Edit],
) -> Vec<Option<String>> {
    // Whose each letter is, and whether it is one that says something.
    let mut owner: Vec<Option<usize>> = vec![None; old.len()];
    for (k, (s, e, _)) in old_ids.iter().enumerate() {
        for i in *s..*e {
            if old[i].is_alphanumeric() {
                owner[i] = Some(k);
            }
        }
    }
    let mut now: Vec<Option<usize>> = Vec::with_capacity(new.len());
    let mut from = 0;
    for e in edits {
        now.extend_from_slice(&owner[from..e.at]);
        now.extend(std::iter::repeat_n(None, e.come.chars().count()));
        from = e.at + e.gone;
    }
    now.extend_from_slice(&owner[from..]);

    let new_spans = spans(new);
    let letters = |c: &[char]| c.iter().filter(|c| c.is_alphanumeric()).count();
    let mut found: Vec<(usize, usize, usize)> = Vec::new();
    for (p, &(s, e)) in new_spans.iter().enumerate() {
        let mut count: BTreeMap<usize, usize> = BTreeMap::new();
        for k in now[s..e].iter().flatten() {
            *count.entry(*k).or_default() += 1;
        }
        let here = letters(&new[s..e]);
        for (k, n) in count {
            let (os, oe, _) = old_ids[k];
            // A different scene can share most of the letters of a marker.
            let marker = |p: &[char]| {
                p.starts_with(&['#', 's', 'c', 'e', 'n', 'e', '(', '"']) && p.ends_with(&['"', ')'])
            };
            if old[os..oe] != new[s..e] && (marker(&old[os..oe]) || marker(&new[s..e])) {
                continue;
            }
            // A few words in common don't make it the same paragraph.
            if n * 4 >= here.min(letters(&old[os..oe])) {
                found.push((n, p, k));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out: Vec<Option<String>> = vec![None; new_spans.len()];
    let mut used = HashSet::new();
    for (_, p, k) in found {
        let id = &old_ids[k].2;
        if out[p].is_none() && !id.is_empty() && !used.contains(id) {
            used.insert(id.clone());
            out[p] = Some(id.clone());
        }
    }
    // A paragraph with no letters at all (`#scene-break("#")` has some) keeps
    // its ID while it stands in the same place in the same words.
    for (p, &(s, e)) in new_spans.iter().enumerate() {
        if out[p].is_none() && letters(&new[s..e]) == 0 {
            let same = old_ids
                .iter()
                .find(|(os, oe, id)| old[*os..*oe] == new[s..e] && !used.contains(id));
            if let Some((_, _, id)) = same.filter(|o| !o.2.is_empty()) {
                used.insert(id.clone());
                out[p] = Some(id.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    /// The paragraphs of `old` have IDs A, B, C; which ones does `new` have?
    fn after(old: &str, new: &str) -> String {
        let (o, n) = (chars(old), chars(new));
        let ids: Vec<_> = spans(&o)
            .into_iter()
            .zip('A'..)
            .map(|((s, e), id)| (s, e, id.to_string()))
            .collect();
        let edits = edits(&o, &n);
        let mut built = o.clone();
        for e in edits.iter().rev() {
            built.splice(e.at..e.at + e.gone, e.come.chars());
        }
        assert_eq!(built, n, "the edits make the new text");
        follow(&o, &ids, &n, &edits)
            .into_iter()
            .map(|id| id.unwrap_or_else(|| "?".into()))
            .collect()
    }

    const OLD: &str =
        "\n\nThe rain came in the night.\n\nWren shut the door.\n\nNobody slept at all.";

    #[test]
    fn a_paragraph_is_a_run_of_lines() {
        let c = chars("\n\nOne\ntwo\n \n\nThree\n");
        assert_eq!(spans(&c), [(2, 9), (13, 18)]);
        assert!(spans(&chars("\n \n")).is_empty());
    }

    #[test]
    fn an_id_stays_with_its_words() {
        let same = |new: &str| after(OLD, new);
        assert_eq!(same(OLD), "ABC");
        // Typed into, and joined with the next.
        assert_eq!(same(&OLD.replace("shut", "slowly shut")), "ABC");
        assert_eq!(same(&OLD.replace("night.\n\nWren", "night. Wren")), "AC");
        // One more at the start, in the middle, at the end.
        assert_eq!(same(&format!("\n\nA new first line here.{OLD}")), "?ABC");
        assert_eq!(
            same(&OLD.replace("\n\nWren", "\n\nSomething else happened.\n\nWren")),
            "A?BC"
        );
        // Split: the longer half keeps it.
        assert_eq!(
            same(&OLD.replace("rain came in", "rain\n\ncame in")),
            "?ABC"
        );
        // Swapped: the one that moved is found again by `Book::write_texts`.
        assert_eq!(
            same("\n\nWren shut the door.\n\nThe rain came in the night.\n\nNobody slept at all."),
            "?AC"
        );
        // Gone, and written over.
        assert_eq!(
            same("\n\nThe rain came in the night.\n\nNobody slept at all."),
            "AC"
        );
        assert_eq!(
            same(&OLD.replace("Wren shut the door.", "Quiet, everywhere.")),
            "A?C"
        );
    }

    #[test]
    fn a_break_with_no_letters_keeps_its_id() {
        assert_eq!(
            after(
                "\n\nOne here.\n\n***\n\nTwo.",
                "\n\nOne there, here.\n\n***\n\nTwo."
            ),
            "ABC"
        );
    }

    #[test]
    fn r3_the_surviving_dots_keep_their_id() {
        assert_eq!(after("\n\n...\n\nAlpha\n\n...", "\n\nAlpha\n\n..."), "BC");
    }
}
