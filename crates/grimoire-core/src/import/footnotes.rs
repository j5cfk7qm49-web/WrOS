//! The footnotes of a Markdown draft. A draft often keeps them all at its end, or at the end of
//! each chapter. WrOS looks for a note in the scene that has its mark, so each goes there.

use super::{Block, Draft, HashMap, HashSet, Result, within_limit};
use crate::footnotes::{FootnoteAnalysis, analyze_footnotes, normalize};
use std::collections::VecDeque;
use std::fmt::Write;
use std::ops::Range;

/// One note, where the draft has it.
struct Note {
    label: String,
    at: Range<usize>,
    /// The notes it mentions itself, and where in its text.
    marks: Vec<(String, Range<usize>)>,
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
                Some(note) if note.at.contains(&mark.offset) => {
                    let start = note.at.start;
                    let at = mark.offset - start..mark.end_offset - start;
                    note.marks.push((label, at));
                }
                _ => page.marks.push(label),
            }
        }
        page
    }
}

/// A note: its page, and which one of that page's.
type Place = (usize, usize);

/// What the notes are called on one page.
#[derive(Default)]
struct Names {
    /// What each label on it stands for. None: no note has that label.
    taken: HashMap<String, Option<Place>>,
    /// The notes that came to it under another label.
    new: HashMap<Place, String>,
    /// The last number given to a label.
    last: HashMap<String, usize>,
}

impl Names {
    /// The label of `note` here, which is `label` unless that's another note's.
    fn of(&mut self, note: Place, label: &str) -> String {
        if let Some(new) = self.new.get(&note) {
            return new.clone();
        }
        if *self.taken.entry(label.to_string()).or_insert(Some(note)) == Some(note) {
            return label.to_string();
        }
        let last = self.last.entry(label.to_string()).or_insert(1);
        let new = loop {
            *last += 1;
            let new = format!("{label}-{last}");
            if !self.taken.contains_key(&new) {
                break new;
            }
        };
        self.taken.insert(new.clone(), Some(note));
        self.new.insert(note, new.clone());
        new
    }
}

/// Every note goes with the scenes that have its mark. Where a draft counts from 1 again in each
/// chapter, that's the chapter's own, or else the next one of that name. One without a mark stays
/// where it is, and so do the notes it mentions. A note that goes elsewhere still mentions the
/// same notes, so one gets another label where its own stands for something else.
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
    let mut places: HashMap<String, Vec<Place>> = HashMap::new();
    for (p, page) in pages.iter().enumerate() {
        for (n, note) in page.notes.iter().enumerate().filter(|(_, n)| n.whole) {
            places.entry(note.label.clone()).or_default().push((p, n));
        }
    }
    let own: Vec<HashMap<String, usize>> = (pages.iter())
        .map(|page| {
            let mut own = HashMap::new();
            for (n, note) in page.notes.iter().enumerate() {
                own.entry(note.label.clone()).or_insert(n);
            }
            own
        })
        .collect();
    // The note that a mark on page `p` stands for.
    let find = |p: usize, label: &str| -> Option<Place> {
        if let Some(&n) = own[p].get(label) {
            return Some((p, n));
        }
        let all = places.get(label)?;
        let (above, below) = all.split_at(all.partition_point(|&(at, _)| at < p));
        let same = |place: &&Place| chapter[place.0] == chapter[p];
        (below.first().filter(same))
            .or_else(|| above.last().filter(same))
            .or_else(|| below.first())
            .or_else(|| above.last())
            .copied()
    };
    // What stands on a page already keeps its label.
    let mut names: Vec<Names> = (pages.iter().enumerate())
        .map(|(p, page)| {
            let marks = page.notes.iter().flat_map(|n| &n.marks).map(|(l, _)| l);
            let labels = page.notes.iter().map(|n| &n.label).chain(marks);
            Names {
                taken: (labels.chain(&page.marks))
                    .map(|label| (label.clone(), find(p, label)))
                    .collect(),
                ..Names::default()
            }
        })
        .collect();
    // A note that several scenes have is written again in each, so this has a limit of its own.
    let mut written = texts.iter().map(|t| t.len()).sum();
    let mut coming: Vec<Vec<String>> = vec![Vec::new(); pages.len()];
    let mut wanted: Vec<VecDeque<Place>> = (pages.iter().enumerate())
        .map(|(p, page)| page.marks.iter().filter_map(|l| find(p, l)).collect())
        .collect();
    let mut seen = vec![HashSet::new(); pages.len()];
    loop {
        for p in 0..pages.len() {
            while let Some((from, n)) = wanted[p].pop_front() {
                if !seen[p].insert((from, n)) {
                    continue;
                }
                let marks: Vec<Option<Place>> = (pages[from].notes[n].marks.iter())
                    .map(|(label, _)| find(from, label))
                    .collect();
                // One that can't leave its page stays there.
                let comes = |&&(q, n): &&Place| q == p || pages[q].notes[n].whole;
                wanted[p].extend(marks.iter().flatten().filter(comes));
                if from == p {
                    pages[from].notes[n].used_here = true;
                    continue;
                }
                pages[from].notes[n].used_elsewhere = true;
                let note = &pages[from].notes[n];
                let words = &texts[from][note.at.clone()];
                let mut moved = String::new();
                let mut read = 0;
                let mut call = |at: Range<usize>, place: Place, label: &str| {
                    let name = match place.0 == p {
                        true => label.to_string(),
                        false => names[p].of(place, label),
                    };
                    if name != label {
                        moved.push_str(&words[read..at.start]);
                        let _ = write!(moved, "[^{name}]");
                        read = at.end;
                    }
                };
                call(
                    0..words.find("]:").map_or(0, |at| at + 1),
                    (from, n),
                    &note.label,
                );
                for ((label, at), place) in note.marks.iter().zip(marks) {
                    if let Some(place) = place {
                        call(at.clone(), place, label);
                    }
                }
                moved.push_str(&words[read..]);
                within_limit(&mut written, moved.len() + 2)?;
                coming[p].push(moved);
            }
        }
        // Those that nobody asked for stay, with what they mention. First the ones that no other
        // mentions. Of a few that mention only each other, the first has the rest.
        let stay: Vec<Place> = (pages.iter().enumerate())
            .flat_map(|(p, page)| (0..page.notes.len()).map(move |n| (p, n)))
            .filter(|&(p, n)| !pages[p].notes[n].used_here && !pages[p].notes[n].used_elsewhere)
            .collect();
        let mentioned = |p: usize, (from, n): Place| {
            let marks = pages[from].notes[n].marks.iter();
            marks
                .filter_map(move |(label, _)| find(from, label))
                .filter(move |&place| place != (from, n))
                .filter(|&(q, n)| q == p || pages[q].notes[n].whole)
                .collect::<Vec<_>>()
        };
        let under: HashSet<Place> = stay.iter().flat_map(|&at| mentioned(at.0, at)).collect();
        let (under, first): (Vec<_>, Vec<_>) = stay.iter().partition(|at| under.contains(at));
        let mut has: HashSet<Place> = HashSet::new();
        for at in first.into_iter().chain(under) {
            if has.contains(&at) {
                continue;
            }
            wanted[at.0].push_back(at);
            let mut next = vec![at];
            while let Some(note) = next.pop() {
                if has.insert(note) {
                    next.extend(mentioned(at.0, note));
                }
            }
        }
        if wanted.iter().all(VecDeque::is_empty) {
            break;
        }
    }
    // The scenes that had nothing but the notes of others.
    let mut emptied = vec![false; texts.len()];
    for (((text, page), coming), emptied) in
        (texts.iter_mut().zip(&pages).zip(coming)).zip(&mut emptied)
    {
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
        *emptied = text.is_empty();
    }
    // Without a name of its own such a scene goes, and those below it count on from the one above.
    let mut emptied = emptied.into_iter().skip(1);
    for chapter in draft.shape.parts.iter_mut().flat_map(|p| &mut p.chapters) {
        let (mut was, mut is) = (0, 0);
        chapter.scenes.retain_mut(|scene| {
            was += 1;
            let counted = scene.title == crate::manuscript::numbered("Scene", was);
            if emptied.next() == Some(true) && counted {
                return false;
            }
            is += 1;
            if counted && is < was {
                scene.title = crate::manuscript::numbered("Scene", is);
            }
            true
        });
    }
    Ok(())
}

/// A heading's words, and the marks of the notes on it. A heading becomes a name in the outline,
/// so they stand under it, as they do for a Word file.
pub(super) fn off_the_heading(text: &str, notes: &HashSet<String>) -> (String, Option<Block>) {
    let (mut name, mut labels, mut from) = (String::new(), Vec::new(), 0);
    if !notes.is_empty() && text.contains("[^") {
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
