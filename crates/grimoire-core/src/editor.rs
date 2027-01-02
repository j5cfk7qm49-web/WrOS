//! A small word-wrapping text buffer.
//!
//! Prose is stored as logical lines (a paragraph is one long line). The editor
//! lays those out into *visual* rows for a given width, and cursor movement is
//! visual — pressing Down inside a wrapped paragraph moves one screen row, not
//! one paragraph, which is the only behaviour that feels right for prose.

use crate::clean::{At, Look};
use crate::letters;
use crate::measure::{self, Counts, Mutation, Origin};
use numbering::Form;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod numbering;
mod shown;

/// Typing pauses longer than this start a new undo step.
const PAUSE: Duration = Duration::from_millis(1200);
/// Undo steps kept per scene. Each is a copy of the scene, and scenes are small.
const DEPTH: usize = 300;

/// What an edit was, for deciding where one undo step ends and the next begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    /// A letter, digit or punctuation mark.
    Letter,
    /// A space typed after a word: it belongs to that word's step.
    Space,
    Delete,
    /// A new paragraph, a paste, a replace, a restore: always its own step.
    Whole,
}

#[derive(Debug, Clone)]
struct Snap {
    lines: Vec<String>,
    cy: usize,
    cx: usize,
    counts: Counts,
    measured: bool,
    /// Optional (before, after) document metadata (e.g. YAML front matter)
    /// tied to a whole-scene restore step.
    meta: Option<(Option<String>, Option<String>)>,
    project_replace: Option<u64>,
}

/// A scene's undo and redo, kept when you switch to another scene so coming
/// back still undoes.
#[derive(Debug, Clone, Default)]
pub struct History {
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last: Option<(Edit, Instant)>,
}

/// One visual row: a char range within a logical line.
#[derive(Debug, Clone, Copy, Default)]
pub struct VisRow {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// Empty columns before it: the sign of a list, or the middle of the page.
    pub pad: usize,
    /// How far it is under the row with its words: 1 under a heading in big
    /// letters, 1 and on beside a picture. Such a row holds nothing of its own.
    pub lower: u16,
}

/// What a cut took from the lines around it for want of words, and what comes
/// in their place gives back.
#[derive(Clone, Copy, Default)]
struct Lost {
    /// The number of an item that now stands inside a paragraph, as words.
    number: Option<u32>,
    /// How many empty lines below no longer belong to the paragraph.
    breaks: usize,
    /// A heading or an item with nothing but signs left in it, which is read as
    /// a scene break.
    sign: bool,
}

pub struct Editor {
    pub lines: Vec<String>,
    /// Logical line index.
    pub cy: usize,
    /// Char index within the logical line.
    pub cx: usize,
    /// Visual row scroll offset.
    pub scroll: usize,
    /// Remembered column for vertical movement.
    goal: Option<usize>,
    /// The cursor is at the end of a row that wraps without a space (Chinese,
    /// one very long word), not at the start of the next. In the text the two
    /// are the same place.
    at_end: bool,
    /// Where a drag started, as (line, char). Selection runs from here to the
    /// cursor, in whichever order they happen to be.
    anchor: Option<(usize, usize)>,
    /// Keep the marks out of sight (see [`crate::clean`]).
    pub clean: bool,
    /// Keep the scene's list numbering when the formatting signs are shown.
    scene_lists: bool,
    /// Large headings take two rows, and each of their letters twice the room.
    pub big: bool,
    /// The rows under each picture that is shown, by the file a line names.
    pub pictures: std::sync::Arc<std::collections::HashMap<String, u16>>,
    /// What the sources are called, for the citations.
    pub names: Arc<HashMap<String, String>>,
    /// How the next letter looks, when its place says otherwise.
    look: Option<Look>,
    /// The two sides of what was just cut, when the line they make can't say
    /// how each of them looks. Whatever comes between them next needs both.
    sides: Option<(String, String)>,
    lost: Lost,
    hist: History,
    paragraphs: RefCell<Option<Vec<At>>>,
    measuring: bool,
    mutations: Vec<Mutation>,
    instance: u64,
    revision: u64,
}

fn clean_insert(text: &str, origin: Origin) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if origin != Origin::Paste {
        return text;
    }
    // Word's line break inside a paragraph, a page break, and the three that
    // Unicode has of its own.
    let text = text.replace(['\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'], "\n");
    text.chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            '\n' => Some('\n'),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

impl Clone for Editor {
    fn clone(&self) -> Self {
        Self {
            lines: self.lines.clone(),
            cy: self.cy,
            cx: self.cx,
            scroll: self.scroll,
            goal: self.goal,
            at_end: self.at_end,
            anchor: self.anchor,
            clean: self.clean,
            scene_lists: self.scene_lists,
            names: self.names.clone(),
            look: self.look,
            sides: self.sides.clone(),
            lost: self.lost,
            hist: self.hist.clone(),
            paragraphs: RefCell::default(),
            measuring: self.measuring,
            mutations: self.mutations.clone(),
            instance: Self::next_instance(),
            revision: self.revision,
            big: self.big,
            pictures: std::sync::Arc::clone(&self.pictures),
        }
    }
}

impl Editor {
    fn next_instance() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub fn from_text(s: &str) -> Self {
        let mut lines: Vec<String> = s.split('\n').map(|l| l.to_string()).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        Self {
            lines,
            cy: 0,
            cx: 0,
            scroll: 0,
            goal: None,
            at_end: false,
            anchor: None,
            clean: false,
            scene_lists: false,
            big: false,
            pictures: Default::default(),
            names: Arc::default(),
            look: None,
            sides: None,
            lost: Lost::default(),
            hist: History::default(),
            paragraphs: RefCell::default(),
            measuring: false,
            mutations: Vec::new(),
            instance: Self::next_instance(),
            revision: 0,
        }
    }

    /// A writing buffer, even when its formatting signs are visible.
    pub fn from_scene(s: &str) -> Self {
        let mut editor = Self::from_text(s);
        editor.scene_lists = true;
        editor
    }

    /// Opt-in metadata-only operation measurement. Reading/loading/drawing a
    /// buffer cannot become a typing event. There are at most eight pending
    /// origin aggregates, never copied prose or an unbounded keystroke log.
    pub fn measure_operations(&mut self, enabled: bool) {
        if self.measuring != enabled {
            self.hist.last = None;
        }
        self.measuring = enabled;
        if !enabled {
            self.mutations.clear();
        }
    }
    /// In-memory buffer identity/version, not typing or saved-file evidence.
    /// Undo restores bytes, never this version. Reopening creates a new owner.
    pub fn revision_stamp(&self) -> (u64, u64) {
        (self.instance, self.revision)
    }
    pub fn take_mutations(&mut self) -> Vec<Mutation> {
        std::mem::take(&mut self.mutations)
    }
    fn enqueue(&mut self, origin: Origin, counts: Counts) {
        if !counts.input() {
            return;
        }
        if let Some(m) = self.mutations.iter_mut().find(|m| m.origin == origin) {
            m.counts.plus(counts);
        } else {
            self.mutations.push(Mutation { origin, counts });
        }
    }
    fn byte_position(&self, p: (usize, usize)) -> usize {
        self.lines
            .iter()
            .take(p.0)
            .map(|l| l.len() + 1)
            .sum::<usize>()
            + self.lines[p.0]
                .char_indices()
                .nth(p.1)
                .map_or(self.lines[p.0].len(), |(i, _)| i)
    }
    fn measure_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        insert: &str,
        origin: Origin,
    ) {
        if !self.measuring {
            return;
        }
        let a = self.byte_position(start);
        let b = self.byte_position(end);
        if origin == Origin::Programmatic {
            if let Some(s) = self.hist.undo.last_mut() {
                s.measured = false;
            }
            return;
        }
        let size =
            self.lines.iter().map(String::len).sum::<usize>() + self.lines.len().saturating_sub(1);
        let counts = if size > measure::MAX_MEASURE_BYTES {
            let removed = self.lines[start.0..=end.0]
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let from = if i == 0 { start.1 } else { 0 };
                    let to = if i + start.0 == end.0 {
                        end.1
                    } else {
                        l.chars().count()
                    };
                    to.saturating_sub(from)
                })
                .sum::<usize>()
                + end.0
                - start.0;
            Counts {
                gaps: 1,
                operations: 1,
                inserted_chars: insert.chars().count() as u64,
                deleted_chars: removed as u64,
                ..Counts::default()
            }
        } else {
            measure::replacement(&self.text(), a..b, insert)
        };
        if let Some(step) = self.hist.undo.last_mut() {
            step.counts.plus(counts);
        }
        self.enqueue(origin, counts);
    }
    /// Direction-preserving selection anchor for versioned workspace views.
    /// Restoration still goes through `select`, which clamps stale positions.
    pub fn selection_anchor(&self) -> Option<(usize, usize)> {
        self.anchor
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    // ---- undo ------------------------------------------------------------

    pub fn take_history(&mut self) -> History {
        std::mem::take(&mut self.hist)
    }

    pub fn set_history(&mut self, h: History) {
        self.hist = h;
    }

    fn snap(&self) -> Snap {
        Snap {
            lines: self.lines.clone(),
            cy: self.cy,
            cx: self.cx,
            counts: Counts::default(),
            measured: self.measuring,
            meta: None,
            project_replace: None,
        }
    }

    fn restore(&mut self, s: Snap) {
        self.revision = self.revision.saturating_add(1);
        self.lines = s.lines;
        *self.paragraphs.get_mut() = None;
        self.cy = s.cy.min(self.lines.len().saturating_sub(1));
        self.cx = s.cx.min(self.line_len(self.cy));
        self.settle();
        self.anchor = None;
    }

    /// Keep the next edit separate from the current run of typing.
    pub fn end_undo_group(&mut self) {
        self.hist.last = None;
    }

    /// Record the state before an edit, starting a new undo step when this
    /// edit doesn't belong with the last one. A word and the space after it
    /// are one step; a pause, a change from typing to deleting, a new
    /// paragraph or a paste each start another.
    fn remember(&mut self, kind: Edit) {
        self.revision = self.revision.saturating_add(1);
        let now = Instant::now();
        let fresh = match self.hist.last {
            None => true,
            Some((last, at)) => {
                now.duration_since(at) > PAUSE
                    || kind == Edit::Whole
                    || last == Edit::Whole
                    || (kind == Edit::Delete) != (last == Edit::Delete)
                    || (last == Edit::Space && kind == Edit::Letter)
            }
        };
        if fresh {
            let s = self.snap();
            self.hist.undo.push(s);
            if self.hist.undo.len() > DEPTH {
                self.hist.undo.remove(0);
            }
        }
        self.hist.redo.clear();
        self.hist.last = Some((kind, now));
    }

    /// Step back. False when there's nothing left to undo.
    pub fn undo(&mut self) -> bool {
        self.undo_step().is_some()
    }

    /// Step back, returning any restored document metadata attached to the step.
    pub fn undo_step(&mut self) -> Option<Option<Option<String>>> {
        self.undo_step_with_meta(None)
    }

    /// Step back, recording `current_meta` as the inverse redo metadata when
    /// the step carries document metadata (so later Details edits survive undo+redo).
    pub fn undo_step_with_meta(
        &mut self,
        current_meta: Option<Option<String>>,
    ) -> Option<Option<Option<String>>> {
        let s = self.hist.undo.pop()?;
        let restored_meta = s.meta.as_ref().map(|(before, _)| before.clone());
        let mut cur = self.snap();
        cur.counts = s.counts;
        cur.measured = s.measured;
        cur.project_replace = s.project_replace;
        cur.meta = s.meta.as_ref().map(|(before, after)| {
            let latest = current_meta.unwrap_or_else(|| after.clone());
            (before.clone(), latest)
        });
        if self.measuring {
            self.enqueue(
                Origin::Undo,
                if s.measured {
                    s.counts.inverse()
                } else {
                    Counts {
                        gaps: 1,
                        operations: 1,
                        ..Counts::default()
                    }
                },
            );
        }
        self.hist.redo.push(cur);
        self.restore(s);
        self.hist.last = None;
        Some(restored_meta)
    }

    pub fn redo(&mut self) -> bool {
        self.redo_step().is_some()
    }

    /// Step forward, returning any reapplied document metadata attached to the step.
    pub fn redo_step(&mut self) -> Option<Option<Option<String>>> {
        self.redo_step_with_meta(None)
    }

    /// Step forward, recording `current_meta` as the inverse undo metadata when
    /// the step carries document metadata (so later Details edits survive redo+undo).
    pub fn redo_step_with_meta(
        &mut self,
        current_meta: Option<Option<String>>,
    ) -> Option<Option<Option<String>>> {
        let s = self.hist.redo.pop()?;
        let restored_meta = s.meta.as_ref().map(|(_, after)| after.clone());
        let mut cur = self.snap();
        cur.counts = s.counts;
        cur.measured = s.measured;
        cur.project_replace = s.project_replace;
        cur.meta = s.meta.as_ref().map(|(before, after)| {
            let latest = current_meta.unwrap_or_else(|| before.clone());
            (latest, after.clone())
        });
        if self.measuring {
            self.enqueue(
                Origin::Redo,
                if s.measured {
                    s.counts
                } else {
                    Counts {
                        gaps: 1,
                        operations: 1,
                        ..Counts::default()
                    }
                },
            );
        }
        self.hist.undo.push(cur);
        self.restore(s);
        self.hist.last = None;
        Some(restored_meta)
    }

    /// Replace the whole text as one undoable step, attaching a before/after
    /// metadata pair (such as YAML front matter) to the undo entry.
    pub fn set_text_with_meta(
        &mut self,
        text: &str,
        origin: Origin,
        meta: (Option<String>, Option<String>),
    ) {
        self.set_text_as(text, origin);
        if meta.0 != meta.1
            && let Some(last) = self.hist.undo.last_mut()
        {
            last.meta = Some(meta);
        }
    }

    /// Replace the whole text as one undoable step — restoring a version,
    /// replacing across the scene. The cursor stays near where it was.
    pub fn set_text(&mut self, text: &str) {
        self.set_text_as(text, Origin::Programmatic);
    }

    /// What the scene's file says now. Only an empty line more or less at its
    /// end is no step to undo: nobody would see what that step takes back.
    pub fn reread(&mut self, text: &str) {
        let now = self.text();
        if now.trim_matches('\n') == text.trim_matches('\n') {
            self.revision = self.revision.saturating_add(1);
            self.adopt_text(text);
        } else {
            self.set_text(text);
        }
    }

    /// Take on a text that is being typed somewhere else (the source of this
    /// scene). Only what differs counts as typed, a word is one step to undo
    /// as it is here, and the cursor goes to where it was typed.
    pub fn follow(&mut self, text: &str) {
        let old = self.text();
        if old == text {
            return;
        }
        let same = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
            a.take_while(|(x, y)| x == y)
                .map(|(x, _)| x.len_utf8())
                .sum()
        };
        let front = same(&mut old.chars().zip(text.chars()));
        let back = same(&mut old[front..].chars().rev().zip(text[front..].chars().rev()));
        let (out, new) = (
            &old[front..old.len() - back],
            &text[front..text.len() - back],
        );
        let kind = if out.contains('\n') || new.contains('\n') || new.chars().count() > 2 {
            Edit::Whole
        } else if new.is_empty() {
            Edit::Delete
        } else if new == " " {
            Edit::Space
        } else {
            Edit::Letter
        };
        let place = |text: &str| {
            let line = text.matches('\n').count();
            (
                line,
                text.rsplit('\n').next().map_or(0, |l| l.chars().count()),
            )
        };
        self.remember(kind);
        self.measure_range(
            place(&old[..front]),
            place(&old[..old.len() - back]),
            new,
            Origin::Typing,
        );
        *self.paragraphs.get_mut() = None;
        self.lines = text.split('\n').map(str::to_string).collect();
        (self.cy, self.cx) = place(&text[..text.len() - back]);
        self.leave_letter();
        self.settle();
        self.anchor = None;
    }

    /// Explicit whole-source restoration is distinct from typing or pasting.
    pub fn set_text_as(&mut self, text: &str, origin: Origin) {
        self.remember(Edit::Whole);
        let last = self.lines.len() - 1;
        self.measure_range((0, 0), (last, self.line_len(last)), text, origin);
        self.adopt_text(text);
        self.hist.last = Some((Edit::Whole, Instant::now()));
    }

    /// In a text that changed, the cursor can be between a letter and its
    /// accent. It goes behind both.
    fn leave_letter(&mut self) {
        let chars = self.line_chars(self.cy);
        if letters::start_of(&chars, self.cx) < self.cx {
            self.cx = letters::after(&chars, self.cx);
        }
    }

    fn adopt_text(&mut self, text: &str) {
        *self.paragraphs.get_mut() = None;
        self.lines = text.split('\n').map(|l| l.to_string()).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.cy = self.cy.min(self.lines.len() - 1);
        self.cx = self.cx.min(self.line_len(self.cy));
        self.leave_letter();
        self.settle();
        self.anchor = None;
    }

    /// Adopt a result whose counts came from actual replacement ranges (or
    /// their verified undo receipt). Never pass counts inferred from a diff.
    /// This keeps a book-wide operation and its per-document undo measured.
    pub fn set_text_from_measured_operation(&mut self, text: &str, origin: Origin, counts: Counts) {
        self.set_text(text);
        if self.measuring {
            if let Some(step) = self.hist.undo.last_mut() {
                step.counts = counts;
                step.measured = true;
            }
            self.enqueue(origin, counts);
        }
    }

    /// Replay a tree-level replacement and its shadow in the scene's own
    /// history. Undo removes that shadow step, leaving earlier typing next
    /// on the undo stack. The tree retains the redo.
    pub fn adopt_project_replace(
        &mut self,
        text: &str,
        step: u64,
        origin: Origin,
        counts: Counts,
    ) -> bool {
        if origin == Origin::Undo {
            if self
                .hist
                .undo
                .last()
                .is_some_and(|s| s.project_replace == Some(step))
            {
                self.hist.undo.pop();
            } else if self
                .hist
                .undo
                .iter()
                .any(|s| s.project_replace == Some(step))
            {
                // Somebody edited this scene since the replacement.
                return false;
            }
            self.hist.redo.clear();
            self.hist.last = None;
            self.revision = self.revision.saturating_add(1);
            self.adopt_text(text);
            if self.measuring {
                self.enqueue(origin, counts);
            }
        } else {
            self.set_text_from_measured_operation(text, origin, counts);
            if let Some(last) = self.hist.undo.last_mut() {
                last.project_replace = Some(step);
            }
        }
        true
    }

    /// Char ranges that find can select in a scene row.
    pub fn find_in_line(
        &self,
        y: usize,
        query: &str,
        opts: crate::search::Opts,
    ) -> Vec<(usize, usize)> {
        self.lines.get(y).map_or_else(Vec::new, |line| {
            crate::search::matches_in(line, self.at(y), query, opts)
        })
    }

    /// Replace actual find ranges in reverse source order as one undo step.
    pub fn replace_matches(&mut self, query: &str, with: &str, opts: crate::search::Opts) -> usize {
        self.replace_matching_ranges(query, with, |editor, y| editor.find_in_line(y, query, opts))
    }

    /// Correct a drifted name using the exact-word and possessive rules.
    pub fn replace_name(&mut self, from: &str, to: &str) -> usize {
        self.replace_matching_ranges(from, to, |editor, y| {
            crate::search::exact_name_matches(&editor.lines[y], from)
        })
    }

    fn replace_matching_ranges(
        &mut self,
        query: &str,
        with: &str,
        matches: impl Fn(&Self, usize) -> Vec<(usize, usize)>,
    ) -> usize {
        // What goes in is worked out for the whole line first, as in a
        // replace across the project, so both write the same signs.
        let old = (self.cy, self.cx);
        let mut count = 0;
        // All of it is found before the first change: after one, the whole
        // scene would be read again to know what the next line is part of.
        let found: Vec<_> = (0..self.lines.len())
            .filter_map(|line| {
                let hits = matches(self, line);
                (!hits.is_empty()).then(|| (line, self.at(line), hits))
            })
            .collect();
        // Work upwards so a replacement containing a line break cannot move
        // the original ranges still to be changed.
        for (line, at, hits) in found.into_iter().rev() {
            if count == 0 {
                self.remember(Edit::Whole);
            }
            count += hits.len();
            let (out, put) = crate::search::spliced(&self.lines[line], &hits, query, with);
            let marked = crate::clean::replace_marked(&self.lines[line], at, &hits, &put);
            if self.measuring {
                for ((a, b), text) in hits.into_iter().zip(put).rev() {
                    self.measure_range((line, a), (line, b), &text, Origin::Replace);
                }
            }
            let keep = Form::Keep(at.kind(&self.lines[line]).0, line);
            let rows = marked.unwrap_or_else(|| out.split('\n').map(str::to_owned).collect());
            let parts: Vec<_> = rows
                .into_iter()
                .enumerate()
                .map(|(i, text)| (text, if i == 0 { keep } else { Form::Read }))
                .collect();
            if parts.len() > 1 {
                self.cy = line;
                self.cx = 0;
            }
            if self.clean || self.scene_lists {
                self.write_rows(line..line + 1, parts);
            } else {
                let rows = parts.into_iter().map(|(text, _)| text);
                self.replace_raw_rows(line..line + 1, rows);
            }
        }
        if count > 0 {
            self.place(old.0, old.1);
            self.hist.last = Some((Edit::Whole, Instant::now()));
        }
        count
    }

    /// Put the cursor at (line, char), clamped, with nothing selected.
    pub fn place(&mut self, line: usize, ch: usize) {
        self.cy = line.min(self.lines.len().saturating_sub(1));
        self.cx = ch.min(self.line_len(self.cy));
        self.settle();
        self.anchor = None;
    }

    /// The same with what is selected kept, from where it began to here.
    pub fn reach(&mut self, line: usize, ch: usize) {
        let from = self.anchor;
        self.place(line, ch);
        self.anchor = from;
    }

    /// The cursor has gone somewhere new: forget what Up and Down were
    /// aiming for.
    fn settle(&mut self) {
        self.goal = None;
        self.at_end = false;
        self.look = None;
        self.sides = None;
        self.lost = Lost::default();
    }

    /// The text changed at the cursor, so nothing is selected any more: a
    /// selection that a click or a drag left behind would reach into text that
    /// isn't there.
    fn edited(&mut self) {
        self.settle();
        self.anchor = None;
    }

    /// Select from (line, char) to (line, char), cursor at the end.
    pub fn select(&mut self, from: (usize, usize), to: (usize, usize)) {
        self.place(to.0, to.1);
        let line = from.0.min(self.lines.len().saturating_sub(1));
        self.anchor = Some((line, from.1.min(self.line_len(line))));
    }

    /// Delete whatever is selected, as the start of an undo step the next
    /// keystroke joins — so typing over a selection undoes in one go.
    /// False if nothing was selected.
    pub fn delete_selection(&mut self) -> bool {
        let Some(((l0, c0), (l1, c1))) = self.selection() else {
            return false;
        };
        self.remember(Edit::Whole);
        self.measure_range((l0, c0), (l1, c1), "", Origin::Typing);
        if self.cut_clean((l0, c0), (l1, c1)) {
            self.hist.last = Some((Edit::Letter, Instant::now()));
            return true;
        }
        let head: String = self.lines[l0].chars().take(c0).collect();
        let tail: String = self.lines[l1].chars().skip(c1).collect();
        self.replace_raw_rows(l0..l1 + 1, [format!("{head}{tail}")]);
        self.cy = l0;
        self.cx = c0;
        self.anchor = None;
        self.settle();
        // The deletion and whatever is typed next are one step.
        self.hist.last = Some((Edit::Letter, Instant::now()));
        true
    }

    /// Replace chars `start..end` of paragraph `line` with `with` — a
    /// spelling fix — as one undo step. The cursor lands after the new word.
    pub fn replace_in_line(&mut self, line: usize, start: usize, end: usize, with: &str) {
        self.replace_in_line_as(line, start, end, with, Origin::Replace);
    }
    fn replace_in_line_as(
        &mut self,
        line: usize,
        start: usize,
        end: usize,
        with: &str,
        origin: Origin,
    ) {
        let Some(chars) = self
            .lines
            .get(line)
            .map(|l| l.chars().collect::<Vec<char>>())
        else {
            return;
        };
        let (start, end) = (start.min(chars.len()), end.min(chars.len()));
        if start > end {
            return;
        }
        self.remember(Edit::Whole);
        self.measure_range((line, start), (line, end), with, origin);
        let head: String = chars[..start].iter().collect();
        let tail: String = chars[end..].iter().collect();
        self.cy = line;
        self.cx = start + with.chars().count();
        if self.clean {
            let form = self.keep(line);
            self.write_line(line, format!("{head}{with}{tail}"), form);
        } else {
            self.replace_raw_rows(line..line + 1, [format!("{head}{with}{tail}")]);
        }
        self.settle();
        self.anchor = None;
        self.hist.last = Some((Edit::Whole, Instant::now()));
    }

    /// Select the whole scene.
    pub fn select_all(&mut self) {
        let last = self.lines.len().saturating_sub(1);
        let end = self.line_len(last);
        self.select((0, 0), (last, end));
    }

    /// The word touched by the cursor as (logical line, scalar start, scalar end),
    /// without changing selection.
    pub fn word_at_cursor(&self) -> Option<(usize, usize, usize)> {
        let chars: Vec<char> = self.lines.get(self.cy)?.chars().collect();
        let (start, end) = Self::word_span(&chars, self.cx)?;
        Some((self.cy, start, end))
    }

    fn word_span(chars: &[char], at: usize) -> Option<(usize, usize)> {
        let mut start = at.min(chars.len());
        while start > 0 && letters::in_word(chars, start - 1) {
            start -= 1;
        }
        let mut end = at.min(chars.len());
        while end < chars.len() && letters::in_word(chars, end) {
            end += 1;
        }
        (end > start).then_some((start, end))
    }

    /// Put `mark` on both sides of the selection (or the word at the cursor),
    /// or take it off if it's already there: `*` for italics, `**` for bold.
    /// One paragraph at a time. The words stay selected, so pressing it
    /// again undoes it. False if there was nothing to mark.
    pub fn toggle_wrap(&mut self, mark: &str) -> bool {
        if self.clean {
            return self.toggle_look(mark.len() - 1);
        }
        let (line, a, b) = match self.selection() {
            Some(((l0, c0), (l1, c1))) if l0 == l1 && c0 < c1 => (l0, c0, c1),
            Some(_) => return false,
            None => match self.word_at_cursor() {
                Some(w) => w,
                None => return false,
            },
        };
        let chars: Vec<char> = self.lines[line].chars().collect();
        // "*very *" isn't italic to anything that reads Markdown, so a space
        // picked up with the words stays outside the marks.
        let (mut a, mut b) = (a, b);
        if self.scene_lists && !self.at(line).source {
            let face = self.dressed(line);
            a = a.max(face.front);
            if face.goes_on {
                b = b.min(chars.len() - 1);
            }
        }
        while a < b && chars[a].is_whitespace() {
            a += 1;
        }
        while b > a && chars[b - 1].is_whitespace() {
            b -= 1;
        }
        if a >= b {
            return false;
        }
        let m: Vec<char> = mark.chars().collect();
        let n = m.len();
        // Odd runs carry italics, possibly alongside bold. An even run carries bold alone.
        let italic = |stars: usize| !stars.is_multiple_of(2);
        let around = a >= n
            && b + n <= chars.len()
            && chars[a - n..a] == m[..]
            && chars[b..b + n] == m[..]
            && (mark != "*"
                || (italic(chars[..a].iter().rev().take_while(|&&c| c == '*').count())
                    && italic(chars[b..].iter().take_while(|&&c| c == '*').count())));
        let inside = b - a >= 2 * n
            && chars[a..a + n] == m[..]
            && chars[b - n..b] == m[..]
            && (mark != "*"
                || (italic(chars[a..b].iter().take_while(|&&c| c == '*').count())
                    && italic(chars[a..b].iter().rev().take_while(|&&c| c == '*').count())));
        let (left_start, left_end, right_start, right_end, insert, sel) = if around {
            (a - n, a, b, b + n, "", (a - n, b - n))
        } else if inside {
            (a, a + n, b - n, b, "", (a, b - 2 * n))
        } else {
            (a, a, b, b, mark, (a + n, b + n))
        };
        self.remember(Edit::Whole);
        // The command really changes two marker ranges. Do not pretend the
        // surviving inner prose was removed/re-authored by a formatting key.
        self.measure_range(
            (line, right_start),
            (line, right_end),
            insert,
            Origin::Formatting,
        );
        let mut chars: Vec<char> = self.lines[line].chars().collect();
        chars.splice(right_start..right_end, insert.chars());
        self.replace_raw_rows(line..line + 1, [chars.into_iter().collect()]);
        self.measure_range(
            (line, left_start),
            (line, left_end),
            insert,
            Origin::Formatting,
        );
        let mut chars: Vec<char> = self.lines[line].chars().collect();
        chars.splice(left_start..left_end, insert.chars());
        self.replace_raw_rows(line..line + 1, [chars.into_iter().collect()]);
        self.hist.last = Some((Edit::Whole, Instant::now()));
        self.select((line, sel.0), (line, sel.1));
        true
    }

    /// Insert text that may span paragraphs, as one undo step. Pasted text
    /// comes in clean: a tab becomes a space, any line ending a newline, and
    /// other control characters, which the screen can't show, are left out.
    pub fn insert_str(&mut self, text: &str) {
        self.insert_str_as(text, Origin::Paste);
    }
    pub fn insert_str_as(&mut self, text: &str, origin: Origin) {
        let text = clean_insert(text, origin);
        if text.is_empty() {
            return;
        }
        self.remember(Edit::Whole);
        self.measure_range((self.cy, self.cx), (self.cy, self.cx), &text, origin);
        self.insert_raw(&text, origin);
    }

    /// Paste/replace a selection as ONE undo step, including an empty or
    /// multiline replacement. The previous delete-then-paste path took two
    /// Ctrl-Z presses to recover the original selected words.
    pub fn replace_selection_with(&mut self, text: &str) {
        self.replace_selection_with_as(text, Origin::Paste);
    }
    pub fn replace_selection_with_as(&mut self, text: &str, origin: Origin) {
        let Some(((l0, c0), (l1, c1))) = self.selection() else {
            self.insert_str_as(text, origin);
            return;
        };
        self.remember(Edit::Whole);
        let normalized = clean_insert(text, origin);
        self.measure_range((l0, c0), (l1, c1), &normalized, origin);
        if !self.cut_clean((l0, c0), (l1, c1)) {
            let head: String = self.lines[l0].chars().take(c0).collect();
            let tail: String = self.lines[l1].chars().skip(c1).collect();
            self.replace_raw_rows(l0..l1 + 1, [format!("{head}{tail}")]);
            self.cy = l0;
            self.cx = c0;
            self.anchor = None;
            self.settle();
        }

        if !normalized.is_empty() {
            self.insert_raw(&normalized, origin);
        }
        self.hist.last = Some((Edit::Whole, Instant::now()));
    }

    /// Already normalized, with undo captured by the caller.
    fn insert_raw(&mut self, text: &str, origin: Origin) {
        if self.put_lines_clean(&text.split('\n').collect::<Vec<_>>(), origin) {
            return;
        }
        let chars = self.line_chars(self.cy);
        let at = self.cx.min(chars.len());
        let head: String = chars[..at].iter().collect();
        let tail: String = chars[at..].iter().collect();
        let mut parts: Vec<String> = text.split('\n').map(|s| s.to_string()).collect();
        let last_len = parts.last().map(|p| p.chars().count()).unwrap_or(0);
        let n = parts.len();
        parts[0] = format!("{head}{}", parts[0]);
        let end_line = self.cy + n - 1;
        let end_col = if n == 1 { at + last_len } else { last_len };
        parts[n - 1].push_str(&tail);
        let start = self.cy;
        self.cy = end_line;
        self.cx = end_col;
        self.replace_raw_rows(start..start + 1, parts);
        self.edited();
        self.hist.last = Some((Edit::Whole, Instant::now()));
    }

    fn replace_raw_rows(
        &mut self,
        old: std::ops::Range<usize>,
        new: impl IntoIterator<Item = String, IntoIter: ExactSizeIterator>,
    ) {
        if self.clean || self.scene_lists {
            self.write_rows(old, new.into_iter().map(|text| (text, Form::Read)));
        } else {
            self.lines.splice(old, new);
            *self.paragraphs.get_mut() = None;
        }
    }

    fn line_chars(&self, y: usize) -> Vec<char> {
        self.lines[y].chars().collect()
    }

    fn line_len(&self, y: usize) -> usize {
        self.lines[y].chars().count()
    }

    // ---- layout -----------------------------------------------------------

    /// Wrap every logical line to `width`, producing the visual row list.
    pub fn layout(&self, width: usize) -> Vec<VisRow> {
        let width = width.max(1);
        let mut rows = Vec::with_capacity(self.lines.len());
        // What the paragraph is that goes on in this line.
        let mut above = None;
        for (line, text) in self.lines.iter().enumerate() {
            if self.clean {
                let at = self.at(line);
                above = above.filter(|_| at.scan.is_continued() && !at.source);
                if above.is_some() || !crate::clean::plain(text, at) {
                    let own = || {
                        let line = self.face(line);
                        (line.side, line.block)
                    };
                    let mut of = above.unwrap_or_else(own);
                    // A dot of its own needs its room, also in a paragraph
                    // that has none.
                    if above.is_some() && of.1.shown().is_empty() && !own().1.shown().is_empty() {
                        of.1 = own().1;
                    }
                    self.wrap_clean(line, width, of, &mut rows);
                    above = Some(of);
                    continue;
                }
            }
            let chars: Vec<char> = text.chars().collect();
            let columns = letters::widths(&chars);
            let mut start = 0;
            loop {
                let mut w = 0;
                let mut end = start;
                let mut good_break = None;
                while end < chars.len() && w + columns[end] <= width {
                    w += columns[end];
                    end += 1;
                    if end < chars.len() && letters::may_break(&chars, end) {
                        good_break = Some(end);
                    }
                }
                if end < chars.len() {
                    // A word longer than the row breaks where the row ends,
                    // and a row holds one letter at least.
                    end = good_break.unwrap_or(end.max(letters::after(&chars, start)));
                }
                rows.push(VisRow {
                    line,
                    start,
                    end,
                    ..VisRow::default()
                });
                start = end;
                if start >= chars.len() {
                    break;
                }
            }
        }
        rows
    }

    /// Whether the paragraph goes on in the row after row `i`.
    fn wraps_on(&self, rows: &[VisRow], i: usize) -> bool {
        let next = rows.iter().skip(i + 1).find(|r| r.lower == 0);
        next.is_some_and(|n| n.line == rows[i].line)
    }

    /// The row that holds the words where `i` is.
    fn upper(rows: &[VisRow], i: usize) -> usize {
        i - usize::from(rows[i].lower).min(i)
    }

    /// Which visual row the cursor sits on, and its display column.
    pub fn cursor_vis(&self, rows: &[VisRow]) -> (usize, usize) {
        let here = (self.cy, self.cx);
        let mut i = rows
            .partition_point(|r| (r.line, r.start) <= here)
            .saturating_sub(1);
        i = Self::upper(rows, i);
        if self.at_end
            && i > 0
            && (rows[i].line, rows[i].start) == here
            && rows[i - 1].line == rows[i].line
        {
            i = Self::upper(rows, i - 1);
        }
        let r = rows[i];
        if self.clean {
            return (i, self.column_clean(&r));
        }
        let columns = letters::widths(&self.line_chars(r.line));
        let upto = self.cx.min(columns.len()).max(r.start);
        (i, columns[r.start..upto].iter().sum())
    }

    /// Put the cursor on row `i`, at the letter nearest to column `col`. Past
    /// the end of a row that wraps, that is after its last word: the place
    /// after the space is the start of the next row.
    fn go_to(&mut self, rows: &[VisRow], i: usize, col: usize) {
        let i = Self::upper(rows, i);
        if self.clean {
            return self.go_to_clean(rows, i, col);
        }
        let r = rows[i];
        let chars = self.line_chars(r.line);
        let columns = letters::widths(&chars);
        let mut w = 0;
        let mut x = r.start;
        while x < r.end {
            let next = letters::after(&chars, x).min(r.end);
            w += columns[x..next].iter().sum::<usize>();
            if w > col {
                break;
            }
            x = next;
        }
        self.settle();
        if x == r.end && self.wraps_on(rows, i) {
            if chars[x - 1] == ' ' {
                x -= 1;
            } else {
                self.at_end = true;
            }
        }
        (self.cy, self.cx) = (r.line, x);
    }

    // ---- editing ----------------------------------------------------------

    pub fn insert(&mut self, ch: char) {
        match ch {
            '\n' | '\r' => return self.newline(),
            c if c.is_control() && c != '\t' => return,
            _ => {}
        }
        if self.insert_clean(ch) {
            return;
        }
        self.remember(if ch.is_whitespace() {
            Edit::Space
        } else {
            Edit::Letter
        });
        self.measure_range(
            (self.cy, self.cx),
            (self.cy, self.cx),
            &ch.to_string(),
            Origin::Typing,
        );
        let mut chars = self.line_chars(self.cy);
        let at = self.cx.min(chars.len());
        chars.insert(at, ch);
        self.cx = at + 1;
        self.replace_raw_rows(self.cy..self.cy + 1, [chars.into_iter().collect()]);
        self.edited();
    }

    pub fn newline(&mut self) {
        if self.newline_clean() {
            return;
        }
        self.remember(Edit::Whole);
        self.measure_range((self.cy, self.cx), (self.cy, self.cx), "\n", Origin::Typing);
        let chars = self.line_chars(self.cy);
        let at = self.cx.min(chars.len());
        let rest: String = chars[at..].iter().collect();
        let keep: String = chars[..at].iter().collect();
        let y = self.cy;
        self.cy += 1;
        self.cx = 0;
        self.replace_raw_rows(y..y + 1, [keep, rest]);
        self.edited();
    }

    pub fn backspace(&mut self) {
        if self.backspace_clean() || (self.cx == 0 && self.cy == 0) {
            return;
        }
        self.remember(Edit::Delete);
        let mut chars = self.line_chars(self.cy);
        let from = letters::rubbed_out(&chars, self.cx);
        let start = if self.cx > 0 {
            (self.cy, from)
        } else {
            (self.cy - 1, self.line_len(self.cy - 1))
        };
        self.measure_range(start, (self.cy, self.cx), "", Origin::Typing);
        if self.cx > 0 {
            chars.drain(from..self.cx);
            self.cx = from;
            self.replace_raw_rows(self.cy..self.cy + 1, [chars.into_iter().collect()]);
        } else if self.cy > 0 {
            self.cy -= 1;
            self.cx = self.line_len(self.cy);
            let joined = self.lines[self.cy].clone() + &self.lines[self.cy + 1];
            self.replace_raw_rows(self.cy..self.cy + 2, [joined]);
        }
        self.edited();
    }

    pub fn delete(&mut self) {
        if self.delete_clean() {
            return;
        }
        let len = self.line_len(self.cy);
        if self.cx >= len && self.cy + 1 >= self.lines.len() {
            return;
        }
        self.remember(Edit::Delete);
        let mut chars = self.line_chars(self.cy);
        let to = letters::after(&chars, self.cx);
        let end = if self.cx < len {
            (self.cy, to)
        } else {
            (self.cy + 1, 0)
        };
        self.measure_range((self.cy, self.cx), end, "", Origin::Typing);
        if self.cx < len {
            chars.drain(self.cx..to);
            self.replace_raw_rows(self.cy..self.cy + 1, [chars.into_iter().collect()]);
        } else if self.cy + 1 < self.lines.len() {
            let joined = self.lines[self.cy].clone() + &self.lines[self.cy + 1];
            self.replace_raw_rows(self.cy..self.cy + 2, [joined]);
        }
        self.edited();
    }

    // ---- movement ---------------------------------------------------------

    pub fn left(&mut self) {
        if self.clean {
            return self.step_clean(false);
        }
        if self.cx > 0 {
            self.cx = letters::before(&self.line_chars(self.cy), self.cx);
        } else if self.cy > 0 {
            self.cy -= 1;
            self.cx = self.line_len(self.cy);
        }
        self.settle();
    }

    pub fn right(&mut self) {
        if self.clean {
            return self.step_clean(true);
        }
        let chars = self.line_chars(self.cy);
        if self.cx < chars.len() {
            self.cx = letters::after(&chars, self.cx);
        } else if self.cy + 1 < self.lines.len() {
            self.cy += 1;
            self.cx = 0;
        }
        self.settle();
    }

    /// Back to the start of this word, or the one before.
    pub fn word_left(&mut self) {
        if self.clean {
            return self.word_clean(false);
        }
        if self.cx == 0 {
            self.left();
            return;
        }
        let chars = self.line_chars(self.cy);
        let mut i = self.cx.min(chars.len());
        while i > 0 && !letters::in_word(&chars, i - 1) {
            i -= 1;
        }
        while i > 0 && letters::in_word(&chars, i - 1) {
            i -= 1;
        }
        self.cx = i;
        self.settle();
    }

    /// On to the end of this word, or the next.
    pub fn word_right(&mut self) {
        if self.clean {
            return self.word_clean(true);
        }
        let chars = self.line_chars(self.cy);
        if self.cx >= chars.len() {
            self.right();
            return;
        }
        let mut i = self.cx;
        while i < chars.len() && !letters::in_word(&chars, i) {
            i += 1;
        }
        while i < chars.len() && letters::in_word(&chars, i) {
            i += 1;
        }
        self.cx = i;
        self.settle();
    }

    /// Delete back to the start of the word, as one undo step.
    pub fn delete_word_back(&mut self) {
        let end = (self.cy, self.cx);
        self.word_left();
        if (self.cy, self.cx) != end {
            let start = (self.cy, self.cx);
            self.select(start, end);
            self.delete_selection();
            self.hist.last = None;
        }
    }

    /// Delete on to the end of the word, as one undo step.
    pub fn delete_word_forward(&mut self) {
        let start = (self.cy, self.cx);
        self.word_right();
        if (self.cy, self.cx) != start {
            let end = (self.cy, self.cx);
            self.select(start, end);
            self.delete_selection();
            self.hist.last = None;
        }
    }

    /// The very top of the scene, or the very end. A selection being made
    /// with Shift stays.
    pub fn scene_start(&mut self) {
        (self.cy, self.cx) = (0, self.line_start(0));
        self.settle();
    }

    pub fn scene_end(&mut self) {
        let last = self.lines.len().saturating_sub(1);
        (self.cy, self.cx) = (last, self.line_len(last));
        self.settle();
    }

    /// The start of this paragraph, or the one before.
    pub fn paragraph_up(&mut self) {
        if self.cx <= self.line_start(self.cy) && self.cy > 0 {
            self.cy -= 1;
        }
        self.cx = self.line_start(self.cy);
        self.settle();
    }

    /// The start of the next paragraph.
    pub fn paragraph_down(&mut self) {
        if self.cy + 1 < self.lines.len() {
            self.cy += 1;
            self.cx = self.line_start(self.cy);
        } else {
            self.cx = self.line_len(self.cy);
        }
        self.settle();
    }

    /// Start a selection here if there isn't one, so a move grows it.
    pub fn extend_from_here(&mut self) {
        if self.anchor.is_none() {
            self.anchor = Some((self.cy, self.cx));
        }
    }

    /// Select the word at the cursor (a double click); true if there was one.
    pub fn select_word(&mut self) -> bool {
        let word = if self.clean {
            let face = self.face(self.cy);
            Self::word_span(&face.letters(), face.slot(self.cx))
                .map(|(a, b)| (self.cy, face.place(a), face.place(b)))
        } else {
            self.word_at_cursor()
        };
        match word {
            Some((line, a, b)) => {
                self.select((line, a), (line, b));
                true
            }
            None => false,
        }
    }

    /// Select the paragraph the cursor is in (a triple click).
    pub fn select_paragraph(&mut self) {
        let len = self.line_len(self.cy);
        self.select((self.cy, 0), (self.cy, len));
    }

    pub fn home(&mut self, rows: &[VisRow]) {
        let (r, _) = self.cursor_vis(rows);
        self.cx = match rows[r].start {
            0 => self.line_start(rows[r].line),
            start => start,
        };
        self.settle();
    }

    /// The end of the row: after its last word, on a row that wraps.
    pub fn end(&mut self, rows: &[VisRow]) {
        let (r, _) = self.cursor_vis(rows);
        self.go_to(rows, r, usize::MAX);
        let start = rows[r].start.max(self.line_start(self.cy));
        let chars = self.line_chars(self.cy);
        if self.wraps_on(rows, r)
            && start < self.cx
            && chars[start..self.cx].iter().any(|c| *c != ' ')
        {
            while self.cx > start && chars[self.cx - 1] == ' ' {
                self.cx -= 1;
            }
        }
    }

    pub fn up(&mut self, rows: &[VisRow]) {
        self.vmove(rows, -1);
    }

    pub fn down(&mut self, rows: &[VisRow]) {
        self.vmove(rows, 1);
    }

    fn vmove(&mut self, rows: &[VisRow], delta: isize) {
        let (r, col) = self.cursor_vis(rows);
        let goal = self.goal.unwrap_or(col);
        let mut target = r as isize + delta;
        if delta > 0 {
            let under = rows.iter().skip(r + 1).take_while(|r| r.lower > 0);
            target += under.count() as isize;
        }
        if target < 0 || target as usize >= rows.len() {
            return;
        }
        self.go_to(rows, target as usize, goal);
        self.goal = Some(goal);
    }

    // ---- selection ---------------------------------------------------

    pub fn begin_select(&mut self) {
        self.anchor = Some((self.cy, self.cx));
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    /// Ordered ((line, char), (line, char)), or None if nothing is selected.
    pub fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.anchor?;
        let b = (self.cy, self.cx);
        if a == b {
            return None;
        }
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// The selected slice of a single visual row, for painting a background.
    pub fn row_selection(&self, r: VisRow) -> Option<(usize, usize)> {
        let ((l0, c0), (l1, c1)) = self.selection()?;
        if r.line < l0 || r.line > l1 {
            return None;
        }
        let from = if r.line == l0 {
            c0.max(r.start)
        } else {
            r.start
        };
        let to = if r.line == l1 { c1.min(r.end) } else { r.end };
        (from < to).then_some((from, to))
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selected_text_with_form(false)
    }

    /// Text for Cut. A whole formatted paragraph can be pasted as one again.
    pub fn selected_text_for_cut(&self) -> Option<String> {
        self.selected_text_with_form(true)
    }

    fn selected_text_with_form(&self, cutting: bool) -> Option<String> {
        let ((l0, c0), (l1, c1)) = self.selection()?;
        if let Some(text) = self.copy_clean((l0, c0), (l1, c1), cutting) {
            return Some(text);
        }
        let take = |line: usize, from: usize, to: usize| -> String {
            self.lines[line]
                .chars()
                .skip(from)
                .take(to.saturating_sub(from))
                .collect()
        };
        if l0 == l1 {
            return Some(take(l0, c0, c1));
        }
        let mut out = take(l0, c0, self.line_len(l0));
        for line in &self.lines[l0 + 1..l1] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&take(l1, 0, c1));
        Some(out)
    }

    /// Put the cursor where the pointer landed.
    pub fn click(&mut self, rows: &[VisRow], vis_row: usize, col: usize) {
        self.move_to(rows, vis_row, col);
        self.begin_select();
    }

    /// Same as click but leaves the anchor alone, extending the selection.
    pub fn drag(&mut self, rows: &[VisRow], vis_row: usize, col: usize) {
        if self.anchor.is_none() {
            self.begin_select();
        }
        self.move_to(rows, vis_row, col);
    }

    fn move_to(&mut self, rows: &[VisRow], vis_row: usize, col: usize) {
        if rows.is_empty() {
            return;
        }
        self.go_to(rows, vis_row.min(rows.len() - 1), col);
    }

    /// Keep the cursor row inside the viewport.
    pub fn clamp_scroll(&mut self, rows: &[VisRow], height: usize) {
        let (r, _) = self.cursor_vis(rows);
        let height = height.max(1);
        if r < self.scroll {
            self.scroll = r;
        } else if r >= self.scroll + height {
            self.scroll = r + 1 - height;
        }
        let max = rows.len().saturating_sub(1);
        if self.scroll > max {
            self.scroll = max;
        }
    }

    /// Scroll so at least `below` rows show under the cursor, so a writer
    /// isn't drafting on the pane's last row. Only ever scrolls down; the
    /// room shrinks on a pane too short to spare it.
    pub fn keep_room_below(&mut self, rows: &[VisRow], height: usize, below: usize) {
        self.clamp_scroll(rows, height);
        let height = height.max(1);
        let below = below.min(height.saturating_sub(1) / 2);
        let (r, _) = self.cursor_vis(rows);
        if r + below >= self.scroll + height {
            self.scroll = r + below + 1 - height;
        }
    }

    /// Scroll up as long as the end of the text leaves rows empty below it,
    /// but for the `below` that stay free.
    pub fn fill_from_above(&mut self, rows: &[VisRow], height: usize, below: usize) {
        let height = height.max(1);
        let below = below.min(height.saturating_sub(1) / 2);
        let most = (rows.len() + below).saturating_sub(height);
        self.scroll = self.scroll.min(most);
    }

    /// Typewriter scrolling: put the cursor's row in the middle of the pane
    /// (or as near as the top of the scene allows).
    pub fn centre_on_cursor(&mut self, rows: &[VisRow], height: usize) {
        let (r, _) = self.cursor_vis(rows);
        self.scroll = r.saturating_sub(height.max(1) / 2);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn words_are_stepped_over_and_deleted_whole() {
        let mut e = Editor::from_text("She didn't look back.");
        e.place(0, 21);
        e.word_left();
        assert_eq!(e.cx, 16, "the start of back");
        e.word_left();
        assert_eq!(e.cx, 11, "look");
        e.word_left();
        assert_eq!(e.cx, 4, "didn't is one word");
        e.word_right();
        assert_eq!(e.cx, 10);
        e.place(0, 16);
        e.delete_word_back();
        assert_eq!(e.lines[0], "She didn't back.");
        assert!(e.undo());
        assert_eq!(e.lines[0], "She didn't look back.");
        e.place(0, 4);
        e.delete_word_forward();
        assert_eq!(e.lines[0], "She  look back.");
        e.scene_end();
        assert_eq!((e.cy, e.cx), (0, 15));
        e.place(0, 6);
        assert!(e.select_word());
        assert_eq!(e.selected_text().as_deref(), Some("look"));
    }

    #[test]
    fn typing_after_word_deletion_has_its_own_undo_step() {
        for backwards in [false, true] {
            let mut e = Editor::from_text("old");
            if backwards {
                e.scene_end();
                e.delete_word_back();
            } else {
                e.delete_word_forward();
            }
            e.insert('n');
            e.insert('e');
            e.insert('w');
            assert!(e.undo());
            assert_eq!(e.text(), "");
            assert!(e.undo());
            assert_eq!(e.text(), "old");
        }
    }

    #[test]
    fn italics_and_bold_go_on_and_come_off() {
        let mut e = Editor::from_text("It was very late.");
        e.select((0, 7), (0, 11));
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.lines[0], "It was *very* late.");
        assert_eq!(e.selected_text().as_deref(), Some("very"));
        assert!(e.toggle_wrap("*"), "again takes it off");
        assert_eq!(e.lines[0], "It was very late.");
        // No selection: the word at the cursor.
        e.clear_selection();
        e.place(0, 13);
        assert!(e.toggle_wrap("**"));
        assert_eq!(e.lines[0], "It was very **late**.");
        // Italic inside bold isn't mistaken for taking the bold off.
        e.select((0, 14), (0, 18));
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.lines[0], "It was very ***late***.");
        assert!(e.toggle_wrap("*"), "and off again, leaving the bold");
        assert_eq!(e.lines[0], "It was very **late**.");
        let mut e = Editor::from_text("so ***bright*** now");
        e.place(0, 8);
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.lines[0], "so **bright** now");
        // Selected with its marks, too.
        let mut e = Editor::from_text("a *word* here");
        e.select((0, 2), (0, 8));
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.lines[0], "a word here");
        assert!(e.undo());
        assert_eq!(e.lines[0], "a *word* here", "one undo step");
        let mut e = Editor::from_text("***word***");
        e.select_all();
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.text(), "**word**");
    }

    #[test]
    fn select_all_takes_every_paragraph() {
        let mut e = Editor::from_text("One.\n\nTwo.");
        e.select_all();
        assert_eq!(e.selected_text().as_deref(), Some("One.\n\nTwo."));
    }

    use super::*;

    #[test]
    fn a_word_replaced_in_place_comes_back_with_one_undo() {
        let mut e = Editor::from_text("Teh cat sat.");
        e.replace_in_line(0, 0, 3, "The");
        assert_eq!(e.text(), "The cat sat.");
        assert_eq!((e.cy, e.cx), (0, 3));
        assert!(e.undo());
        assert_eq!(e.text(), "Teh cat sat.", "one step back is the whole fix");
        assert!(e.redo());
        assert_eq!(e.text(), "The cat sat.");
    }

    fn ed(s: &str) -> Editor {
        Editor::from_text(s)
    }

    fn numbered(n: usize) -> Editor {
        ed(&(0..n)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// A heading in a private note leaves the list around it open, from the key
    /// that makes it private to the one that doesn't.
    #[test]
    fn a_note_around_a_heading_is_known_at_once() {
        let mut e = ed("1. first\n%\n# private\n%%\n2. second\nand more");
        let known = |e: &Editor, what: &str| {
            let fresh = crate::clean::paragraphs(&e.lines);
            for (y, fresh) in fresh.into_iter().enumerate() {
                assert_eq!(e.at(y), fresh, "{what} {y}: {:?}", e.lines);
            }
        };
        known(&e, "before");
        (e.cy, e.cx) = (1, 1);
        e.insert('%');
        known(&e, "a note");
        e.backspace();
        known(&e, "a heading");
    }

    #[test]
    fn room_is_kept_below_the_cursor() {
        let mut e = numbered(40);
        let rows = e.layout(80);
        e.cy = 9;
        // Plain clamping leaves the cursor on the last of 10 rows...
        e.clamp_scroll(&rows, 10);
        assert_eq!(e.scroll, 0);
        // ...keeping room scrolls so three rows show beneath it.
        e.keep_room_below(&rows, 10, 3);
        assert_eq!(e.scroll, 3);
        assert_eq!(e.scroll + 10 - 1 - e.cy, 3);
        // Moving up inside the view doesn't scroll back.
        e.cy = 6;
        e.keep_room_below(&rows, 10, 3);
        assert_eq!(e.scroll, 3);
    }

    #[test]
    fn room_below_shrinks_on_a_short_pane() {
        let mut e = numbered(40);
        let rows = e.layout(80);
        e.cy = 3;
        e.keep_room_below(&rows, 4, 3);
        // A four-row pane can spare one row, not three.
        assert_eq!(e.scroll, 1);
    }

    #[test]
    fn typewriter_keeps_the_cursor_mid_pane() {
        let mut e = numbered(40);
        let rows = e.layout(80);
        e.cy = 25;
        e.centre_on_cursor(&rows, 11);
        assert_eq!(e.cy - e.scroll, 5);
        // Near the top there's nothing to scroll past.
        e.cy = 2;
        e.centre_on_cursor(&rows, 11);
        assert_eq!(e.scroll, 0);
    }

    #[test]
    fn no_selection_until_the_cursor_moves_off_the_anchor() {
        let mut e = ed("hello world");
        e.cx = 3;
        e.begin_select();
        assert!(!e.has_selection(), "anchor == cursor is not a selection");
        e.cx = 7;
        assert!(e.has_selection());
    }

    #[test]
    fn selection_is_ordered_regardless_of_drag_direction() {
        let mut e = ed("hello world");
        e.cx = 8;
        e.begin_select();
        e.cx = 2; // dragged backwards
        assert_eq!(e.selection(), Some(((0, 2), (0, 8))));
        assert_eq!(e.selected_text().as_deref(), Some("llo wo"));
    }

    #[test]
    fn selection_spans_lines() {
        let mut e = ed("one\ntwo\nthree");
        e.cy = 0;
        e.cx = 1;
        e.begin_select();
        e.cy = 2;
        e.cx = 3;
        assert_eq!(e.selected_text().as_deref(), Some("ne\ntwo\nthr"));
    }

    #[test]
    fn following_a_text_typed_elsewhere_undoes_by_the_word() {
        let mut e = ed("one\ntwo");
        for text in ["one\ntwo ", "one\ntwo b", "one\ntwo by", "one\ntwo by "] {
            e.follow(text);
        }
        assert_eq!((e.cy, e.cx), (1, 7));
        e.follow("one\nzwo by ");
        assert_eq!((e.cy, e.cx), (1, 1));
        e.follow("one\n\nzwo by ");
        assert!(e.undo() && e.text() == "one\nzwo by ");
        assert!(e.undo() && e.text() == "one\ntwo by ");
        assert!(e.undo() && e.text() == "one\ntwo ");
        assert!(e.undo() && e.text() == "one\ntwo");
        assert!(!e.undo());
        e.follow("one\ntwo");
        assert!(!e.undo(), "nothing changed");
    }

    #[test]
    fn row_selection_clips_to_the_visual_row() {
        let mut e = ed("aaaabbbbcccc");
        e.cx = 2;
        e.begin_select();
        e.cx = 10;
        // A wrapped row covering chars 4..8 is entirely inside the selection.
        let mid = VisRow {
            line: 0,
            start: 4,
            end: 8,
            pad: 0,
            lower: 0,
        };
        assert_eq!(e.row_selection(mid), Some((4, 8)));
        // The first row is only selected from char 2.
        let first = VisRow {
            line: 0,
            start: 0,
            end: 4,
            pad: 0,
            lower: 0,
        };
        assert_eq!(e.row_selection(first), Some((2, 4)));
        // A row past the selection end is untouched.
        let last = VisRow {
            line: 0,
            start: 10,
            end: 12,
            pad: 0,
            lower: 0,
        };
        assert_eq!(e.row_selection(last), None);
    }

    #[test]
    fn rows_outside_the_selected_lines_are_untouched() {
        let mut e = ed("one\ntwo\nthree");
        e.cy = 1;
        e.cx = 0;
        e.begin_select();
        e.cy = 1;
        e.cx = 3;
        assert_eq!(
            e.row_selection(VisRow {
                line: 0,
                start: 0,
                end: 3,
                pad: 0,
                lower: 0,
            }),
            None
        );
        assert_eq!(
            e.row_selection(VisRow {
                line: 2,
                start: 0,
                end: 5,
                pad: 0,
                lower: 0,
            }),
            None
        );
        assert_eq!(
            e.row_selection(VisRow {
                line: 1,
                start: 0,
                end: 3,
                pad: 0,
                lower: 0,
            }),
            Some((0, 3))
        );
    }

    fn typed(e: &mut Editor, s: &str) {
        for c in s.chars() {
            e.insert(c);
        }
    }

    #[test]
    fn undo_takes_back_a_word_at_a_time() {
        let mut e = ed("");
        typed(&mut e, "Wren ran ");
        typed(&mut e, "home");
        assert_eq!(e.text(), "Wren ran home");
        assert!(e.undo());
        assert_eq!(e.text(), "Wren ran ", "the last word goes first");
        assert!(e.undo());
        assert_eq!(e.text(), "Wren ", "a word and its space are one step");
        assert!(e.undo());
        assert_eq!(e.text(), "");
        assert!(!e.undo(), "nothing left");
        assert!(e.redo());
        assert!(e.redo());
        assert_eq!(e.text(), "Wren ran ");
    }

    #[test]
    fn deleting_is_its_own_step_and_a_new_edit_clears_redo() {
        let mut e = ed("");
        typed(&mut e, "hello");
        e.backspace();
        e.backspace();
        assert_eq!(e.text(), "hel");
        assert!(e.undo());
        assert_eq!(e.text(), "hello", "both backspaces undo together");
        assert!(e.undo());
        assert_eq!(e.text(), "");
        assert!(e.redo());
        typed(&mut e, "!");
        assert!(!e.redo(), "typing after an undo drops the redo");
    }

    #[test]
    fn typing_over_a_selection_replaces_it_and_undoes_in_one_step() {
        let mut e = ed("the grey lot");
        e.select((0, 4), (0, 8));
        assert_eq!(e.selected_text().as_deref(), Some("grey"));
        assert!(e.delete_selection());
        typed(&mut e, "empty");
        assert_eq!(e.text(), "the empty lot");
        assert!(e.undo());
        assert_eq!(e.text(), "the grey lot");
    }

    #[test]
    fn a_multi_paragraph_paste_lands_as_one_step_with_the_cursor_after_it() {
        let mut e = ed("ab");
        e.cx = 1;
        e.insert_str("1\n2\n3");
        assert_eq!(e.text(), "a1\n2\n3b");
        assert_eq!((e.cy, e.cx), (2, 1));
        assert!(e.undo());
        assert_eq!(e.text(), "ab");
    }

    #[test]
    fn replacing_the_whole_text_undoes() {
        let mut e = ed("old words");
        e.set_text("new words entirely");
        assert!(e.undo());
        assert_eq!(e.text(), "old words");
    }

    #[test]
    fn a_selection_across_paragraphs_deletes_cleanly() {
        let mut e = ed("one\ntwo\nthree");
        e.select((0, 1), (2, 2));
        assert!(e.delete_selection());
        assert_eq!(e.text(), "oree");
        assert_eq!((e.cy, e.cx), (0, 1));
    }

    #[test]
    fn clearing_drops_the_selection() {
        let mut e = ed("hello");
        e.begin_select();
        e.cx = 4;
        assert!(e.has_selection());
        e.clear_selection();
        assert!(!e.has_selection());
        assert_eq!(e.selected_text(), None);
    }
    #[test]
    fn end_stays_on_the_row_it_was_pressed_on() {
        let mut e = ed("one two three four five six");
        let rows = e.layout(10);
        assert!(rows.len() > 2, "{rows:?}");
        e.place(0, 1);
        e.end(&rows);
        assert_eq!(e.cursor_vis(&rows).0, 0, "still the first row");
        assert_eq!(e.cx, 7, "after the last word that shows on it");
        e.end(&rows);
        assert_eq!(e.cx, 7, "and pressing it again stays there");
        // The last row has nothing after it: its end is the paragraph's.
        e.scene_end();
        e.home(&rows);
        e.end(&rows);
        assert_eq!(e.cx, 27);
    }

    #[test]
    fn up_never_sticks_on_a_row_shorter_than_where_you_were() {
        // The second row is much shorter than the third.
        let mut e = ed("aaaa bbbb cc dddddddddd eeeeeeeee");
        let rows = e.layout(10);
        e.scene_end();
        let mut at = e.cursor_vis(&rows).0;
        while at > 0 {
            e.up(&rows);
            assert_eq!(e.cursor_vis(&rows).0, at - 1, "one row up: {rows:?}");
            at -= 1;
        }
        for want in 1..rows.len() {
            e.down(&rows);
            assert_eq!(e.cursor_vis(&rows).0, want, "one row down");
        }
    }

    #[test]
    fn a_click_past_the_end_of_a_wrapped_row_stays_on_it() {
        let mut e = ed("one two three four five six");
        let rows = e.layout(10);
        e.click(&rows, 0, 60);
        assert_eq!(e.cursor_vis(&rows).0, 0);
    }

    #[test]
    fn every_kind_of_line_break_in_a_paste_is_a_line_break() {
        // Word's manual line break is a vertical tab, and a web page can hold
        // the Unicode ones. Left out, they run two words into one.
        for br in [
            "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
        ] {
            let mut e = ed("");
            e.insert_str(&format!("the first line{br}the second"));
            assert_eq!(e.lines, ["the first line", "the second"], "{br:?}");
        }
    }

    #[test]
    fn a_word_with_its_accent_in_two_pieces_is_one_word() {
        // How a Mac spells "cafés" in a file: the accent is its own letter.
        let word = "cafe\u{301}s";
        let mut e = ed(&format!("{word} open"));
        e.word_right();
        assert_eq!(e.cx, 6);
        e.place(0, 2);
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.lines[0], format!("*{word}* open"));
        let mut e = ed(&format!("two {word} open"));
        e.place(0, 4);
        e.delete_word_forward();
        assert_eq!(e.lines[0], "two  open", "no accent left on its own");
    }

    /// An accent of its own, a joined emoji: the cursor never stops inside,
    /// where the next letter typed would pull it apart.
    #[test]
    fn left_and_right_step_over_a_whole_letter() {
        for letter in ["e\u{301}", "❤\u{fe0f}", "👩\u{200d}🚀", "क\u{94d}"] {
            let n = letter.chars().count();
            let mut e = ed(&format!("a{letter}b"));
            e.place(0, 1);
            e.right();
            assert_eq!(e.cx, 1 + n, "right over {letter:?}");
            e.left();
            assert_eq!(e.cx, 1, "left over {letter:?}");
        }
    }

    #[test]
    fn marks_go_against_the_words_not_the_spaces() {
        // A double click in many programs takes the space after the word too.
        let mut e = ed("It was very late.");
        e.select((0, 6), (0, 12));
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.text(), "It was *very* late.");
        assert_eq!(e.selected_text().as_deref(), Some("very"));
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.text(), "It was very late.");
        e.select((0, 6), (0, 7));
        assert!(!e.toggle_wrap("*"), "a space alone has nothing to mark");
        assert_eq!(e.text(), "It was very late.");
    }

    fn some_text(d: &mut crate::dice::Dice, most: usize) -> String {
        (0..d.below(most + 1))
            .map(|_| {
                if d.often(6) {
                    "\n"
                } else {
                    *d.pick(crate::dice::LETTERS)
                }
            })
            .collect()
    }

    /// Words with their marks but none of the spaces and breaks between
    /// them: what a move, a cut or an undo must never lose.
    fn letters(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// Two hundred thousand keys, pressed at random. Whatever is pressed:
    /// the page is laid out whole, the cursor is somewhere real, a cut put
    /// back is the same words, and undoing it all is the text it began with.
    #[test]
    fn random_keys_never_lose_a_word() {
        crate::dice::many(400, |seed, d| {
            let mut first = some_text(d, 160);
            let mut e = ed(&first);
            let width = 1 + d.below(40);
            let mut steps = 0;
            for turn in 0..500 {
                let rows = e.layout(width);
                let why = || format!("seed {seed}, key {turn}, width {width}");
                // Every letter is on one row, in order, and no row is too wide.
                let mut at = (0, 0);
                for r in &rows {
                    if r.line != at.0 {
                        assert_eq!(at.1, e.lines[at.0].chars().count(), "{}", why());
                        at = (at.0 + 1, 0);
                    }
                    assert_eq!((r.line, r.start), at, "{}", why());
                    let line = e.line_chars(r.line);
                    let row = &line[r.start..r.end];
                    let wide: usize = letters::widths(row).iter().sum();
                    let one = letters::after(row, 0) == row.len();
                    assert!(wide <= width || one, "{} {row:?}", why());
                    assert_eq!(letters::start_of(&line, r.start), r.start, "{}", why());
                    at.1 = r.end;
                }
                assert_eq!(at, (e.lines.len() - 1, e.line_len(e.lines.len() - 1)));
                let (row, _) = e.cursor_vis(&rows);
                assert_eq!(rows[row].line, e.cy, "{}", why());
                assert!(e.cx <= e.line_len(e.cy), "{}", why());

                let before = e.text();
                let depth = e.hist.undo.len();
                match d.below(27) {
                    0..=5 => e.insert(*d.pick(&['a', 'e', ' ', '\u{301}', '中', '*'])),
                    6 => e.newline(),
                    7 => e.backspace(),
                    8 => e.delete(),
                    9 => {
                        let paste = some_text(d, 30);
                        e.delete_selection();
                        let left = letters(&e.text()).chars().count();
                        e.insert_str(&paste);
                        let all = letters(&e.text()).chars().count();
                        assert_eq!(all, left + letters(&paste).chars().count(), "{}", why());
                    }
                    10 => {
                        // Cut, then paste in the same place.
                        let cut = e.selected_text().unwrap_or_default();
                        if e.delete_selection() {
                            e.insert_str(&cut);
                            assert_eq!(letters(&e.text()), letters(&before), "{}", why());
                        }
                    }
                    11 => {
                        if e.undo() {
                            assert!(e.redo(), "{}", why());
                            assert_eq!(e.text(), before, "{}", why());
                        }
                    }
                    12 => {
                        let mut n = 0;
                        while n < 4 && e.undo() {
                            n += 1;
                        }
                        for _ in 0..n {
                            assert!(e.redo(), "{}", why());
                        }
                        assert_eq!(e.text(), before, "{}", why());
                    }
                    13 => {
                        e.undo();
                    }
                    14 => {
                        e.up(&rows);
                        assert_eq!(e.cursor_vis(&rows).0, row.saturating_sub(1), "{}", why());
                    }
                    15 => {
                        e.down(&rows);
                        let want = (row + 1).min(rows.len() - 1);
                        assert_eq!(e.cursor_vis(&rows).0, want, "{}", why());
                    }
                    16 => {
                        e.end(&rows);
                        assert_eq!(e.cursor_vis(&rows).0, row, "{}", why());
                    }
                    17 => {
                        e.home(&rows);
                        assert_eq!(e.cursor_vis(&rows).0, row, "{}", why());
                    }
                    18 => {
                        e.left();
                        e.extend_from_here();
                    }
                    19 => e.word_left(),
                    20 => e.word_right(),
                    21 => {
                        let (r, c) = (d.below(rows.len() + 3), d.below(width + 9));
                        if d.often(50) {
                            e.click(&rows, r, c);
                        } else {
                            e.drag(&rows, r, c);
                        }
                    }
                    22 => {
                        let mark = *d.pick(&["*", "**"]);
                        e.toggle_wrap(mark);
                        let bare = |s: &str| s.replace('*', "");
                        assert_eq!(bare(&e.text()), bare(&before), "{}", why());
                    }
                    23 => e.delete_word_back(),
                    24 => e.delete_word_forward(),
                    25 => {
                        // Off to another scene and back, sometimes to find
                        // that another program wrote here meanwhile.
                        let mut now = before.clone();
                        if d.often(30) {
                            now.push_str(&some_text(d, 20));
                        }
                        let h = e.take_history();
                        // A step keeps the scene as it was, so what came from outside is
                        // the beginning only when nothing comes before it.
                        if h.undo.is_empty() {
                            first = now.clone();
                        }
                        e = ed(&now);
                        e.set_history(h);
                        assert_eq!(e.text(), now, "{}", why());
                    }
                    _ => {
                        let n = d.below(before.chars().count() + 1);
                        e.set_text(&before.chars().rev().take(n).collect::<String>());
                    }
                }
                steps += usize::from(e.hist.undo.len() > depth);
            }
            if steps < DEPTH {
                while e.undo() {}
                assert_eq!(e.text(), first, "seed {seed}: undone to where it began");
            }
        });
    }

    #[test]
    fn replacing_unicode_selection_or_pasting_across_paragraphs_is_one_undo_step() {
        for backwards in [false, true] {
            let mut e = ed("Café alpha\nβeta remains");
            let (a, b) = if backwards {
                ((1, 4), (0, 5))
            } else {
                ((0, 5), (1, 4))
            };
            e.select(a, b);
            e.replace_selection_with("λ\r\nnew");
            assert_eq!(e.text(), "Café λ\nnew remains");
            assert!(!e.has_selection());
            assert!(e.undo());
            assert_eq!(e.text(), "Café alpha\nβeta remains");
            assert!(e.redo());
            assert_eq!(e.text(), "Café λ\nnew remains");
        }
    }
    #[test]
    fn empty_selection_replacement_deletes_once_and_empty_paste_is_a_noop() {
        let mut e = ed("one two three");
        e.select((0, 4), (0, 8));
        e.replace_selection_with("");
        assert_eq!(e.text(), "one three");
        assert!(e.undo());
        assert_eq!(e.text(), "one two three");
        assert!(!e.undo());
        e.replace_selection_with("");
        assert!(!e.undo());
    }
}

#[cfg(test)]
mod operation_tests {
    use super::*;
    fn editor(s: &str) -> Editor {
        let mut e = Editor::from_text(s);
        e.measure_operations(true);
        e
    }
    fn counts(e: &mut Editor, origin: Origin) -> Counts {
        e.take_mutations()
            .into_iter()
            .filter(|m| m.origin == origin)
            .fold(Counts::default(), |mut a, m| {
                a.plus(m.counts);
                a
            })
    }
    #[test]
    fn every_real_keyboard_operation_is_observable_before_flush() {
        let mut e = editor("");
        for c in "hello world".chars() {
            e.insert(c);
        }
        let c = counts(&mut e, Origin::Typing);
        assert_eq!((c.added, c.removed, c.inserted_chars), (2, 0, 11));
        assert!(e.take_mutations().is_empty());
    }
    #[test]
    fn undo_and_redo_replay_the_group_not_the_whole_scene() {
        let mut e = editor("existing prose ");
        e.scene_end();
        e.insert_str("new words");
        let c = counts(&mut e, Origin::Paste);
        assert_eq!(c.added, 2);
        e.undo();
        let c = counts(&mut e, Origin::Undo);
        assert_eq!((c.added, c.removed), (0, 2));
        e.redo();
        let c = counts(&mut e, Origin::Redo);
        assert_eq!((c.added, c.removed), (2, 0));
    }
    #[test]
    fn replacing_selection_and_word_deletion_are_real_operations() {
        let mut e = editor("cat here");
        e.select((0, 0), (0, 3));
        e.replace_selection_with("dog");
        let c = counts(&mut e, Origin::Paste);
        assert_eq!((c.added, c.removed), (1, 1));
        e.scene_end();
        e.delete_word_back();
        assert_eq!(counts(&mut e, Origin::Typing).removed, 1);
    }
    #[test]
    fn formatting_does_not_become_new_words() {
        let mut e = editor("hello");
        e.place(0, 2);
        assert!(e.toggle_wrap("**"));
        let c = counts(&mut e, Origin::Formatting);
        assert_eq!((c.added, c.removed), (0, 0));
    }
    #[test]
    fn programmatic_adoption_is_not_input_and_old_undo_is_unknown() {
        let mut e = editor("before");
        e.set_text("externally changed text");
        assert!(e.take_mutations().is_empty());
        e.undo();
        assert_eq!(counts(&mut e, Origin::Undo).gaps, 1);
    }
    #[test]
    fn disabled_measurement_does_not_collect_history_or_copied_text() {
        let mut e = Editor::from_text("");
        e.insert_str("unmeasured");
        assert!(e.take_mutations().is_empty());
        e.measure_operations(true);
        e.undo();
        assert_eq!(counts(&mut e, Origin::Undo).gaps, 1);
    }
    #[test]
    fn deletion_and_newline_merge_boundary_units_are_conserved() {
        let mut e = editor("one\ntwo");
        e.place(1, 0);
        e.backspace();
        let c = counts(&mut e, Origin::Typing);
        assert_eq!(c.removed, 1);
        e.place(0, 3);
        e.newline();
        let c = counts(&mut e, Origin::Typing);
        assert_eq!(c.added, 1);
    }
    #[test]
    fn independent_editors_keep_independent_operation_queues() {
        let mut a = editor("");
        let mut b = editor("");
        a.insert_str("one two");
        b.insert_str("three");
        assert_eq!(counts(&mut a, Origin::Paste).added, 2);
        assert_eq!(counts(&mut b, Origin::Paste).added, 1);
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    #[test]
    fn replacing_in_many_rows_reads_the_scene_a_few_times_not_once_for_each() {
        let rows = 400;
        let mut e = Editor::from_text(&"cat\n".repeat(rows));
        crate::clean::PARAGRAPH_READS.set(0);
        let n = e.replace_matches("cat", "dog", crate::search::Opts::default());
        assert_eq!(n, rows);
        assert_eq!(e.text(), "dog\n".repeat(rows));
        let reads = crate::clean::PARAGRAPH_READS.get();
        assert!(reads > 0 && reads < rows * 20, "{reads}");
    }

    #[test]
    fn find_ranges_do_not_replace_unchanged_scene_words() {
        let mut e = Editor::from_text("cat beside a cat\nunchanged words");
        e.measure_operations(true);
        assert_eq!(
            e.replace_matches("cat", "dog", crate::search::Opts::default()),
            2
        );
        assert_eq!(e.text(), "dog beside a dog\nunchanged words");
        let c = e.take_mutations()[0];
        assert_eq!(c.origin, Origin::Replace);
        assert_eq!((c.counts.added, c.counts.removed), (2, 2));
        e.undo();
        let c = e.take_mutations()[0];
        assert_eq!(c.origin, Origin::Undo);
        assert_eq!((c.counts.added, c.counts.removed), (2, 2));
    }
    #[test]
    fn replacing_in_a_scene_writes_the_same_signs_as_in_the_project() {
        let text = "“Don’t,” she said. “Don’t.”\nHe waited… and waited...";
        for (query, with) in [
            ("don't", "won't"),
            ("waited...", "slept..."),
            ("Don't", "Do"),
        ] {
            let opts = crate::search::Opts {
                whole_words: false,
                match_case: false,
            };
            let mut e = Editor::from_text(text);
            let n = e.replace_matches(query, with, opts);
            assert_eq!(
                (e.text(), n),
                crate::search::replace_all(text, query, with, opts)
            );
            assert_eq!(n, 2, "{query}");
            assert!(e.undo());
            assert_eq!(e.text(), text);
        }
    }

    #[test]
    fn multiline_unicode_replacements_keep_original_range_identity() {
        let mut e = Editor::from_text("猫 cat\ncat later");
        e.measure_operations(true);
        assert_eq!(
            e.replace_matches("cat", "dog\nnew", crate::search::Opts::default()),
            2
        );
        assert_eq!(e.text(), "猫 dog\nnew\ndog\nnew later");
        let c = e.take_mutations()[0].counts;
        assert_eq!((c.added, c.removed), (4, 2));
        e.undo();
        assert_eq!(e.text(), "猫 cat\ncat later");
    }
    #[test]
    fn toggling_instrumentation_cannot_mix_measured_and_unmeasured_history() {
        let mut e = Editor::from_text("");
        e.measure_operations(true);
        e.insert('a');
        e.take_mutations();
        e.measure_operations(false);
        e.insert('b');
        e.measure_operations(true);
        e.undo();
        assert_eq!(e.text(), "a");
        assert_eq!(e.take_mutations()[0].counts.gaps, 1);
        e.undo();
        assert_eq!(e.take_mutations()[0].counts.removed, 1);
    }
    #[test]
    fn verified_batch_receipt_is_reversible_without_recounting_untouched_words() {
        let mut e = Editor::from_text("old beside unchanged words");
        e.measure_operations(true);
        let receipt = Counts {
            added: 1,
            removed: 1,
            inserted_chars: 3,
            deleted_chars: 3,
            operations: 1,
            ..Counts::default()
        };
        e.set_text_from_measured_operation("new beside unchanged words", Origin::Replace, receipt);
        assert_eq!(e.take_mutations()[0].counts, receipt);
        e.undo();
        assert_eq!(e.take_mutations()[0].counts, receipt.inverse());
        e.redo();
        assert_eq!(e.take_mutations()[0].counts, receipt);
    }
}

#[cfg(test)]
mod revision_stamp_tests {
    use super::*;
    #[test]
    fn source_versions_do_not_rollback_on_undo_or_transfer_to_a_reopened_buffer() {
        let mut editor = Editor::from_text("Café 🦊.");
        let original = editor.text();
        let before = editor.revision_stamp();
        editor.right();
        assert_eq!(editor.revision_stamp(), before);
        editor.insert('x');
        assert_ne!(editor.revision_stamp(), before);
        assert!(editor.undo());
        assert_eq!(editor.text(), original);
        assert_ne!(editor.revision_stamp(), before);
        assert_ne!(Editor::from_text(&original).revision_stamp(), before);
        assert!(
            editor.take_mutations().is_empty(),
            "version metadata is never fabricated editing credit"
        );
    }

    #[test]
    fn pasted_text_comes_in_clean() {
        let mut e = Editor::from_text("Ada said ");
        e.place(0, 9);
        e.insert_str("hi\tthere\u{7}\r\nnext\rlast\u{1b}");
        assert_eq!(e.lines, vec!["Ada said hi there", "next", "last"]);
        assert_eq!((e.cy, e.cx), (2, 4), "the cursor ends after what went in");
    }

    #[test]
    fn a_tab_in_a_loaded_scene_stays_and_takes_no_room() {
        let mut e = Editor::from_text("a\tb");
        assert_eq!(e.lines[0], "a\tb", "loading never changes the words");
        let rows = e.layout(2);
        assert_eq!(
            rows.len(),
            1,
            "the tab draws as nothing, so a and b fit: {rows:?}"
        );
        e.place(0, 3);
        assert_eq!(e.cursor_vis(&rows), (0, 2));
    }

    #[test]
    fn the_cursor_and_the_wrap_agree_on_accents() {
        // "café" written with a combining accent: four letters, five chars.
        let text = "cafe\u{301} cafe\u{301}";
        let mut e = Editor::from_text(text);
        let rows = e.layout(4);
        assert_eq!((rows[0].start, rows[0].end), (0, 5), "{rows:?}");
        let wide = e.layout(20);
        e.place(0, 11);
        assert_eq!(e.cursor_vis(&wide), (0, 9), "the end of the second café");
        // Down and up land after the accent, never between it and its letter.
        e.go_to(&wide, 0, 4);
        assert_eq!(e.cx, 5);
        e.go_to(&wide, 0, 9);
        assert_eq!(e.cx, 11);
    }
    #[test]
    fn rc36_cr214_034() {
        let mut a = Editor::from_text("hello");
        a.place(0, 5);
        a.insert('!');
        let mut b = a.clone();

        // Unchanged reads stay stable on both, and clones do not share cache identity.
        assert_eq!(a.revision_stamp(), a.revision_stamp());
        assert_eq!(b.revision_stamp(), b.revision_stamp());
        assert_ne!(
            a.revision_stamp(),
            b.revision_stamp(),
            "cloned editor must have a distinct instance identity"
        );

        // Diverge both with the same number of edits: stamps must remain distinct.
        a.insert('a');
        b.insert('b');
        assert_ne!(a.text(), b.text());
        assert_ne!(
            a.revision_stamp(),
            b.revision_stamp(),
            "diverging edits on original and clone must not collide"
        );

        // Undo history is retained on the clone.
        assert!(b.undo());
        assert_eq!(b.text(), "hello");
    }

    #[test]
    fn cr264_4972265687_undo_redo_preserves_later_metadata_edits() {
        let mut ed = Editor::from_text("old body");
        let a = Some("synopsis: A".to_owned());
        let b = Some("synopsis: B".to_owned());
        let c = Some("synopsis: C".to_owned());
        let d = Some("synopsis: D".to_owned());
        ed.set_text_with_meta("new body", Origin::Restore, (a.clone(), b));

        // Writer changes Details from B to C, then undoes and redoes: must recover C.
        assert_eq!(
            ed.undo_step_with_meta(Some(c.clone())),
            Some(Some(a.clone()))
        );
        assert_eq!(ed.text(), "old body");
        // Writer changes Details from A to D before redoing: must recover C, then undo back to D.
        assert_eq!(ed.redo_step_with_meta(Some(d.clone())), Some(Some(c)));
        assert_eq!(ed.text(), "new body");
        assert_eq!(
            ed.undo_step_with_meta(Some(Some("synopsis: C".to_owned()))),
            Some(Some(d))
        );
    }

    #[test]
    fn cr264_4974106368_body_only_restore_does_not_attach_unchanged_meta() {
        let mut ed = Editor::from_text("before");
        ed.set_text_with_meta(
            "after",
            Origin::Programmatic,
            (Some("A".into()), Some("A".into())),
        );
        assert_eq!(ed.undo_step(), Some(None));
        assert_eq!(ed.text(), "before");

        ed.set_text_with_meta(
            "after2",
            Origin::Programmatic,
            (Some("A".into()), Some("B".into())),
        );
        assert_eq!(ed.undo_step(), Some(Some(Some("A".into()))));
    }
}

#[test]
fn desk_fix_many_hits_in_one_scene() {
    crate::dice::ends_within(15, || {
        let original = "a ".repeat(50_000);
        let mut e = Editor::from_text(&original);
        e.place(0, 4);
        assert_eq!(
            e.replace_matches("a", "ink", crate::search::Opts::LOOSE),
            50000
        );
        assert_eq!(e.text(), "ink ".repeat(50000));
        assert_eq!((e.cy, e.cx), (0, 4));
        e.undo();
        assert_eq!(e.text(), original);
    });
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r8_a_replacement_in_a_plain_text_box_gets_no_signs_of_its_own() {
        let mut e = Editor::from_text("cat");
        let opts = crate::search::Opts::default();
        assert_eq!(e.replace_matches("cat", "1. cat", opts), 1);
        assert_eq!(e.text(), "1. cat");
        // In a scene the number stays one of the words.
        let mut e = Editor::from_scene("cat");
        assert_eq!(e.replace_matches("cat", "1. cat", opts), 1);
        assert_eq!(e.text().trim_end(), "1\\. cat");
    }

    #[test]
    fn r8_a_pasted_star_makes_nothing_italic_with_one_that_was_there() {
        for (line, at, paste, whole) in [
            ("\\*", 2, "word*", "*word*"),
            ("*", 1, "word*", "*word*"),
            ("2 * 3 and 4", 11, "* 5*", "2 * 3 and 4* 5*"),
            ("*", 1, "word*\nnext", "*word*\nnext"),
        ] {
            let mut e = Editor::from_text(line);
            e.clean = true;
            e.cx = at;
            e.insert_str(paste);
            let shown: Vec<String> = (0..e.lines.len())
                .map(|y| e.face(y).cells.iter().map(|c| c.c).collect())
                .collect();
            assert_eq!(shown.join("\n"), whole, "{line:?} + {paste:?}");
        }
        // A link can still have its address pasted.
        let mut e = Editor::from_text("[home]()");
        e.clean = true;
        e.cx = 7;
        e.insert_str("https://example.org/a*b");
        assert_eq!(e.text().trim_end(), "[home](https://example.org/a*b)");
    }

    #[test]
    fn r2_pasted_space_stays_outside_emphasis() {
        let mut e = Editor::from_text("*word*");
        e.clean = true;
        e.cx = 5;
        e.insert_str(" ");
        assert_eq!(e.text().trim_end_matches('\n'), "*word* ");
    }
}
