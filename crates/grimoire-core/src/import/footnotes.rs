//! The footnotes of a Markdown draft. A draft often keeps them all at its end, or at the end of
//! each chapter. WrOS looks for a note in the scene that has its mark, so each goes there.

use super::{Block, Draft, HashMap, HashSet, Result, within_limit};
use crate::footnotes::{FootnoteAnalysis, analyze_footnotes, normalize};
use std::collections::VecDeque;
use std::ops::Range;

/// One note, where the draft has it.
struct Note {
    label: String,
    at: Range<usize>,
    /// The notes it mentions itself.
    marks: Vec<String>,
    /// It can go elsewhere without taking a part of anything else along.
    whole: bool,
    used_here: bool,
    used_elsewhere: bool,
}

/// What one scene has, or the words before the first chapter.
struct Page {
    /// The marks in its text, by label.
    marks: Vec<String>,
    notes: Vec<Note>,
}

impl Page {
    fn of(text: &str) -> Page {
        let FootnoteAnalysis {
            references,
            definition_ranges,
            ..
        } = analyze_footnotes(text);
        let comments = crate::notes::note_ranges(text);
        let mut page = Page {
            marks: Vec::new(),
            notes: Vec::new(),
        };
        for (label, at) in definition_ranges {
            let at = at.start..at.start + text[at].trim_end().len();
            // Half a comment can't go, and neither can a note in a quotation.
            let parted = comments.iter().any(|&(from, to)| {
                from < at.end && to > at.start && (from < at.start || to > at.end)
            });
            page.notes.push(Note {
                label,
                whole: !parted && (at.start == 0 || text.as_bytes()[at.start - 1] == b'\n'),
                at,
                marks: Vec::new(),
                used_here: false,
                used_elsewhere: false,
            });
        }
        page.notes.sort_by_key(|n| n.at.start);
        for mark in references {
            let label = normalize(&mark.label);
            let above = page.notes.partition_point(|n| n.at.start <= mark.offset);
            match page.notes[..above].last_mut() {
                Some(note) if note.at.contains(&mark.offset) => note.marks.push(label),
                _ => page.marks.push(label),
            }
        }
        page
    }
}

/// Every note goes with the scenes that have its mark. Where a draft counts from 1 again in each
/// chapter, that's the chapter's own, or else the next one of that name. One without a mark stays
/// where it is, and so do the notes it mentions.
pub(super) fn go_with_their_scenes(draft: &mut Draft) -> Result<()> {
    // Which chapter each page is in. The words before the first have a number of their own.
    let chapters = draft.shape.parts.iter().flat_map(|p| &p.chapters);
    let chapter: Vec<usize> = std::iter::once(0)
        .chain(
            (1..)
                .zip(chapters)
                .flat_map(|(n, c)| vec![n; c.scenes.len()]),
        )
        .collect();
    let scenes = (draft.shape.parts.iter_mut())
        .flat_map(|p| &mut p.chapters)
        .flat_map(|c| &mut c.scenes)
        .map(|s| &mut s.body);
    let mut texts: Vec<&mut String> = std::iter::once(&mut draft.before).chain(scenes).collect();
    let mut pages: Vec<Page> = texts.iter().map(|t| Page::of(t)).collect();
    let mut places: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (p, page) in pages.iter().enumerate() {
        for (n, note) in page.notes.iter().enumerate().filter(|(_, n)| n.whole) {
            places.entry(note.label.clone()).or_default().push((p, n));
        }
    }
    // A note that several scenes have is written again in each, so this has a limit of its own.
    let mut written = texts.iter().map(|t| t.len()).sum();
    let mut coming: Vec<Vec<String>> = vec![Vec::new(); pages.len()];
    let mut wanted: Vec<VecDeque<String>> = (pages.iter_mut())
        .map(|page| std::mem::take(&mut page.marks).into())
        .collect();
    let mut seen = vec![HashSet::new(); pages.len()];
    loop {
        for p in 0..pages.len() {
            let mut here = HashMap::new();
            for (n, note) in pages[p].notes.iter().enumerate() {
                here.entry(note.label.clone()).or_insert((p, n));
            }
            while let Some(label) = wanted[p].pop_front() {
                if seen[p].contains(&label) {
                    continue;
                }
                let place = here.get(&label).copied().or_else(|| {
                    let all = places.get(&label)?;
                    let (above, below) = all.split_at(all.partition_point(|&(at, _)| at < p));
                    let own = |place: &&(usize, usize)| chapter[place.0] == chapter[p];
                    (below.first().filter(own))
                        .or_else(|| above.last().filter(own))
                        .or_else(|| below.first())
                        .or_else(|| above.last())
                        .copied()
                });
                if let Some((from, n)) = place {
                    let note = &mut pages[from].notes[n];
                    if from == p {
                        note.used_here = true;
                    } else {
                        note.used_elsewhere = true;
                        let words = &texts[from][note.at.clone()];
                        within_limit(&mut written, words.len() + 2)?;
                        coming[p].push(words.to_string());
                    }
                    wanted[p].extend(note.marks.iter().cloned());
                }
                seen[p].insert(label);
            }
        }
        // Those that nobody asked for stay, with what they mention.
        for (page, wanted) in pages.iter_mut().zip(&mut wanted) {
            let stay = |n: &&mut Note| !n.used_here && !n.used_elsewhere;
            for note in page.notes.iter_mut().filter(stay) {
                note.used_here = true;
                wanted.extend(note.marks.iter().cloned());
            }
        }
        if wanted.iter().all(VecDeque::is_empty) {
            break;
        }
    }
    for ((text, page), coming) in texts.iter_mut().zip(&pages).zip(coming) {
        let gone = |n: &&Note| n.used_elsewhere && !n.used_here;
        if coming.is_empty() && !page.notes.iter().any(|n| gone(&n)) {
            continue;
        }
        let mut left = Vec::new();
        let mut from = 0;
        for note in page.notes.iter().filter(gone) {
            left.push(&text[from..note.at.start]);
            from = note.at.end;
        }
        left.push(&text[from..]);
        let mut left: Vec<&str> = left.iter().map(|t| t.trim_matches('\n')).collect();
        left.extend(coming.iter().map(String::as_str));
        left.retain(|t| !t.trim().is_empty());
        **text = left.join("\n\n");
    }
    // A scene that had nothing but the notes of the others.
    for chapter in draft.shape.parts.iter_mut().flat_map(|p| &mut p.chapters) {
        let n = chapter.scenes.len();
        if chapter.scenes.last().is_some_and(|s| {
            s.body.is_empty() && s.title == crate::manuscript::numbered("Scene", n)
        }) {
            chapter.scenes.pop();
        }
    }
    Ok(())
}

/// A heading's words, and the marks of the notes on it. A heading becomes a name in the outline,
/// so they stand under it, as they do for a Word file.
pub(super) fn off_the_heading(text: &str, notes: &HashSet<String>) -> (String, Option<Block>) {
    let (mut name, mut labels, mut from) = (String::new(), Vec::new(), 0);
    if !notes.is_empty() {
        for mark in analyze_footnotes(text).references {
            if notes.contains(&normalize(&mark.label)) {
                name.push_str(&text[from..mark.offset]);
                from = mark.end_offset;
                labels.push(mark.label);
            }
        }
    }
    name.push_str(&text[from..]);
    let marks: Vec<_> = labels.iter().map(|l| format!("[^{l}]")).collect();
    let marks = (!labels.is_empty()).then(|| Block::HeadingNote(marks.join(" "), labels));
    (name, marks)
}
