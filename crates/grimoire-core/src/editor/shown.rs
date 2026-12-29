//! The page in clean text: the marks are out of sight, and the cursor, the
//! wrap and every change go by what is seen. [`crate::clean`] knows one line;
//! this knows the whole text.

use super::{Edit, Editor, VisRow};
use crate::clean::{self, Block, Line, Look, Side};
use crate::letters;
use crate::measure::Origin;
use std::time::Instant;

/// A row's place in the text: its cells, and the columns each takes.
struct Row {
    line: Line,
    first: usize,
    last: usize,
    wide: Vec<usize>,
}

/// Is a line inside a fence of three backticks, or the fence itself? What
/// stands there is source, and shown as it is.
fn fenced(lines: &[String], y: usize) -> bool {
    if !lines.iter().any(|l| l.starts_with("```")) {
        return false;
    }
    let mut at = 0;
    while at <= y {
        if let Some(end) = clean::fence_end(lines, at) {
            if y <= end {
                return true;
            }
            at = end;
        }
        at += 1;
    }
    false
}

/// [`fenced`] for every line at once.
pub(super) fn fences(lines: &[String]) -> Vec<bool> {
    let mut out = vec![false; lines.len()];
    let mut at = 0;
    while at < lines.len() {
        if let Some(end) = clean::fence_end(lines, at) {
            out[at..=end].fill(true);
            at = end;
        }
        at += 1;
    }
    out
}

impl Editor {
    /// Line `y` the way the page shows it.
    pub fn face(&self, y: usize) -> Line {
        let Some(text) = self.lines.get(y) else {
            return Line::as_typed("");
        };
        if self.clean && !fenced(&self.lines, y) {
            Line::read(text)
        } else {
            Line::as_typed(text)
        }
    }

    /// Put `new` in as a paragraph of its own after the one the cursor is in, or
    /// in the empty line it's in. The cursor goes to its end, and it's one step to
    /// undo. False inside a note to yourself, where it would be out of sight.
    pub fn insert_paragraph(&mut self, new: &str) -> bool {
        let mut at = 0;
        loop {
            // A fence is one block, wherever in it the cursor is.
            let end = clean::fence_end(&self.lines, at).unwrap_or(at);
            if end >= self.cy {
                at = end;
                break;
            }
            at = end + 1;
        }
        let empty = at == self.cy && self.lines[at].trim().is_empty();
        let mut lines = self.lines[..at + usize::from(!empty)].to_vec();
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        let y = lines.len();
        lines.push(new.to_string());
        let after = &self.lines[at + 1..];
        if after.first().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.extend_from_slice(after);
        let text = lines.join("\n");
        // Notes are read the way every export reads them: a `%%` with no
        // partner hides nothing after its own line.
        let start: usize = lines[..y].iter().map(|l| l.len() + 1).sum();
        let mut notes = crate::notes::note_ranges(&text).into_iter();
        if notes.any(|(from, to)| from < start && start < to) {
            return false;
        }
        self.set_text(&text);
        self.place(y, new.chars().count());
        true
    }

    /// What is shown for a thing in line `y` that isn't a letter.
    pub fn said(&self, y: usize, cell: &clean::Cell) -> Option<String> {
        if !cell.kind.whole() {
            return None;
        }
        let chars: Vec<char> = self.lines[y].chars().collect();
        clean::shown(cell, &chars, &|key| self.names.get(key).cloned())
    }

    /// The columns each cell of a line takes.
    fn cell_widths(&self, y: usize, line: &Line) -> Vec<usize> {
        let mut wide = letters::widths(&line.letters());
        for (w, cell) in wide.iter_mut().zip(&line.cells) {
            if let Some(said) = self.said(y, cell) {
                *w = letters::widths(&said.chars().collect::<Vec<_>>())
                    .iter()
                    .sum();
            }
        }
        wide
    }

    /// The rows of line `y`. `source`: it stands in a fence, as [`fences`] says.
    pub(super) fn wrap_clean(&self, y: usize, source: bool, width: usize, rows: &mut Vec<VisRow>) {
        let line = if source {
            Line::as_typed(&self.lines[y])
        } else {
            Line::read(&self.lines[y])
        };
        let wide = self.cell_widths(y, &line);
        let shown = line.letters();
        let sign: Vec<char> = line.block.shown().chars().collect();
        let hang: usize = letters::widths(&sign).iter().sum();
        // On a very narrow page the words matter more than where they begin.
        let hang = if hang * 3 > width { 0 } else { hang };
        let times = self.times(&line);
        let room = (width - hang) / times;
        let room = room.max(1);
        let len = self.line_len(y);
        let mut first = 0;
        let mut start = 0;
        loop {
            let (mut w, mut last, mut good) = (0, first, None);
            while last < shown.len() && w + wide[last] <= room {
                w += wide[last];
                last += 1;
                if last < shown.len() && letters::may_break(&shown, last) {
                    good = Some(last);
                }
            }
            if last < shown.len() {
                last = good.unwrap_or(last.max(letters::after(&shown, first)));
            }
            let done = last >= shown.len();
            let mut used: usize = wide[first..last].iter().sum();
            if !done && shown[last - 1] == ' ' {
                used -= 1;
            }
            let spare = room.saturating_sub(used);
            let end = if done { len } else { line.cells[last - 1].to };
            rows.push(VisRow {
                line: y,
                start,
                end,
                pad: hang
                    + times
                        * match line.side {
                            Side::Left => 0,
                            Side::Centre => spare / 2,
                            Side::Right => spare,
                        },
                lower: 0,
            });
            if times > 1 {
                rows.push(VisRow {
                    line: y,
                    start,
                    end,
                    pad: 0,
                    lower: 1,
                });
            }
            if done {
                for lower in 1..=self.picture_rows(y, &line) {
                    rows.push(VisRow {
                        line: y,
                        start,
                        end,
                        pad: 0,
                        lower,
                    });
                }
                break;
            }
            (first, start) = (last, end);
        }
    }

    /// The file of the picture that has line `y` to itself, if it is shown.
    pub fn picture_at(&self, y: usize, line: &Line) -> Option<&str> {
        let alone = matches!(&line.cells[..], [cell] if cell.kind == clean::Kind::Picture);
        let text = self.lines.get(y).filter(|_| alone)?;
        let found = crate::pictures::alone(Side::of(text).1)?;
        Some(found.file).filter(|file| self.pictures.contains_key(*file))
    }

    fn picture_rows(&self, y: usize, line: &Line) -> u16 {
        let file = self.picture_at(y, line);
        file.map_or(0, |file| self.pictures[file])
    }

    /// How many columns a letter of this line takes for each it has.
    fn times(&self, line: &Line) -> usize {
        let large = matches!(line.block, Block::Heading(1 | 2));
        1 + usize::from(self.big && large)
    }

    fn row(&self, r: &VisRow) -> Row {
        let line = self.face(r.line);
        let wide = self.cell_widths(r.line, &line);
        let first = line.cells.partition_point(|c| c.from < r.start);
        let last = line.slot(r.end).max(first);
        Row {
            line,
            first,
            last,
            wide,
        }
    }

    /// The column of the cursor in its row.
    pub(super) fn column_clean(&self, r: &VisRow) -> usize {
        let row = self.row(r);
        let upto = row.line.slot(self.cx).clamp(row.first, row.last);
        r.pad + self.times(&row.line) * row.wide[row.first..upto].iter().sum::<usize>()
    }

    pub(super) fn go_to_clean(&mut self, rows: &[VisRow], i: usize, col: usize) {
        let r = rows[i];
        let row = self.row(&r);
        let shown = row.line.letters();
        let col = col.saturating_sub(r.pad) / self.times(&row.line);
        let mut w = 0;
        let mut k = row.first;
        while k < row.last {
            let next = letters::after(&shown, k).min(row.last);
            w += row.wide[k..next].iter().sum::<usize>();
            if w > col {
                break;
            }
            k = next;
        }
        self.settle();
        self.cy = r.line;
        self.cx = if k == row.last && k > row.first && self.wraps_on(rows, i) {
            if shown[k - 1] == ' ' {
                row.line.place(k - 1)
            } else {
                self.at_end = true;
                r.end
            }
        } else {
            row.line.place(k)
        };
    }

    /// The first place in a line where the cursor may stand.
    pub(super) fn line_start(&self, y: usize) -> usize {
        if self.clean { self.face(y).place(0) } else { 0 }
    }

    pub(super) fn step_clean(&mut self, on: bool) {
        match self.face(self.cy).step(self.cx, on) {
            Some(x) => self.cx = x,
            None if on && self.cy + 1 < self.lines.len() => {
                self.cy += 1;
                self.cx = self.line_start(self.cy);
            }
            None if !on && self.cy > 0 => {
                self.cy -= 1;
                self.cx = self.face(self.cy).end();
            }
            None => {}
        }
        self.settle();
    }

    pub(super) fn word_clean(&mut self, on: bool) {
        let line = self.face(self.cy);
        let shown = line.letters();
        let whole = |k: usize| line.cells[k].kind.whole();
        let gap = |k: usize| !whole(k) && !letters::in_word(&shown, k);
        let mut k = line.slot(self.cx);
        if on {
            if k >= shown.len() {
                return self.step_clean(true);
            }
            while k < shown.len() && gap(k) {
                k += 1;
            }
            if k < shown.len() && whole(k) {
                k += 1;
            } else {
                while k < shown.len() && letters::in_word(&shown, k) {
                    k += 1;
                }
            }
        } else {
            if k == 0 {
                return self.step_clean(false);
            }
            while k > 0 && gap(k - 1) {
                k -= 1;
            }
            if k > 0 && whole(k - 1) {
                k -= 1;
            } else {
                while k > 0 && letters::in_word(&shown, k - 1) {
                    k -= 1;
                }
            }
        }
        self.cx = line.place(k);
        self.settle();
    }

    /// What the next letter typed will look like: italic, bold.
    pub fn look(&self) -> Look {
        self.look
            .unwrap_or_else(|| self.face(self.cy).look_at(self.cx))
    }

    /// The nearest place to char `ch` of a line where the cursor may stand.
    pub fn stand(&self, line: usize, ch: usize) -> usize {
        if self.clean && line < self.lines.len() {
            self.face(line).stand(ch)
        } else {
            ch
        }
    }

    fn take(&mut self, now: clean::Changed) {
        self.lines[self.cy] = now.line;
        self.cx = now.x;
        self.edited();
        self.look = now.look;
    }

    /// False where a line is shown as it is, and the plain way is right.
    pub(super) fn insert_clean(&mut self, ch: char) -> bool {
        if !self.clean || fenced(&self.lines, self.cy) {
            return false;
        }
        let look = self.look();
        self.remember(if ch.is_whitespace() {
            Edit::Space
        } else {
            Edit::Letter
        });
        let here = (self.cy, self.cx);
        self.measure_range(here, here, &ch.to_string(), Origin::Typing);
        let now = clean::insert(&self.lines[self.cy], self.cx, &ch.to_string(), look);
        self.take(now);
        true
    }

    /// Enter: a new paragraph. A list or a poem goes on, and Enter on an empty
    /// line of one ends it.
    pub(super) fn newline_clean(&mut self) -> bool {
        if !self.clean || fenced(&self.lines, self.cy) {
            return false;
        }
        let line = self.face(self.cy);
        let look = self.look();
        let listed = matches!(line.block, Block::Quote | Block::Bullet | Block::Number(_));
        self.remember(Edit::Whole);
        if listed && line.cells.is_empty() {
            self.lines[self.cy] = line.side.sign().to_string();
            self.cx = self.line_len(self.cy);
            self.edited();
            return true;
        }
        let here = (self.cy, self.cx);
        self.measure_range(here, here, "\n", Origin::Typing);
        let (one, two, _) = clean::split(&self.lines[self.cy], self.cx);
        let at_start = line.slot(self.cx) == 0;
        let at_end = line.slot(self.cx) == line.cells.len();
        let (one, block) = match line.block {
            // An empty line above a heading isn't one, and neither is what
            // comes after it.
            Block::Heading(_) if at_start && !at_end => (line.side.sign().to_string(), line.block),
            Block::Heading(_) if at_end => (one, Block::Text),
            Block::Number(n) => (one, Block::Number(n + 1)),
            block => (one, block),
        };
        let two = format!("{}{}{two}", line.side.sign(), block.sign());
        self.lines[self.cy] = one;
        self.lines.insert(self.cy + 1, two);
        self.cy += 1;
        self.count_on(self.cy);
        self.cx = self.line_start(self.cy);
        self.edited();
        let said = self.face(self.cy).look_at(self.cx);
        self.look = (said != look).then_some(look);
        true
    }

    /// The numbers of a list go up by one from line `y` on.
    fn count_on(&mut self, y: usize) {
        let Block::Number(mut n) = Line::read(&self.lines[y]).block else {
            return;
        };
        for y in y + 1..self.lines.len() {
            let line = Line::read(&self.lines[y]);
            let Block::Number(was) = line.block else {
                break;
            };
            n += 1;
            if was != n {
                self.lines[y] = clean::become_block(&self.lines[y], line.side, Block::Number(n)).0;
            }
        }
    }

    /// Shift+Enter: a new line in the same paragraph.
    pub fn line_break(&mut self) {
        let line = Line::read(&self.lines[self.cy]);
        if line.block == Block::Quote || line.slot(self.cx) == 0 {
            // Each line of a poem is a line already.
            return self.newline();
        }
        if fenced(&self.lines, self.cy) {
            return self.newline();
        }
        self.remember(Edit::Whole);
        let here = (self.cy, self.cx);
        self.measure_range(here, here, "\n", Origin::Typing);
        let look = self.look();
        let (one, two, _) = clean::split(&self.lines[self.cy], self.cx);
        // A sign at the start of a line means something, and here it's a word.
        let two = if Block::of(&two).1 > 0 || two.starts_with('{') {
            format!("\\{two}")
        } else {
            two
        };
        self.lines[self.cy] = format!("{one}\\");
        self.lines.insert(self.cy + 1, two);
        self.cy += 1;
        self.cx = self.line_start(self.cy);
        self.edited();
        if self.clean {
            let said = self.face(self.cy).look_at(self.cx);
            self.look = (said != look).then_some(look);
        }
    }

    pub(super) fn backspace_clean(&mut self) -> bool {
        if !self.clean || fenced(&self.lines, self.cy) {
            return false;
        }
        let line = self.face(self.cy);
        let k = line.slot(self.cx);
        if k == 0 {
            // First what the paragraph is, then the paragraph itself.
            if line.block != Block::Text || line.side != Side::Left {
                let side = if line.block == Block::Text {
                    Side::Left
                } else {
                    line.side
                };
                self.remember(Edit::Whole);
                self.lines[self.cy] =
                    clean::become_block(&self.lines[self.cy], side, Block::Text).0;
                self.cx = self.line_start(self.cy);
                self.edited();
            } else if self.cy > 0 {
                self.remember(Edit::Delete);
                self.cy -= 1;
                self.cx = self.line_len(self.cy);
                self.join_next();
            }
            return true;
        }
        if line.cells[k - 1].kind.whole() {
            let to = line.place(k);
            self.select((self.cy, line.cells[k - 1].from), (self.cy, to));
            return true;
        }
        let from = letters::rubbed_out(&line.letters(), k);
        self.rub_out(line.cells[from].from, line.cells[k - 1].to);
        true
    }

    pub(super) fn delete_clean(&mut self) -> bool {
        if !self.clean || fenced(&self.lines, self.cy) {
            return false;
        }
        let line = self.face(self.cy);
        let k = line.slot(self.cx);
        if k == line.cells.len() {
            if self.cy + 1 < self.lines.len() {
                self.remember(Edit::Delete);
                self.join_next();
            }
            return true;
        }
        if line.cells[k].kind.whole() {
            self.select((self.cy, self.cx), (self.cy, line.cells[k].to));
            return true;
        }
        let to = letters::after(&line.letters(), k);
        self.rub_out(line.cells[k].from, line.cells[to - 1].to);
        true
    }

    fn rub_out(&mut self, from: usize, to: usize) {
        self.remember(Edit::Delete);
        self.measure_range((self.cy, from), (self.cy, to), "", Origin::Typing);
        let now = clean::delete(&self.lines[self.cy], from, to);
        self.take(now);
    }

    /// This paragraph and the next one, as one; undo is the caller's.
    fn join_next(&mut self) {
        let end = (self.cy, self.line_len(self.cy));
        self.measure_range(end, (self.cy + 1, 0), "", Origin::Typing);
        let next = self.lines.remove(self.cy + 1);
        let now = clean::join(&self.lines[self.cy], &next);
        self.take(now);
    }

    /// The text without what is selected; undo and the count are the caller's.
    pub(super) fn cut_clean(&mut self, from: (usize, usize), to: (usize, usize)) -> bool {
        if !self.clean {
            return false;
        }
        let source = fences(&self.lines);
        let (a, b) = (source[from.0], source[to.0]);
        if a && b {
            return false;
        }
        if a || b {
            // Source is cut to the letter, and what's left of prose keeps its marks whole.
            let (first, last) = (&self.lines[from.0], &self.lines[to.0]);
            let mut line: String = if a {
                first.chars().take(from.1).collect()
            } else {
                clean::delete(first, from.1, usize::MAX).line
            };
            let x = line.chars().count();
            if b {
                line.extend(last.chars().skip(to.1));
            } else {
                line.push_str(&clean::delete(last, 0, to.1).line);
            }
            self.lines.splice(from.0..=to.0, [line]);
            (self.cy, self.cx) = (from.0, x);
            self.edited();
            return true;
        }
        let first = clean::delete(&self.lines[from.0], from.1, usize::MAX);
        let mut now = if from.0 == to.0 {
            clean::delete(&self.lines[from.0], from.1, to.1)
        } else {
            let last = clean::delete(&self.lines[to.0], 0, to.1);
            let keeps = self.face(from.0).slot(from.1) > 0;
            // A paragraph that goes altogether takes what it was with it.
            let line = Line::read(&first.line);
            let left = if keeps {
                first.line.clone()
            } else {
                line.side.sign().to_string()
            };
            clean::join(&left, &last.line)
        };
        now.look = first.look.or(now.look);
        let same = Line::read(&now.line).look_at(now.x);
        now.look = now.look.filter(|look| *look != same);
        self.lines.splice(from.0..=to.0, [String::new()]);
        self.cy = from.0;
        self.take(now);
        true
    }

    /// Several paragraphs put in at the cursor. The marks on both sides stay
    /// whole.
    pub(super) fn put_lines_clean(&mut self, parts: &[&str]) -> bool {
        if !self.clean || parts.is_empty() || fenced(&self.lines, self.cy) {
            return false;
        }
        if let [part] = parts {
            let now = clean::insert(&self.lines[self.cy], self.cx, part, self.look());
            self.take(now);
            self.hist.last = Some((Edit::Whole, Instant::now()));
            return true;
        }
        let (one, two, _) = clean::split(&self.lines[self.cy], self.cx);
        let mut lines: Vec<String> = parts.iter().map(|s| (*s).to_string()).collect();
        let last = lines.len() - 1;
        let x = lines[last].chars().count();
        lines[0].insert_str(0, &one);
        lines[last].push_str(&two);
        self.lines.splice(self.cy..=self.cy, lines);
        self.cy += last;
        self.cx = x;
        self.edited();
        self.hist.last = Some((Edit::Whole, Instant::now()));
        true
    }

    /// What is selected, with its marks whole.
    pub(super) fn copy_clean(&self, from: (usize, usize), to: (usize, usize)) -> Option<String> {
        if !self.clean {
            return None;
        }
        let mut out: Vec<String> = Vec::new();
        let source = fences(&self.lines);
        for (y, source) in source.iter().enumerate().take(to.0 + 1).skip(from.0) {
            let mut line = self.lines[y].clone();
            if *source {
                // Source is copied to the letter: it has no marks to keep whole.
                let first = if y == from.0 { from.1 } else { 0 };
                let last = if y == to.0 { to.1 } else { usize::MAX };
                line = line.chars().take(last).skip(first).collect();
            } else {
                let mut first = from.1;
                if y == to.0 && to.1 < self.line_len(y) {
                    line = clean::split(&line, to.1).0;
                    if y == from.0 {
                        first = Line::read(&line).place(self.face(y).slot(from.1));
                    }
                }
                if y == from.0 && self.face(y).slot(from.1) > 0 {
                    line = clean::split(&line, first).1;
                }
            }
            out.push(line);
        }
        Some(out.join("\n"))
    }

    /// Italics or bold for what is selected or for the word at the cursor, or
    /// off again. Beside no word, and at the end of words that have it, it's
    /// for what is typed next.
    pub(super) fn toggle_look(&mut self, which: usize) -> bool {
        let (from, to) = match self.selection() {
            Some(s) => s,
            None => {
                let line = self.face(self.cy);
                let shown = line.letters();
                let k = line.slot(self.cx);
                let word = |k: usize| k < shown.len() && letters::in_word(&shown, k);
                let (before, after) = (k > 0 && word(k - 1), word(k));
                let mut look = self.look();
                if !(before && after) && (look[which] || !(before || after)) {
                    look[which] = !look[which];
                    self.look = Some(look);
                    return true;
                }
                let (mut a, mut b) = (k, k);
                while a > 0 && word(a - 1) {
                    a -= 1;
                }
                while word(b) {
                    b += 1;
                }
                let place = |k: usize| (self.cy, k);
                (place(line.cells[a].from), place(line.cells[b - 1].to))
            }
        };
        let mut found = Vec::new();
        let source = fences(&self.lines);
        for (y, source) in source.iter().enumerate().take(to.0 + 1).skip(from.0) {
            if *source {
                continue;
            }
            let line = Line::read(&self.lines[y]);
            let a = if y == from.0 { from.1 } else { 0 };
            let b = if y == to.0 { to.1 } else { usize::MAX };
            let mut cells = line.between(a, b);
            let space = |k: usize| line.cells[k].c.is_whitespace();
            while !cells.is_empty() && space(cells.start) {
                cells.start += 1;
            }
            while !cells.is_empty() && space(cells.end - 1) {
                cells.end -= 1;
            }
            if !cells.is_empty() {
                let has = clean::all_look(&line, cells.clone(), which);
                found.push((y, cells, has));
            }
        }
        if found.is_empty() {
            return false;
        }
        let on = !found.iter().all(|f| f.2);
        self.remember(Edit::Whole);
        let (mut a, mut b) = (None, (0, 0));
        for (y, cells, _) in found {
            let (line, x0, x1) = clean::style(&self.lines[y], cells, which, on);
            self.measure_signs(y, &line);
            self.lines[y] = line;
            a.get_or_insert((y, x0));
            b = (y, x1);
        }
        self.hist.last = Some((Edit::Whole, Instant::now()));
        self.select(a.unwrap_or(b), b);
        true
    }

    // Only the signs changed. Count them without treating the words
    // between them as deleted and typed all over again.
    fn measure_signs(&mut self, y: usize, next: &str) {
        if !self.measuring {
            return;
        }
        use similar::{ChangeTag, TextDiff};
        let diff = TextDiff::from_chars(self.lines[y].as_str(), next);
        let mut counts = crate::measure::Counts::default();
        for change in diff.iter_all_changes() {
            match change.tag() {
                ChangeTag::Delete => counts.deleted_chars += 1,
                ChangeTag::Insert => counts.inserted_chars += 1,
                ChangeTag::Equal => {}
            }
        }
        if counts.input() {
            counts.operations = 1;
            if let Some(step) = self.hist.undo.last_mut() {
                step.counts.plus(counts);
            }
            self.enqueue(crate::measure::Origin::Formatting, counts);
        }
    }

    /// The paragraphs that are selected, or the one the cursor is in.
    fn chosen(&self) -> std::ops::RangeInclusive<usize> {
        match self.selection() {
            // A selection that ends before the first letter of a line doesn't
            // reach into it.
            Some(((a, _), (b, x))) if b > a && x <= self.line_start(b) => a..=b - 1,
            Some(((a, _), (b, _))) => a..=b,
            None => self.cy..=self.cy,
        }
    }

    /// What the paragraph at the cursor is.
    pub fn paragraph(&self) -> (Side, Block) {
        let line = Line::read(&self.lines[self.cy]);
        (line.side, line.block)
    }

    /// Make the paragraphs at the cursor something else: a heading, a
    /// quotation, a list, set to a side. Asking for what they are already
    /// makes them ordinary again.
    pub fn set_paragraph(&mut self, side: Option<Side>, block: Option<Block>) -> bool {
        let rows = self.chosen();
        if fences(&self.lines)[rows.clone()].contains(&true) {
            return false;
        }
        let kind = |b: Block| match b {
            Block::Number(_) => Block::Number(0),
            b => b,
        };
        let faces: Vec<Line> = rows.clone().map(|y| Line::read(&self.lines[y])).collect();
        let side = side.map(|s| {
            let has = faces.iter().all(|l| l.side == s);
            if has { Side::Left } else { s }
        });
        let block = block.map(|b| {
            let has = faces.iter().all(|l| kind(l.block) == kind(b));
            if has { Block::Text } else { b }
        });
        self.remember(Edit::Whole);
        let keep = self.selection().map(|_| self.anchor).unwrap_or_default();
        let mut n = 0;
        for (y, line) in rows.clone().zip(&faces) {
            let to = match block.unwrap_or(line.block) {
                Block::Number(_) if block.is_some() => {
                    n += 1;
                    Block::Number(n)
                }
                b => b,
            };
            let (text, moved) = clean::become_block(&self.lines[y], side.unwrap_or(line.side), to);
            let rebuilt = (text.chars().count() != self.line_len(y).saturating_add_signed(moved))
                .then(|| Line::read(&text));
            let same_place = |x: usize| match &rebuilt {
                Some(face) => face.place(line.slot(x)),
                None => x.saturating_add_signed(moved),
            };
            self.measure_signs(y, &text);
            self.lines[y] = text;
            if y == self.cy {
                self.cx = same_place(self.cx);
            }
            if let Some(a) = keep.filter(|a| a.0 == y) {
                self.anchor = Some((y, same_place(a.1)));
            }
        }
        self.cx = self.cx.min(self.line_len(self.cy));
        let anchor = self.anchor;
        self.settle();
        self.anchor = anchor.filter(|_| keep.is_some());
        self.hist.last = Some((Edit::Whole, Instant::now()));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::{BOLD, ITALIC};

    fn page(text: &str) -> Editor {
        let mut e = Editor::from_text(text);
        e.clean = true;
        e
    }

    fn write(e: &mut Editor, words: &str) {
        for c in words.chars() {
            e.insert(c);
        }
    }

    /// What is on screen, row by row.
    fn screen(e: &Editor, width: usize) -> Vec<String> {
        e.layout(width)
            .iter()
            .map(|r| {
                let row = e.row(r);
                let mut out = " ".repeat(r.pad);
                for cell in &row.line.cells[row.first..row.last] {
                    match e.said(r.line, cell) {
                        Some(s) => out.push_str(&s),
                        None => out.push(cell.c),
                    }
                }
                out.trim_end().to_string()
            })
            .collect()
    }

    #[test]
    fn r3_format_receipt() {
        for paragraph in [false, true] {
            let mut e = page("word");
            e.measure_operations(true);
            e.select((0, 0), (0, 4));
            if paragraph {
                assert!(e.set_paragraph(None, Some(Block::Heading(1))));
            } else {
                assert!(e.toggle_wrap("*"));
            }
            let changes = e.take_mutations();
            assert!(
                changes
                    .iter()
                    .all(|m| m.origin == crate::measure::Origin::Formatting)
            );
            assert_eq!(
                changes.iter().map(|m| m.counts.inserted_chars).sum::<u64>(),
                2
            );
            assert!(changes.iter().all(|m| m.counts.deleted_chars == 0));
            assert!(e.undo());
            assert_eq!(e.take_mutations()[0].counts.deleted_chars, 2);
        }
    }

    #[test]
    fn r3_visible_start() {
        let mut e = page("one\n# two");
        e.select((0, 0), (1, 2));
        assert!(e.set_paragraph(None, Some(Block::Quote)));
        assert_eq!(e.lines[1], "# two");
    }

    #[test]
    fn a_page_wraps_by_what_is_seen() {
        let e = page("She *was* **very** tired");
        // The space at the end of a row has its column, for the cursor.
        assert_eq!(screen(&e, 13), ["She was very", "tired"]);
        assert_eq!(screen(&e, 12), ["She was", "very tired"]);
        let e = page("> one two three\n{.right} end\n{.center} abc");
        assert_eq!(
            screen(&e, 10),
            ["  one two", "  three", "       end", "   abc"]
        );
        let mut e = page("As said [@rao, p. 42] once");
        e.names = std::sync::Arc::new([("rao".to_string(), "Rao".to_string())].into());
        assert_eq!(screen(&e, 40), ["As said (Rao 42) once"]);
    }

    #[test]
    fn a_picture_goes_in_as_a_paragraph_and_has_rows_of_its_own() {
        const MAP: &str = "![Map](pictures/map.png)";
        for (before, at, after) in [
            ("One.\n\nTwo.", 0, format!("One.\n\n{MAP}\n\nTwo.")),
            ("One.\nTwo.", 0, format!("One.\n\n{MAP}\n\nTwo.")),
            ("One.\n\n\nTwo.", 1, format!("One.\n\n{MAP}\n\nTwo.")),
            ("One.", 0, format!("One.\n\n{MAP}")),
            ("", 0, MAP.to_string()),
            (
                "```typst\n#x\n```\nTwo.",
                1,
                format!("```typst\n#x\n```\n\n{MAP}\n\nTwo."),
            ),
        ] {
            let mut e = page(before);
            e.place(at, 0);
            assert!(e.insert_paragraph(MAP));
            assert_eq!(e.text(), after);
            assert_eq!(e.lines[e.cy], MAP);
            e.undo();
            assert_eq!(e.text(), before);
        }
        let mut e = page("%% ask\nMara %%\nTwo.");
        assert!(!e.insert_paragraph(MAP), "nobody would see it");
        assert_eq!(e.text(), "%% ask\nMara %%\nTwo.");

        let mut e = page(&format!("One.\n{MAP}\nTwo."));
        assert_eq!(
            e.layout(30).len(),
            3,
            "a file that isn't shown takes no room"
        );
        e.pictures = std::sync::Arc::new([("pictures/map.png".to_string(), 3)].into());
        let rows = e.layout(30);
        let under: Vec<u16> = rows.iter().map(|r| r.lower).collect();
        assert_eq!(under, [0, 0, 1, 2, 3, 0]);
        // Down and Up go past them, and a click on one is a click on its line.
        e.place(1, 0);
        e.down(&rows);
        assert_eq!(e.cy, 2);
        e.up(&rows);
        assert_eq!(e.cy, 1);
        e.go_to(&rows, 4, 0);
        assert_eq!(e.cy, 1);
        e.clean = false;
        assert_eq!(e.layout(30).len(), 3, "the signs show, and the picture not");
    }

    #[test]
    fn a_picture_goes_in_after_a_percent_sign_that_hides_nothing() {
        const MAP: &str = "![Map](pictures/map.png)";
        for (before, at) in [
            // In source the signs are the source's own.
            ("```typst\n#x %%\n```\nTwo.", 3),
            // One with no partner ends with its line.
            ("One %% stray\nTwo.", 1),
        ] {
            let mut e = page(before);
            e.place(at, 0);
            assert!(e.insert_paragraph(MAP), "{before}");
            assert_eq!(e.text(), format!("{before}\n\n{MAP}"));
        }
    }

    #[test]
    fn copying_in_source_takes_only_what_is_selected() {
        let mut e = page("```\nabcdef\n```");
        e.select((1, 2), (1, 4));
        assert_eq!(e.selected_text().as_deref(), Some("cd"));
        // From prose into source, and from source into prose.
        let mut e = page("one *two*\n```\nabcdef\n```\nand more");
        e.select((0, 4), (2, 3));
        assert_eq!(e.selected_text().as_deref(), Some("*two*\n```\nabc"));
        e.select((2, 3), (4, 3));
        assert_eq!(e.selected_text().as_deref(), Some("def\n```\nand"));
    }

    #[test]
    fn a_cut_that_reaches_source_leaves_no_half_of_a_mark() {
        let text = "one *two* x\n```\nabc\n```\nand *more* y";
        for (from, to, left) in [
            // From prose into source, from source into prose, and over all of it.
            ((0, 6), (2, 1), "one *t*bc\n```\nand *more* y"),
            ((2, 1), (4, 6), "one *two* x\n```\na*ore* y"),
            ((0, 6), (4, 10), "one *t* y"),
            // Source itself is cut to the letter.
            ((2, 1), (2, 2), "one *two* x\n```\nac\n```\nand *more* y"),
        ] {
            let mut e = page(text);
            e.select(from, to);
            assert!(e.delete_selection());
            assert_eq!(e.text(), left);
            assert!(e.undo());
            assert_eq!(e.text(), text);
        }
    }

    #[test]
    fn undo_goes_back_to_where_two_paragraphs_were_joined() {
        let mut e = page("one\ntwo");
        e.place(1, 0);
        e.backspace();
        assert_eq!((e.text().as_str(), e.cy, e.cx), ("onetwo", 0, 3));
        assert!(e.undo());
        assert_eq!((e.text().as_str(), e.cy, e.cx), ("one\ntwo", 1, 0));
        e.place(0, 3);
        e.delete();
        assert_eq!(e.text(), "onetwo");
        assert!(e.undo());
        assert_eq!((e.text().as_str(), e.cy, e.cx), ("one\ntwo", 0, 3));
    }

    #[test]
    fn deleting_an_empty_line_keeps_the_new_line_in_the_next_paragraph() {
        for from_above in [true, false] {
            let mut e = page("\none\\\ntwo");
            if from_above {
                e.delete();
            } else {
                e.place(1, 0);
                e.backspace();
            }
            assert_eq!(e.text(), "one\\\ntwo");
        }
    }

    #[test]
    fn a_long_text_with_marks_in_every_line_is_laid_out_quickly() {
        let e = page("```\n*x*\n```\n*y*");
        assert_eq!(screen(&e, 9), ["```", "*x*", "```", "y"]);
        crate::dice::ends_within(15, || {
            let e = page(&format!("```\nx\n```{}", "\n*a*".repeat(40_000)));
            assert_eq!(e.layout(20).len(), 40_003);
        });
    }

    #[test]
    fn the_cursor_and_the_mouse_go_by_what_is_seen() {
        let mut e = page("She *was* **very** tired of it");
        let rows = e.layout(13);
        e.click(&rows, 0, 5);
        assert_eq!((e.cx, e.cursor_vis(&rows)), (6, (0, 5)));
        e.right();
        e.right();
        assert_eq!(e.cursor_vis(&rows), (0, 7));
        e.right();
        assert_eq!(e.cursor_vis(&rows), (0, 8), "over both marks and the space");
        e.down(&rows);
        assert_eq!(e.cursor_vis(&rows), (1, 8));
        e.home(&rows);
        assert_eq!(e.cursor_vis(&rows), (1, 0));
        e.up(&rows);
        e.home(&rows);
        e.word_right();
        e.word_right();
        assert_eq!(e.cursor_vis(&rows), (0, 7));
        // Every place by the arrows, and each one a column further.
        let mut e = page("a *b* [^1] %%n%% **c**");
        let rows = e.layout(80);
        let mut last = 0;
        for _ in 0..30 {
            e.right();
            let (_, col) = e.cursor_vis(&rows);
            assert!(col == last || col == last + 1, "{col} after {last}");
            last = col;
        }
        assert_eq!(last, 9);
    }

    #[test]
    fn enter_and_backspace_keep_the_marks_whole() {
        let mut e = page("She *was very* tired");
        e.place(0, 9);
        e.newline();
        assert_eq!(e.text(), "She *was* \n*very* tired");
        write(&mut e, "so ");
        assert_eq!(e.lines[1], "*so very* tired");
        for _ in 0..3 {
            e.backspace();
        }
        e.backspace();
        assert_eq!(e.text(), "She *was very* tired");
        assert!(e.undo());
    }

    #[test]
    fn lists_and_poems_go_on_and_end() {
        let mut e = page("• milk");
        e.scene_end();
        e.newline();
        write(&mut e, "eggs");
        e.newline();
        assert_eq!(e.text(), "• milk\n• eggs\n• ");
        e.newline();
        assert_eq!(e.text(), "• milk\n• eggs\n");
        let mut e = page("1. a\n2. b\n3. c");
        e.place(0, 4);
        e.newline();
        write(&mut e, "x");
        assert_eq!(e.text(), "1. a\n2. x\n3. b\n4. c");
        let mut e = page("# One");
        e.scene_end();
        e.newline();
        write(&mut e, "It rained.");
        assert_eq!(e.text(), "# One\nIt rained.");
        // Backspace at the start takes the sign first, then joins.
        e.place(0, 2);
        e.backspace();
        assert_eq!(e.text(), "One\nIt rained.");
    }

    #[test]
    fn numbered_lists_resume_only_in_order() {
        let e = page("24. December was cold\n3. Oktober 1990\n1. First\n24. December was cold\n1984. That was the year\n2. Second\nA pause\n> Wait\n![A map](map.png)\n3. Third\n# Stop\n4. Fourth\n1. Again\n***\n2. The next day");
        for y in [0, 1, 3, 4, 11, 14] {
            let face = e.face(y);
            assert_eq!(face.block, Block::Text, "line {y}");
            assert_eq!(face.letters().iter().collect::<String>(), e.lines[y]);
        }
        assert_eq!(e.face(9).block, Block::Number(3));
    }

    #[test]
    fn numbered_lists_keep_four_digit_items_editable() {
        let text = (1..=999).map(|n| format!("{n}. Item\n")).collect::<String>();
        let mut e = page(text.trim_end());
        e.scene_end();
        e.newline();
        write(&mut e, "Last");
        assert_eq!(e.face(999).block, Block::Number(1000));
        assert_eq!(e.face(999).letters(), ['L', 'a', 's', 't']);
        assert!(e.text().ends_with("999. Item\n1000. Last"));
    }

    #[test]
    fn numbered_lists_survive_cut_and_undo_across_a_paragraph() {
        let text = "1. First\nA pause\n2. Second\nAnother pause\n3. Third";
        let mut e = page(text);
        e.select((0, 0), (1, 0));
        assert!(e.delete_selection());
        assert_eq!(e.text(), "A pause\n1. Second\nAnother pause\n2. Third");
        assert!(e.undo());
        assert_eq!(e.text(), text);
        assert!(e.redo());
        assert_eq!(e.face(3).block, Block::Number(2));
    }

    #[test]
    fn numbered_lists_preserve_prose_when_paste_moves_items_down() {
        let text = "1. First\nA pause\n3. Oktober 1990\n2. Second\nAnother pause\n3. Third";
        let mut e = page(text);
        e.place(0, e.lines[0].len());
        e.insert_str("\n2. Inserted");
        assert_eq!(e.face(1).block, Block::Number(2));
        assert_eq!(e.face(2).block, Block::Text);
        assert_eq!(e.face(3).letters().iter().collect::<String>(), "3. Oktober 1990");
        assert_eq!(e.face(5).block, Block::Text);
        assert_eq!(e.face(6).block, Block::Number(4));
        assert!(e.undo());
        assert_eq!(e.text(), text);
    }

    #[test]
    fn numbered_list_format_continues_the_paragraph_right_above() {
        let mut e = page("1. First\nSecond\nA pause\nAnother list");
        e.place(1, 0);
        assert!(e.set_paragraph(None, Some(Block::Number(1))));
        assert_eq!(e.lines[1], "2. Second");
        e.place(3, 0);
        assert!(e.set_paragraph(None, Some(Block::Number(1))));
        assert_eq!(e.lines[3], "1. Another list");
    }

    #[test]
    fn numbered_lists_leave_typing_quick_in_a_long_scene() {
        crate::dice::ends_within(15, || {
            let middle = "An ordinary paragraph.\n".repeat(100_000);
            let mut e = page(&format!("1. First\n{middle}24. December"));
            e.scene_end();
            write(&mut e, &"x".repeat(3_000));
            assert_eq!(e.face(e.cy).block, Block::Text);
            assert_eq!(e.lines[e.cy].len(), "24. December".len() + 3_000);
        });
    }

    #[test]
    fn a_line_can_break_inside_a_paragraph() {
        for clean in [true, false] {
            let mut e = page("one two");
            e.clean = clean;
            e.place(0, 3);
            e.line_break();
            assert_eq!(e.text(), "one\\\n two");
            e.backspace();
            if clean {
                assert_eq!(e.text(), "one two");
            }
        }
    }

    #[test]
    fn italics_for_what_is_typed_next() {
        let mut e = page("She ");
        e.scene_end();
        assert!(e.toggle_wrap("*"));
        write(&mut e, "was");
        assert_eq!((e.text().as_str(), e.look()), ("She *was*", [true, false]));
        assert!(e.toggle_wrap("*"));
        write(&mut e, " here");
        assert_eq!(e.text(), "She *was* here");
        // The word just typed, the way it always was.
        assert!(e.toggle_wrap("**"));
        assert_eq!(e.text(), "She *was* **here**");
        assert_eq!(e.selected_text().as_deref(), Some("**here**"));
    }

    #[test]
    fn a_look_reaches_over_paragraphs() {
        let mut e = page("one two\n\nthree four");
        e.select((0, 4), (2, 5));
        assert!(e.toggle_wrap("**"));
        assert_eq!(e.text(), "one **two**\n\n**three** four");
        assert!(clean::all_look(&e.face(0), 4..7, BOLD));
        assert!(!clean::all_look(&e.face(0), 4..7, ITALIC));
        assert!(e.toggle_wrap("**"));
        assert_eq!(e.text(), "one two\n\nthree four");
        e.undo();
        e.undo();
        assert_eq!(e.text(), "one two\n\nthree four");
    }

    #[test]
    fn deleting_and_copying_over_the_edge_of_italics() {
        let mut e = page("One *two three* four\nfive **six** seven");
        e.select((0, 9), (1, 9));
        assert_eq!(
            e.selected_text().as_deref(),
            Some("*three* four\nfive **si**")
        );
        assert!(e.delete_selection());
        assert_eq!(e.lines.len(), 1);
        assert_eq!(
            e.face(0).letters().iter().collect::<String>(),
            "One two x seven"
        );
        assert!(e.undo());
        assert_eq!(e.text(), "One *two three* four\nfive **six** seven");
    }

    #[test]
    fn a_citation_is_selected_first_and_then_goes() {
        let mut e = page("As said [@rao, p. 42].");
        e.place(0, 21);
        e.backspace();
        assert_eq!(e.selected_text().as_deref(), Some("[@rao, p. 42]"));
        assert!(e.delete_selection());
        assert_eq!(e.text(), "As said .");
    }

    #[test]
    fn paragraphs_become_what_they_are_asked_to() {
        let mut e = page("one\ntwo\nthree");
        e.select((0, 1), (2, 2));
        assert!(e.set_paragraph(None, Some(Block::Number(1))));
        assert_eq!(e.text(), "1. one\n2. two\n3. three");
        assert_eq!(e.selection(), Some(((0, 4), (2, 5))));
        assert!(e.set_paragraph(None, Some(Block::Number(1))));
        assert_eq!(e.text(), "one\ntwo\nthree");
        e.place(1, 2);
        assert!(e.set_paragraph(Some(Side::Centre), Some(Block::Heading(2))));
        assert_eq!(e.lines[1], "{.center} ## two");
        assert_eq!(e.paragraph(), (Side::Centre, Block::Heading(2)));
        assert!(e.set_paragraph(Some(Side::Centre), None));
        assert_eq!(e.lines[1], "## two");
    }

    #[test]
    fn r4_paragraph_changes_keep_leading_punctuation() {
        for words in ["> quoted", "{.right} set", "9. years", "# sign", "• dot"] {
            let mut e = page(&format!("# {words}"));
            e.scene_end();
            assert!(e.set_paragraph(None, Some(Block::Heading(1))));
            assert_eq!(e.paragraph(), (Side::Left, Block::Text));
            assert_eq!(e.face(0).letters().iter().collect::<String>(), words);
            e.insert('!');
            assert_eq!(
                e.face(0).letters().iter().collect::<String>(),
                format!("{words}!")
            );
        }
    }

    #[test]
    fn r4_copy_only_selected_spaces_between_marks() {
        let mut e = page("*one   two*");
        e.select((0, 5), (0, 7));
        assert_eq!(e.selected_text().as_deref(), Some("  "));
        assert_eq!(e.text(), "*one   two*");
    }

    #[test]
    fn r4_bold_only_the_selected_words_of_a_note_or_link() {
        for raw in ["%%one two%%", "[one two](map.md)", "[[map|one two]]"] {
            let mut e = page(raw);
            let line = e.face(0);
            e.select((0, line.cells[4].from), (0, line.cells[6].to));
            assert!(e.toggle_look(1));
            let now = e.face(0);
            assert_eq!(now.letters(), line.letters());
            assert!(now.cells[..3].iter().all(|cell| !cell.look[1]));
            assert!(now.cells[4..].iter().all(|cell| cell.look[1]));
            assert!(now.cells.iter().all(|cell| cell.kind == line.cells[0].kind));
            assert!(e.undo());
            assert_eq!(e.text(), raw);
        }
    }

    #[test]
    fn source_is_shown_as_it_is() {
        let text = "a *b*\n```typst\n#table[*x*]\n```\n*c*";
        let e = page(text);
        assert_eq!(e.face(2).cells.len(), 11);
        assert_eq!(e.face(0).cells.len(), 3);
        assert_eq!(e.face(4).cells.len(), 1);
        let e = page("```\nnever closed *x*");
        assert_eq!(e.face(1).cells.len(), 14);
    }

    /// Hours of made-up writing: the text never loses its place, and Undo
    /// always finds the way back to the start.
    #[test]
    fn a_long_session_of_every_kind_of_change() {
        crate::dice::many(60, |seed, dice| {
            let start = "One *two* three\n> a **line**\n• item [^1]\n\nEnd %%note%% here";
            let mut e = page(start);
            for step in 0..200 {
                let width = 5 + dice.below(40);
                let rows = e.layout(width);
                match dice.below(16) {
                    0..=4 => e.insert(*dice.pick(&['a', ' ', 'é', '.', '*', '中'])),
                    5 => e.newline(),
                    6 => e.line_break(),
                    7 => e.backspace(),
                    8 => e.delete(),
                    9 => {
                        e.toggle_wrap(dice.pick(&["*", "**"]));
                    }
                    10 => {
                        let (r, c) = (dice.below(rows.len()), dice.below(width));
                        e.click(&rows, r, c);
                    }
                    11 => {
                        let (r, c) = (dice.below(rows.len()), dice.below(width));
                        e.drag(&rows, r, c);
                    }
                    12 => {
                        e.delete_selection();
                    }
                    13 => {
                        let kinds = [Block::Quote, Block::Bullet, Block::Heading(2)];
                        e.set_paragraph(None, Some(*dice.pick(&kinds)));
                    }
                    14 => {
                        e.undo();
                    }
                    _ => {
                        if dice.often(50) {
                            e.left();
                        } else {
                            e.word_right();
                        }
                    }
                }
                assert!(e.cy < e.lines.len(), "seed {seed}, step {step}");
                assert!(e.cx <= e.line_len(e.cy), "seed {seed}, step {step}");
                let rows = e.layout(width);
                let (r, c) = e.cursor_vis(&rows);
                assert!(r < rows.len() && c <= width + 2, "seed {seed}, step {step}");
            }
            while e.undo() {}
            assert_eq!(e.text(), start, "seed {seed}");
        });
    }
}
