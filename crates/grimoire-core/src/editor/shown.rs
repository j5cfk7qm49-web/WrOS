//! The page in clean text: the marks are out of sight, and the cursor, the
//! wrap and every change go by what is seen. [`crate::clean`] knows one line;
//! this knows the whole text.

use super::numbering::{Form, carry_list};
use super::{Edit, Editor, Lost, VisRow};
use crate::clean::{self, At, Block, Line, Look, Noted, Scan, Side};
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

fn paste_paragraph(text: &str) -> String {
    let (side, words) = Side::of(text);
    match words.strip_prefix("- ") {
        Some(words) => format!("{}{}{words}", side.sign(), clean::BULLET),
        None => text.to_owned(),
    }
}

#[cfg(test)]
thread_local! { static LINES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

impl Editor {
    /// Does this range of lines touch a fenced source block?
    pub fn has_source_in(&self, lines: std::ops::RangeInclusive<usize>) -> bool {
        lines.into_iter().any(|y| self.at(y).source)
    }

    /// Line `y` the way the page shows it.
    pub fn face(&self, y: usize) -> Line {
        let Some(text) = self.lines.get(y) else {
            return Line::as_typed("");
        };
        if self.clean {
            Line::read(text, self.at(y))
        } else {
            Line::as_typed(text)
        }
    }

    pub(super) fn dressed(&self, y: usize) -> Line {
        Line::read(&self.lines[y], self.at(y))
    }

    pub(super) fn keep(&self, y: usize) -> Form {
        Form::Keep(self.at(y).kind(&self.lines[y]).0, y)
    }

    fn paragraph_start(&self, mut y: usize) -> usize {
        while y > 0 && self.at(y).scan.is_continued() {
            y -= 1;
        }
        y
    }

    /// Put `new` in as a paragraph of its own after the one the cursor is in, or
    /// in the empty line it's in. The cursor goes to its end, and it's one step to
    /// undo. False inside a note to yourself, where it would be out of sight.
    pub fn insert_paragraph(&mut self, new: &str) -> bool {
        let mut at = 0;
        let ends = clean::fence_ends(&self.lines);
        loop {
            // A fence is one block, wherever in it the cursor is.
            let fence = ends.get(at).copied().flatten();
            let end = fence.unwrap_or(at);
            if end >= self.cy {
                at = end;
                if fence.is_none() {
                    while at + 1 < self.lines.len() {
                        let next = self.at(at + 1);
                        if next.source || !next.scan.is_continued() {
                            break;
                        }
                        at += 1;
                    }
                }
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
        self.said_in(&self.letters_of(y), cell)
    }

    fn said_in(&self, letters: &[char], cell: &clean::Cell) -> Option<String> {
        clean::shown(cell, letters, &|key| self.names.get(key).cloned())
    }

    fn letters_of(&self, y: usize) -> Vec<char> {
        #[cfg(test)]
        LINES_READ.set(LINES_READ.get() + 1);
        self.lines[y].chars().collect()
    }

    /// The columns each cell of a line takes.
    fn cell_widths(&self, y: usize, line: &Line) -> Vec<usize> {
        let mut wide = letters::widths(&line.letters());
        let cells = wide.iter_mut().zip(&line.cells);
        let mut letters = None;
        for (w, cell) in cells.filter(|(_, cell)| cell.kind.whole()) {
            let letters = letters.get_or_insert_with(|| self.letters_of(y));
            if let Some(said) = self.said_in(letters, cell) {
                *w = letters::widths(&said.chars().collect::<Vec<_>>())
                    .iter()
                    .sum();
            }
        }
        wide
    }

    /// The rows of line `y` in a paragraph with this side and block.
    pub(super) fn wrap_clean(
        &self,
        y: usize,
        width: usize,
        (side, block): (Side, Block),
        rows: &mut Vec<VisRow>,
    ) {
        let line = self.face(y);
        let wide = self.cell_widths(y, &line);
        let shown = line.letters();
        let sign: Vec<char> = block.shown().chars().collect();
        let hang: usize = letters::widths(&sign).iter().sum();
        // On a very narrow page the words matter more than where they begin.
        let hang = if hang * 3 > width { 0 } else { hang };
        let times = self.times(block);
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
                        * match side {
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

    /// How many columns a letter takes for each it has.
    fn times(&self, block: Block) -> usize {
        let large = matches!(block, Block::Heading(1 | 2));
        1 + usize::from(self.big && large)
    }

    /// What the paragraph is that line `y` belongs to. Only its first line has
    /// the sign of it.
    pub fn paragraph_at(&self, y: usize) -> Block {
        if !self.clean || self.at(y).source {
            return Block::Text;
        }
        self.kind_at(y)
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
        r.pad
            + self.times(self.paragraph_at(r.line))
                * row.wide[row.first..upto].iter().sum::<usize>()
    }

    pub(super) fn go_to_clean(&mut self, rows: &[VisRow], i: usize, col: usize) {
        let r = rows[i];
        let row = self.row(&r);
        let shown = row.line.letters();
        let col = col.saturating_sub(r.pad) / self.times(self.paragraph_at(r.line));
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

    /// Whether what was just cut left only a break behind it, and no words that
    /// the line could go on with.
    fn went_on(&self) -> bool {
        self.sides.as_ref().is_some_and(|(_, right)| right == "\\")
    }

    /// The two lines this one makes when it's parted at the cursor.
    fn parted(&self) -> (String, String) {
        let at = self.at(self.cy);
        let (line, sides) = (&self.lines[self.cy], self.sides.as_ref());
        let (one, two, _) = clean::split_sides(line, self.cx, at, sides);
        (one, two)
    }

    /// Words that come into what a cut left of a heading or an item go into
    /// one, and not into the scene break it was read as meanwhile.
    fn sign_again(&self, now: &mut clean::Changed) {
        let start = Side::of(&now.line).0.sign().len();
        let kept = |line: &str| line.get(start..).is_some_and(|rest| rest.starts_with('\\'));
        if self.lost.sign && self.cx > start && kept(&now.line) && !kept(&self.lines[self.cy]) {
            now.line.remove(start);
            now.x -= 1;
        }
    }

    fn take(&mut self, now: clean::Changed, form: Form) {
        self.cx = now.x;
        self.write_line(self.cy, now.line, form);
        self.edited();
        self.look = now.look;
    }

    /// False where a line is shown as it is, and the plain way is right.
    pub(super) fn insert_clean(&mut self, ch: char) -> bool {
        if !self.clean || self.at(self.cy).source {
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
        let mut typed = [0; 4];
        let typed = if ch == '\\' {
            "\\\\"
        } else {
            ch.encode_utf8(&mut typed)
        };
        let mut now = clean::insert_sides(
            clean::insert,
            (&self.lines[self.cy], self.cx),
            typed,
            look,
            self.at(self.cy),
            self.sides.as_ref(),
        );
        self.sign_again(&mut now);
        self.take(now, Form::Read);
        true
    }

    /// Enter: a new paragraph. A list or a poem goes on, and Enter on an empty
    /// line of one ends it.
    pub(super) fn newline_clean(&mut self) -> bool {
        if !(self.clean || self.scene_lists) {
            return false;
        }
        let head = self.paragraph_start(self.cy);
        let block = self.dressed(head).block;
        if self.at(self.cy).source
            || !(self.clean || self.scene_lists && matches!(block, Block::Number(_)))
        {
            return false;
        }
        let line = self.dressed(self.cy);
        if !self.clean && self.cx < line.front {
            return false;
        }
        let look = self.look();
        let listed = matches!(line.block, Block::Quote | Block::Bullet | Block::Number(_));
        self.remember(Edit::Whole);
        if listed && line.cells.is_empty() {
            self.cx = line.side.sign().len();
            let text = line.side.sign().to_string();
            self.measure_signs(self.cy, &text);
            self.write_line(self.cy, text, Form::Keep(Block::Text, self.cy));
            self.edited();
            return true;
        }
        let here = (self.cy, self.cx);
        self.measure_range(here, here, "\n", Origin::Typing);
        let (one, two) = self.parted();
        if let Some(n) = self.lost.number {
            // The item that was drawn into the paragraph is one again.
            let start = self.cy;
            let item = self.lines[start].clone();
            self.cy += 1;
            let one = (line.side.sign().to_string(), Form::Keep(Block::Text, start));
            let two = (item, Form::Keep(Block::Number(n), start));
            self.write_rows(start..start + 1, [one, two]);
            self.cx = self.line_start(self.cy);
            self.edited();
            return true;
        }
        let at_start = line.slot(self.cx) == 0;
        let at_end = line.slot(self.cx) == line.cells.len();
        let (one, block) = match line.block {
            // An empty line above a heading isn't one, and neither is what
            // comes after it.
            Block::Heading(_) if at_start && !at_end => (line.side.sign().to_string(), line.block),
            Block::Heading(_) if at_end => (one, Block::Text),
            Block::Number(n) => (one, Block::Number(n.saturating_add(1))),
            Block::Text => (
                one,
                match block {
                    Block::Number(n) => Block::Number(n.saturating_add(1)),
                    Block::Bullet | Block::Quote => block,
                    _ => Block::Text,
                },
            ),
            block => (one, block),
        };
        let mut two = if (line.goes_on || self.went_on()) && two == "\\" {
            String::new()
        } else {
            two
        };
        // What it begins with was a word, and stays one.
        if self.clean && block == Block::Text {
            clean::protect(&Line::as_typed(""), &mut two, At::for_block(Block::Text));
        }
        let two = format!("{}{}{two}", line.side.sign(), block.sign());
        let start = self.cy;
        self.cy += 1;
        self.cx = 0;
        let added = if matches!(block, Block::Number(_)) {
            Form::Read
        } else {
            Form::Keep(block, start)
        };
        self.write_rows(
            start..start + 1,
            [(one, Form::Keep(line.block, start)), (two, added)],
        );
        self.cx = if self.clean {
            self.line_start(self.cy)
        } else {
            self.dressed(self.cy).front
        };
        self.edited();
        let said = self.face(self.cy).look_at(self.cx);
        self.look = (said != look).then_some(look);
        true
    }

    /// Shift+Enter: a new line in the same paragraph.
    pub fn line_break(&mut self) {
        let line = self.dressed(self.cy);
        if line.block == Block::Quote
            || line.slot(self.cx) == 0
            || crate::prose::is_scene_break(Side::of(&self.lines[self.cy]).1)
        {
            // Verse and scene breaks already stand on their own lines.
            return self.newline();
        }
        if self.at(self.cy).source {
            return self.newline();
        }
        self.remember(Edit::Whole);
        let here = (self.cy, self.cx);
        self.measure_range(here, here, "\n", Origin::Typing);
        let look = self.look();
        let (one, mut two) = self.parted();
        if line.goes_on && two.is_empty() {
            two.push('\\');
        }
        // A sign at the start of a line means something, and here it's a word.
        let two = if At::for_block(Block::Text).kind(&two).1 > 0 || two.starts_with('{') {
            format!("\\{two}")
        } else {
            two
        };
        let start = self.cy;
        self.cy += 1;
        self.cx = 0;
        self.write_rows(
            start..start + 1,
            [
                (format!("{one}\\"), Form::Keep(line.block, start)),
                (two, Form::Keep(Block::Text, start)),
            ],
        );
        self.cx = self.line_start(self.cy);
        self.edited();
        if self.clean {
            let said = self.face(self.cy).look_at(self.cx);
            self.look = (said != look).then_some(look);
        }
    }

    pub(super) fn backspace_clean(&mut self) -> bool {
        if !self.clean || self.at(self.cy).source {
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
                let text = clean::become_block(&self.lines[self.cy], &line, side, Block::Text).0;
                self.measure_signs(self.cy, &text);
                self.write_line(self.cy, text, Form::Keep(Block::Text, self.cy));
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
        if !self.clean || self.at(self.cy).source {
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
        let now = clean::delete(&self.lines[self.cy], from, to, self.at(self.cy));
        self.take(now, self.keep(self.cy));
    }

    /// This paragraph and the next one, as one; undo is the caller's.
    fn join_next(&mut self) {
        let end = (self.cy, self.line_len(self.cy));
        self.measure_range(end, (self.cy + 1, 0), "", Origin::Typing);
        let y = self.cy;
        let (a, b) = (&self.lines[y], &self.lines[y + 1]);
        let (at_a, at_b) = (self.at(y), self.at(y + 1));
        let form = if clean::takes_second(&Line::read(a, at_a), &Line::read(b, at_b)) {
            self.keep(y + 1)
        } else {
            self.keep(y)
        };
        let now = clean::join(a, b, at_a, at_b);
        self.cx = now.x;
        self.write_rows(y..y + 2, [(now.line, form)]);
        self.edited();
        self.look = now.look;
    }

    /// The place where the page is parted at `(y, x)`, and whether that's in a
    /// note that goes on in another line.
    fn noted_at(&self, (y, x): (usize, usize)) -> (usize, bool) {
        let at = self.at(y);
        if at.source {
            return (x, at.noted.from && at.noted.on);
        }
        let (x, note) = self.dressed(y).in_noted(x);
        (x, note.is_some())
    }

    /// The text without what is selected; undo and the count are the caller's.
    pub(super) fn cut_clean(&mut self, from: (usize, usize), to: (usize, usize)) -> bool {
        if !self.clean && !(self.scene_lists && from.0 < to.0 && from.1 == 0 && to.1 == 0) {
            return false;
        }
        let (mut a, mut b) = (self.at(from.0), self.at(to.0));
        if a.source && b.source {
            return false;
        }
        let noted = [a, b].iter().any(|at| at.noted != Noted::default());
        let (mut from, mut to) = (from, to);
        let (mut first, mut last) = (self.lines[from.0].clone(), self.lines[to.0].clone());
        if from.0 < to.0 && noted {
            // What is left on either side stays in its note, or out of one,
            // without the fences that went.
            let (starts, ends) = (self.noted_at(from), self.noted_at(to));
            let signs = self.dressed(to.0).signs();
            first = clean::split(&first, starts.0, a).0;
            last = clean::split(&last, ends.0, b).1;
            if starts.1 && !ends.1 {
                first = clean::shut_note(&first, 0);
            } else if ends.1 && !starts.1 {
                last.insert_str(0, "%%");
            }
            last.insert_str(0, &signs);
            (from.1, to.1) = (first.chars().count(), signs.chars().count());
            a.noted.on = starts.1 && ends.1;
            b.noted.from = a.noted.on;
        }
        let (first, last) = (&first, &last);
        let sides = (self.clean && !a.source && !b.source).then(|| {
            let (left, ..) = clean::split(first, from.1, a);
            let (_, right, _) = clean::split(last, to.1, b);
            (left, right)
        });
        let (mut now, form) = if a.source || b.source {
            // Cut source to the letter, keeping the marks of any prose whole.
            let mut line: String = if a.source {
                first.chars().take(from.1).collect()
            } else {
                clean::delete(first, from.1, usize::MAX, a).line
            };
            let x = line.chars().count();
            if b.source {
                line.extend(last.chars().skip(to.1));
            } else {
                line.push_str(&clean::delete(last, 0, to.1, b).line);
            }
            (
                clean::Changed {
                    line,
                    x,
                    look: None,
                },
                self.keep(from.0),
            )
        } else if from.0 == to.0 {
            (clean::delete(first, from.1, to.1, a), self.keep(from.0))
        } else {
            let kept = clean::delete(first, from.1, usize::MAX, a);
            let end = clean::delete(last, 0, to.1, b);
            let line = Line::read(first, a);
            let keeps = line.slot(from.1) > 0;
            let left = if keeps {
                kept.line
            } else {
                line.side.sign().to_string()
            };
            let last_form = Line::read(last, b);
            let mut now = clean::join_left((&left, first), (&end.line, last), a, b);
            let joined = a.noted(a.noted.from, b.noted.on);
            if last_form.goes_on
                && !Line::read(&now.line, joined).goes_on
                && clean::can_carry_break(&now.line, a.scan)
            {
                now.line.push('\\');
            }
            let y = if keeps { from.0 } else { to.0 };
            let same = Line::read(&now.line, self.at(y)).look_at(now.x);
            now.look = kept.look.or(now.look).filter(|look| *look != same);
            (now, self.keep(y))
        };
        a.noted.on = b.noted.on;
        // Words that were in the middle of a line begin it now, and stay words.
        let line = Line::read(first, a);
        let whole = from.0 < to.0 && line.slot(from.1) == 0;
        if sides.is_some() {
            let mut kept = if whole {
                Line::read(last, b)
            } else {
                line.clone()
            };
            if whole && kept.slot(to.1) == kept.cells.len() && line.side != Side::Left {
                kept.side = line.side;
            }
            if let Some(at) = clean::protect(&kept, &mut now.line, a) {
                let before = if whole { 0 } else { line.slot(from.1) };
                let end = Line::read(last, b);
                let behind = end.cells.len() - end.slot(to.1);
                let read = Line::read(&now.line, a);
                now.x = if read.cells.len() == before + behind {
                    read.place(before)
                } else {
                    // Stars that are marks again aren't counted.
                    now.x + usize::from(at < now.x)
                };
            }
        }
        let end = Line::read(last, b);
        let was = end.block;
        let front: String = if whole {
            last.chars().take(end.front).collect()
        } else {
            first.chars().take(line.front).collect()
        };
        (self.cy, self.cx) = (from.0, now.x);
        let breaks = self.write_rows(from.0..to.0 + 1, [(now.line, form)]);
        self.edited();
        let number = match was {
            Block::Number(n) if whole && self.at(from.0).scan.is_continued() => Some(n),
            _ => None,
        };
        let sign = matches!(
            if whole { was } else { line.block },
            Block::Heading(_) | Block::Bullet
        ) && !self.at(from.0).scan.is_continued()
            && self.face(from.0).block == Block::Text;
        // What comes next belongs behind the sign, as it did before.
        let sign_left = sign && self.lines[from.0].starts_with(&front);
        if sign_left {
            self.cx = self.cx.max(front.chars().count());
        }
        self.lost = Lost {
            number,
            breaks,
            sign,
        };
        self.look = now.look;
        self.sides = sides.filter(|_| !noted).map(|(left, right)| {
            // The form of the first paragraph went with it.
            let form = whole.then(|| match sign_left {
                true => front,
                false => self.face(from.0).signs(),
            });
            (form.unwrap_or(left), right)
        });
        true
    }

    /// Several paragraphs put in at the cursor. The marks on both sides stay
    /// whole.
    pub(super) fn put_lines_clean(&mut self, parts: &[&str], origin: Origin) -> bool {
        let whole_rows = self.scene_lists
            && self.cx == 0
            && parts.len() > 1
            && parts.last().is_some_and(|last| last.is_empty());
        if !(self.clean || whole_rows) || parts.is_empty() || self.at(self.cy).source {
            return false;
        }
        if let [part] = parts {
            // An empty line that goes on holds only the sign for it. A
            // pasted backslash would run into that sign.
            let line = &self.lines[self.cy];
            let goes_on = !part.ends_with('\\')
                && (line == "\\" && self.face(self.cy).goes_on
                    || line.is_empty() && self.went_on());
            // In a note it's part of the note.
            let noted = self.clean && self.at(self.cy).noted.from;
            if origin == Origin::Paste && (goes_on || line.is_empty()) && !noted {
                let mut text = paste_paragraph(part);
                self.cx = text.chars().count();
                // A scene break stands alone.
                if goes_on && !crate::prose::is_scene_break(part) {
                    text.push('\\');
                }
                self.write_line(self.cy, text, Form::Read);
                self.edited();
                self.hist.last = Some((Edit::Whole, Instant::now()));
                return true;
            }
            let mut now = clean::insert_sides(
                clean::insert_pasted,
                (&self.lines[self.cy], self.cx),
                part,
                self.look(),
                self.at(self.cy),
                self.sides.as_ref(),
            );
            self.sign_again(&mut now);
            self.take(now, Form::Read);
            self.hist.last = Some((Edit::Whole, Instant::now()));
            return true;
        }
        let (text, at) = (&self.lines[self.cy], self.at(self.cy));
        if self.clean
            && let Some((lines, x, before)) = clean::paste_into_note(text, self.cx, parts, at)
        {
            let (y, keep) = (self.cy, self.keep(self.cy));
            (self.cy, self.cx) = (y + lines.len() - 1, x);
            let old = if before { lines.len() - 1 } else { 0 };
            let form = |i| if i == old { keep } else { Form::Read };
            let rows: Vec<_> = (lines.into_iter().enumerate())
                .map(|(i, line)| (line, form(i)))
                .collect();
            self.write_rows(y..y + 1, rows);
            self.edited();
            self.hist.last = Some((Edit::Whole, Instant::now()));
            return true;
        }
        let (mut one, two) = self.parted();
        // What a cut left of a heading or an item is one again with words.
        let left = self.sides.as_ref().map(|(left, _)| left.clone());
        let left = left.filter(|left| self.lost.sign && !left.is_empty());
        let left = left.filter(|left| self.lines[self.cy].starts_with(left.as_str()));
        let signed = left.is_some();
        if let Some(left) = &left {
            // Not with a backslash, as the words of a scene break would be.
            one.clone_from(left);
        }
        let mut lines: Vec<String> = parts.iter().map(|s| (*s).to_string()).collect();
        let last = lines.len() - 1;
        let mut x = lines[last].chars().count();
        let y = self.cy;
        let number = self.lost.number.filter(|_| x == 0);
        let keep = match number {
            Some(n) => Form::Keep(Block::Number(n), y),
            None if signed => Form::Read,
            None => self.keep(y),
        };
        // Pasting whole rows before a paragraph moves it intact, including
        // whether its leading number was a sign or part of its words.
        let at_start = match left.filter(|_| x == 0) {
            Some(left) => Line::read(&left, self.at(y)).cells.is_empty(),
            None => self.face(y).slot(self.cx) == 0,
        };
        let before = whole_rows || number.is_some() || x == 0 && at_start;
        if self.clean && origin == Origin::Paste {
            let source = clean::source_lines(&lines);
            // With only the line's break behind it, the last one is alone too.
            let goes_on = self.face(y).goes_on || self.went_on();
            let alone = two.is_empty() || goes_on && two == "\\";
            for (i, line) in lines.iter_mut().enumerate() {
                if !source[i] && (i > 0 || one.is_empty()) && (i < last || alone) {
                    *line = paste_paragraph(line);
                }
            }
        }
        let first_inserted = usize::from(self.cx == self.line_len(y) && parts[0].is_empty());
        let above = if before { y.checked_sub(1) } else { Some(y) };
        let joins = (before || first_inserted == 1)
            && (above.is_some_and(|row| matches!(self.kind_at(row), Block::Number(_)))
                || before && matches!(keep, Form::Keep(Block::Number(_), _)))
            && Scan::default().kind(parts[first_inserted]).0 == Block::Number(1);
        let mut forms = vec![Form::Read; lines.len()];
        if joins {
            let context = clean::paragraphs(parts);
            for i in first_inserted..lines.len() {
                let at = context[i];
                let kind = at.kind(parts[i]).0;
                if i > first_inserted && kind == Block::Number(1) {
                    break;
                }
                if i == last && before {
                    if let Form::Keep(Block::Number(n), _) = keep {
                        forms[i] = Form::Continue(n);
                    }
                    break;
                }
                forms[i] = match kind {
                    Block::Number(n) => Form::Continue(n),
                    block => Form::Keep(block, y),
                };
                if at.after(parts[i]).next() == 1 {
                    break;
                }
            }
        }
        if before {
            lines[last] = self.lines[y].clone();
            // An empty line can't go on from a heading or a scene break.
            let above = lines[..last].iter();
            let scan = above.fold(self.at(y).scan, |at, line| at.after(line));
            if self.face(y).goes_on
                && Side::of(&lines[last]).1 == "\\"
                && !clean::can_carry_break("", scan)
            {
                lines[last].pop();
            }
        } else {
            let at = self.at(y);
            lines[0] = clean::beside(&one, &lines[0], at.noted(at.noted.from, false)).0;
            if !one.is_empty() && !signed {
                clean::protect(&self.face(y), &mut lines[0], self.at(y));
            }
            let above = lines[..last].iter();
            let scan = above.fold(self.at(y).scan, |at, line| at.after(line));
            let alone = lines[last].is_empty() && !clean::can_carry_break("", scan);
            let stray = two == "\\"
                && (self.dressed(y).goes_on || self.went_on())
                && (alone || crate::prose::is_scene_break(&lines[last]));
            if !stray {
                let at = At::default().noted(false, self.at(y).noted.on);
                (lines[last], x) = clean::beside(&lines[last], &two, at);
                if self.clean && x == 0 {
                    let words = At::for_block(Block::Text);
                    let sign = clean::protect(&Line::as_typed(""), &mut lines[last], words);
                    x = usize::from(sign == Some(0));
                }
            }
        }
        if self.clean && origin == Origin::Paste {
            // A line break pasted where there is nothing to go on is a sign
            // like any other, and doesn't wait there for words before it.
            let source = clean::source_lines(&lines);
            let mut at = self.at(y);
            for (i, line) in lines.iter_mut().enumerate() {
                at.source = source[i];
                let pasted = parts[i] == "\\" && (i < last || !before);
                if pasted && !at.source && line == "\\" && !clean::can_carry_break("", at.scan) {
                    line.push('\\');
                    x += usize::from(i == last);
                }
                at.scan = at.after(line);
            }
        }
        self.cy += last;
        self.cx = x;
        self.write_rows(
            y..y + 1,
            lines.into_iter().enumerate().map(|(i, text)| {
                let form = if !matches!(forms[i], Form::Read) {
                    forms[i]
                } else if before && i == last || !before && i == 0 && !one.is_empty() {
                    keep
                } else if i == last && x == 0 {
                    Form::Keep(Block::Text, y)
                } else {
                    Form::Read
                };
                (text, form)
            }),
        );
        if before {
            self.cx = self.line_start(self.cy);
        }
        self.edited();
        self.hist.last = Some((Edit::Whole, Instant::now()));
        true
    }

    /// What is selected, with its marks whole.
    pub(super) fn copy_clean(
        &self,
        from: (usize, usize),
        to: (usize, usize),
        cutting: bool,
    ) -> Option<String> {
        let whole_rows = self.scene_lists
            && from.1 == 0
            && (to.1 == self.line_len(to.0) || from.0 < to.0 && to.1 == 0);
        if !(self.clean || whole_rows) {
            return None;
        }
        let mut out: Vec<String> = Vec::new();
        let mut scan = Scan::default();
        // What's copied out of a note is one where it's pasted.
        let (starts, ends) = (self.noted_at(from).1, self.noted_at(to).1);
        for y in from.0..=to.0 {
            let mut line = self.lines[y].clone();
            let mut at = self.at(y);
            if at.source {
                // Source is copied to the letter: it has no marks to keep whole.
                let first = if y == from.0 { from.1 } else { 0 };
                let last = if y == to.0 { to.1 } else { usize::MAX };
                line = line.chars().take(last).skip(first).collect();
                if y == from.0 && starts {
                    line.insert_str(0, "%%");
                }
                if y == to.0 && ends {
                    line.push_str("%%");
                }
                scan.end_line();
            } else {
                let face = self.face(y);
                let full_cut =
                    cutting && from.0 == to.0 && face.slot(from.1) == 0 && to.1 >= face.end();
                let at_next_start = y == to.0 && from.0 < y && face.slot(to.1) == 0;
                let inside = y == from.0
                    && (face.slot(from.1) > 0
                        || self.clean && from.0 == to.0 && !whole_rows && !full_cut);
                let mut first = from.1;
                if y == to.0 && (ends || to.1 < self.line_len(y)) {
                    line = clean::split(&line, to.1.min(face.end()), at).0;
                    at.noted.on = false;
                    if ends {
                        line = clean::shut_note(&line, face.front);
                    }
                    if inside && Line::read(&line, at).front < face.front {
                        // Too few words are left for the paragraph's own sign
                        // to be one, and it isn't copied.
                        line = line.chars().skip(face.front).collect();
                        // Nor do its words become one.
                        clean::protect(&Line::as_typed(""), &mut line, at);
                    }
                    if y == from.0 {
                        first = Line::read(&line, at).place(self.face(y).slot(from.1));
                    }
                }
                let form = if inside {
                    let open = Line::read(&line, at).noted_at(first);
                    line = clean::split(&line, first, at).1;
                    // What it begins with was a word, and stays one.
                    clean::protect(&Line::as_typed(""), &mut line, At::for_block(Block::Text));
                    if open {
                        line.insert_str(0, "%%");
                    }
                    Form::Keep(Block::Text, y)
                } else {
                    if y == from.0 && starts {
                        let front = face.signs().len();
                        line.insert_str(front, "%%");
                    }
                    self.keep(y)
                };
                if y == to.0 && (to.1 == 0 || at_next_start) {
                    line.clear();
                    if let Some(above) = out.last_mut().filter(|_| self.at(y).noted.from) {
                        above.push_str("%%");
                    }
                } else if matches!(form, Form::Keep(Block::Text, _)) {
                    clean::protect_number(&mut line);
                } else {
                    carry_list(&mut line, scan, form, false);
                }
                scan.advance(&line);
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
                    if line.wrap_at(self.cx).is_some() {
                        // What's typed there is as the rest of the note is.
                        return true;
                    }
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
        for y in from.0..=to.0 {
            if self.at(y).source {
                continue;
            }
            let line = self.dressed(y);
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
            let cells = line.not_noted(cells);
            if !cells.is_empty() {
                let has = clean::all_look(&line, cells.clone(), which);
                found.push((y, cells, has));
            }
        }
        if found.is_empty() {
            return false;
        }
        let on = !found.iter().all(|f| f.2);
        let made: Vec<_> = found
            .into_iter()
            .map(|(y, all, _)| {
                let made = clean::style(&self.lines[y], all.clone(), which, on, self.at(y));
                (y, all, made)
            })
            .collect();
        if made.iter().all(|(y, _, made)| made.0 == self.lines[*y]) {
            // The marks can't say it. There's nothing to undo then.
            return true;
        }
        self.remember(Edit::Whole);
        let (mut a, mut b) = (None, (0, 0));
        for (y, all, (line, mut x0, mut x1)) in made {
            self.measure_signs(y, &line);
            self.write_line(y, line.clone(), self.keep(y));
            if self.lines[y] != line {
                // A sign that keeps it a paragraph came in before the words.
                let now = self.dressed(y);
                (x0, x1) = (now.cells[all.start].from, now.cells[all.end - 1].to);
            }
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
        let line = self.dressed(self.paragraph_start(self.cy));
        (line.side, line.block)
    }

    fn kind_at(&self, y: usize) -> Block {
        let y = self.paragraph_start(y);
        self.at(y).kind(&self.lines[y]).0
    }

    /// Make the paragraphs at the cursor something else: a heading, a
    /// quotation, a list, set to a side. Asking for what they are already
    /// makes them ordinary again.
    pub fn set_paragraph(&mut self, side: Option<Side>, block: Option<Block>) -> bool {
        let chosen = self.chosen();
        let rows = self.paragraph_start(*chosen.start())..=*chosen.end();
        if rows.clone().any(|y| self.at(y).source) {
            return false;
        }
        let kind = |b: Block| match b {
            Block::Number(_) => Block::Number(0),
            b => b,
        };
        let mut faces: Vec<_> = rows
            .clone()
            .filter(|&y| !self.at(y).scan.is_continued())
            .map(|y| (y, self.dressed(y)))
            .collect();
        let blank = |line: &Line| {
            line.block == Block::Text
                && line.side == Side::Left
                && line.cells.is_empty()
                && !line.goes_on
        };
        if faces.iter().any(|(_, line)| !blank(line)) {
            faces.retain(|(_, line)| !blank(line));
        }
        let side = side.map(|s| {
            let has = faces.iter().all(|(_, l)| l.side == s);
            if has { Side::Left } else { s }
        });
        let block = block.map(|b| {
            let has = faces.iter().all(|(_, l)| kind(l.block) == kind(b));
            if has { Block::Text } else { b }
        });
        self.remember(Edit::Whole);
        let keep = self.selection().map(|_| self.anchor).unwrap_or_default();
        let mut n = faces
            .first()
            .and_then(|(row, _)| row.checked_sub(1))
            .map_or(0, |above| match self.kind_at(above) {
                Block::Number(n) => n,
                _ => 0,
            });
        let mut changed = Vec::with_capacity(rows.clone().count());
        let mut faces = faces.into_iter().peekable();
        for y in rows.clone() {
            let Some((_, line)) = faces.next_if(|(row, _)| *row == y) else {
                changed.push((self.lines[y].clone(), self.keep(y)));
                continue;
            };
            let to = match block.unwrap_or(line.block) {
                Block::Number(_) if block.is_some() => {
                    n += 1;
                    Block::Number(n)
                }
                b => b,
            };
            let (text, moved) =
                clean::become_block(&self.lines[y], &line, side.unwrap_or(line.side), to);
            let rebuilt = (text.chars().count() != self.line_len(y).saturating_add_signed(moved))
                .then(|| Line::read(&text, At::for_block(to)));
            let same_place = |x: usize| match &rebuilt {
                Some(face) => face.place(line.slot(x)),
                None => x.saturating_add_signed(moved),
            };
            self.measure_signs(y, &text);
            changed.push((
                text,
                if block.is_some() {
                    Form::Read
                } else {
                    self.keep(y)
                },
            ));
            if y == self.cy {
                self.cx = same_place(self.cx);
            }
            if let Some(a) = keep.filter(|a| a.0 == y) {
                self.anchor = Some((y, same_place(a.1)));
            }
        }
        self.write_rows(*rows.start()..rows.end() + 1, changed);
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
    use crate::clean::Kind;
    use crate::clean::{BOLD, ITALIC};

    /// The line was read again for each note in it.
    #[test]
    fn a_line_with_many_notes_is_read_once_to_measure_it() {
        let mut e = Editor::from_text(&"A lamp.[^a] ".repeat(50));
        e.clean = true;
        let line = e.face(0);
        LINES_READ.set(0);
        let wide = e.cell_widths(0, &line);
        assert_eq!(LINES_READ.get(), 1);
        assert_eq!(wide.len(), line.cells.len());
    }

    /// The stars are in the note too. What's pasted there can't end it.
    #[test]
    fn a_paste_on_stars_inside_a_private_note_keeps_it_shut() {
        let text = "Before. %%private\n* * *\nsecret%% After.";
        for words in ["%%", "%% and %%", "a %%b"] {
            let mut e = Editor::from_text(text);
            e.clean = true;
            (e.cy, e.cx) = (1, 2);
            e.insert_str(words);
            let public = crate::notes::strip_notes(&e.text()).into_owned();
            let was = crate::notes::strip_notes(text);
            assert_eq!(public, was, "{words}: {:?}", e.text());
        }
    }

    #[test]
    fn r7_empty_paragraph_starts_do_not_keep_a_continuation_marker() {
        for (before, after, edit) in [
            ("a\\\ntwo", "\ntwo", 0),
            ("one\\\ntwo", "one\n\ntwo", 1),
            ("one\\\ntwo\\\nthree", "\nthree", 2),
            ("one\\\ntwo", "onenew\n\ntwo", 3),
        ] {
            let mut e = page(before);
            match edit {
                0 => {
                    e.place(0, 1);
                    e.backspace();
                }
                1 => {
                    e.place(0, 3);
                    e.newline();
                }
                2 => {
                    e.select((0, 0), (1, 3));
                    e.delete_selection();
                }
                _ => {
                    e.place(0, 3);
                    e.insert_str("new\n");
                }
            }
            assert_eq!(e.text(), after, "edit {edit}");
            assert!(e.undo());
            assert_eq!(e.text(), before);
        }
        let mut e = page("one\\\na\\\nthree");
        e.place(1, 1);
        e.backspace();
        assert_eq!(e.text(), "one\\\n\\\nthree");
        assert!(e.face(1).goes_on);
    }

    #[test]
    fn r7_enter_on_a_continued_bullet_starts_another_bullet() {
        let mut e = page("• milk\\\ntwo pints");
        e.scene_end();
        e.newline();
        e.insert_str("Bread");
        assert_eq!(e.text(), "• milk\\\ntwo pints\n• Bread");
    }

    #[test]
    fn r7_removing_a_paragraph_sign_counts_through_undo_and_redo() {
        use crate::measure::Origin;
        for (text, enter) in [
            ("• ", true),
            ("1. ", true),
            ("> ", true),
            ("# The lamp", false),
            ("1. The lamp", false),
            ("• The lamp", false),
            ("> The lamp", false),
        ] {
            let mut e = page(text);
            e.measure_operations(true);
            e.place(0, e.line_start(0));
            if enter {
                e.newline();
            } else {
                e.backspace();
            }
            let n = text.chars().take_while(|&c| c != ' ').count() as u64 + 1;
            let check = |e: &mut Editor, origin, added, removed| {
                let changes = e.take_mutations();
                assert_eq!(changes.len(), 1, "{text:?}");
                assert_eq!(changes[0].origin, origin);
                assert_eq!(changes[0].counts.inserted_chars, added);
                assert_eq!(changes[0].counts.deleted_chars, removed);
            };
            check(&mut e, Origin::Formatting, 0, n);
            assert!(e.undo());
            assert_eq!(e.text(), text);
            check(&mut e, Origin::Undo, n, 0);
            assert!(e.redo());
            check(&mut e, Origin::Redo, 0, n);
        }
    }

    #[test]
    fn r7_emphasis_with_signs_visible_leaves_numbering_intact() {
        let original = "1. First\\\nwith more\n2. Second\n3. Third";
        let mut e = Editor::from_scene(original);
        e.select((0, 0), (0, e.line_len(0)));
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.text(), "1. *First*\\\nwith more\n2. Second\n3. Third");
        assert!(e.toggle_wrap("*"));
        assert_eq!(e.text(), original);
        assert!(e.undo());
        assert_eq!(e.text(), "1. *First*\\\nwith more\n2. Second\n3. Third");
    }

    #[test]
    fn r7_styling_a_passage_keeps_its_blank_separator() {
        for (kind, expected) in [
            (Block::Number(1), "1. One\n\n2. Two"),
            (Block::Bullet, "• One\n\n• Two"),
            (Block::Heading(1), "# One\n\n# Two"),
            (Block::Quote, "> One\n\n> Two"),
        ] {
            let mut e = page("One\n\nTwo");
            e.select((0, 0), (2, 3));
            assert!(e.set_paragraph(None, Some(kind)));
            assert_eq!(e.text(), expected);
            assert!(e.undo());
            assert_eq!(e.text(), "One\n\nTwo");
            e.place(1, 0);
            assert!(e.set_paragraph(None, Some(kind)));
            assert_eq!(e.face(1).block, kind);
        }
    }

    #[test]
    fn r5_double_click_uses_the_word_on_the_page() {
        let mut e = page("It was un*real*ly cold.");
        e.place(0, 12);
        assert!(e.select_word());
        assert_eq!(e.selected_text().as_deref(), Some("un*real*ly"));

        e.clean = false;
        e.place(0, 12);
        assert!(e.select_word());
        assert_eq!(e.selected_text().as_deref(), Some("real"));
    }

    #[test]
    fn r5_insert_after_a_paragraph_with_continuations() {
        let before = "One\\\nTwo\\\nThree.\nAfter.";
        for row in 0..3 {
            let mut e = page(before);
            e.place(row, 0);
            assert!(e.insert_paragraph("New paragraph."));
            assert_eq!(e.text(), "One\\\nTwo\\\nThree.\n\nNew paragraph.\n\nAfter.");
            assert!(e.undo());
            assert_eq!(e.text(), before);
        }
    }

    #[test]
    fn r5_end_leaves_the_hidden_paragraph_prefix_intact() {
        let mut e = page("{.center}     word");
        let rows = e.layout(3);
        e.end(&rows);
        assert!(e.cx >= 10);
        e.insert('X');
        assert!(e.text().starts_with("{.center} "));
    }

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

    /// The lines of a paragraph print with one side, one indent and one size.
    /// They stand like that on the page too, and the cursor in them.
    #[test]
    fn a_joined_line_stands_where_its_paragraph_does() {
        for (text, want) in [
            ("{.center} one\\\ntwo", ["    one", "    two"]),
            ("{.right} one\\\ntwo", ["        one", "        two"]),
            ("{.right} one\\\n*two*", ["        one", "        two"]),
            ("• one\\\ntwo", ["  one", "  two"]),
            ("one\\\ntwo", ["one", "two"]),
        ] {
            let mut e = page(text);
            assert_eq!(screen(&e, 11), want, "{text}");
            (e.cy, e.cx) = (1, 0);
            let rows = e.layout(11);
            let pad = want[1].len() - 3;
            assert_eq!(e.cursor_vis(&rows), (1, pad), "{text}");
        }
        // What comes after the paragraph is its own.
        let e = page("{.right} one\\\ntwo\nthree");
        assert_eq!(screen(&e, 11)[2], "three");

        let mut e = page("# one\\\ntwo");
        e.big = true;
        let rows = e.layout(40);
        assert_eq!(rows.len(), 4, "two rows for each line of a large heading");
        (e.cy, e.cx) = (1, 1);
        assert_eq!(e.cursor_vis(&rows), (2, 2));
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
    fn r6_cutting_words_keeps_the_paragraph_sign_in_the_scene() {
        let words = "One two";
        for sign in ["# ", "• ", "> ", "1. "] {
            let start = sign.chars().count();
            for end in [3, words.len()] {
                let mut e = page(&format!("{sign}{words}"));
                e.select((0, start), (0, start + end));
                let copied = e.selected_text().unwrap();
                assert_eq!(copied, &words[..end]);
                assert!(e.delete_selection());
                e.insert_str(&copied);
                assert_eq!(e.text(), format!("{sign}{words}"));
            }
        }
    }

    #[test]
    fn r6_cut_across_continued_lines_keeps_the_last_break() {
        let text = "one\\\ntwo\\\nthree";
        let mut e = page(text);
        e.select((0, 2), (1, 3));
        assert!(e.delete_selection());
        assert_eq!(e.text(), "on\\\nthree");
        assert!(e.face(0).goes_on);
        assert!(e.undo());
        assert_eq!(e.text(), text);
    }

    #[test]
    fn r6_line_break_before_an_existing_break_stays_in_the_paragraph() {
        let text = "one\\\ntwo";
        let mut e = page(text);
        e.place(0, 3);
        e.line_break();
        assert!(e.face(1).goes_on);
        write(&mut e, "x");
        assert_eq!(e.text(), "one\\\nx\\\ntwo");
        assert!(!page("\\").face(0).goes_on);
    }

    #[test]
    fn r6_cutting_a_list_start_with_a_fence_restarts_after_a_heading() {
        let text = "# Title\n1. First\nA pause\n1. Another\n````\ncode\n````\n2. Last";
        let mut e = page(text);
        e.select((3, 0), (7, 0));
        assert!(e.delete_selection());
        assert_eq!(e.text(), "# Title\n1. First\nA pause\n1. Last");
        assert!(e.undo());
        assert_eq!(e.text(), text);
    }

    #[test]
    fn numbered_lists_resume_only_in_order() {
        let e = page(
            "24. December was cold\n3. Oktober 1990\n1. First\n24. December was cold\n1984. That was the year\n2. Second\nA pause\n> Wait\n![A map](map.png)\n3. Third\n# Stop\n4. Fourth\n1. Again\n***\n2. The next day",
        );
        for y in [0, 1, 3, 4, 11, 14] {
            let face = e.face(y);
            assert_eq!(face.block, Block::Text, "line {y}");
            assert_eq!(face.letters().iter().collect::<String>(), e.lines[y]);
        }
        assert_eq!(e.face(9).block, Block::Number(3));
    }

    #[test]
    fn numbered_lists_keep_four_digit_items_editable() {
        let text = (1..=999)
            .map(|n| format!("{n}. Item\n"))
            .collect::<String>();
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

        let mut e = page("1. First\n2. Second\n3. Third");
        e.select((1, 0), (2, 0));
        let cut = e.selected_text().unwrap();
        assert!(e.delete_selection());
        e.place(0, 3);
        e.insert_str(&cut);
        assert_eq!(e.text(), "1. Second\n2. First\n3. Third");
        assert!(e.undo());
        assert_eq!(e.text(), "1. First\n2. Third");
    }

    #[test]
    fn numbered_lists_preserve_prose_when_paste_moves_items_down() {
        let text = "1. First\nA pause\n3. Oktober 1990\n2. Second\nAnother pause\n3. Third";
        let mut e = page(text);
        e.place(0, e.lines[0].len());
        e.insert_str("\n2. Inserted");
        assert_eq!(e.face(1).block, Block::Number(2));
        assert_eq!(e.face(2).block, Block::Text);
        assert_eq!(
            e.face(3).letters().iter().collect::<String>(),
            "3. Oktober 1990"
        );
        assert_eq!(e.face(5).block, Block::Text);
        assert_eq!(e.face(6).block, Block::Number(4));
        let opts = crate::search::Opts::default();
        assert_eq!(e.find_in_line(3, "3. Oktober", opts), [(0, 11)]);
        assert!(e.find_in_line(4, "3.", opts).is_empty());
        assert!(e.undo());
        assert_eq!(e.text(), text);

        let mut e = page("3. Oktober 1990\n1. First\n2. Second\n");
        e.select((0, 0), (1, 0));
        let copied = e.selected_text().unwrap();
        e.scene_end();
        e.insert_str(&copied);
        assert_eq!(
            e.face(3).letters().iter().collect::<String>(),
            "3. Oktober 1990"
        );
        assert_eq!(e.face(3).block, Block::Text);

        let mut e = page("1. First\n2. February\n");
        e.place(1, 0);
        e.insert_str("1. Inserted\n");
        assert_eq!(e.text(), "1. First\n2. Inserted\n3. February\n");
        let mut e = page("1. First\n3. Oktober 1990\n");
        e.place(1, 0);
        e.insert_str("2. Inserted\n");
        assert_eq!(e.face(2).block, Block::Text);
        assert_eq!(
            e.face(2).letters().iter().collect::<String>(),
            "3. Oktober 1990"
        );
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

        let mut e = Editor::from_scene("1. First\\\nmore\nSecond");
        e.place(2, 0);
        assert!(e.set_paragraph(None, Some(Block::Number(1))));
        assert_eq!(e.lines[2], "2. Second");
        e.scene_end();
        e.newline();
        assert_eq!(e.lines[3], "3. ");
    }

    #[test]
    fn numbered_lists_leave_typing_quick_in_a_long_scene() {
        let middle = "An ordinary paragraph.\n".repeat(100_000);
        let mut e = page(&format!("1. First\n{middle}24. December"));
        e.scene_end();
        assert_eq!(e.face(e.cy).block, Block::Text);
        clean::PARAGRAPH_READS.set(0);
        write(&mut e, &"x".repeat(300));
        assert_eq!(e.lines[e.cy].len(), "24. December".len() + 300);
        // Count work in the reader so a slow or busy machine passes too.
        assert!(clean::PARAGRAPH_READS.get() < 300 * 40);
    }

    /// Any of them could have its end further on.
    #[test]
    fn thousands_of_open_fences_do_not_stop_a_picture() {
        let lines = 2000;
        let mut e = page(&"```a\n".repeat(lines));
        e.scene_end();
        clean::PARAGRAPH_READS.set(0);
        assert!(e.insert_paragraph("![](a.png)"));
        let reads = clean::PARAGRAPH_READS.get();
        assert!(reads < 40 * lines, "{reads}");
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
    fn words_from_the_middle_of_one_get_the_look_with_all_of_it() {
        for (raw, from, to, want) in [
            ("an unbelievable day", 5, 8, "an un*bel*ievable day"),
            ("an unbelievable day", 5, 19, "an *unbelievable day*"),
            ("an unbelievable day, ", 0, 7, "*an unbe*lievable day, "),
            ("the day—unbelievable—", 10, 21, "the day—un*believable—*"),
            ("*Titanic sank*", 2, 7, "*Ti*tanic *sank*"),
        ] {
            let mut e = page(raw);
            let line = e.face(0);
            e.select((0, line.cells[from].from), (0, line.cells[to - 1].to));
            let words = e.selected_text();
            assert!(e.toggle_look(0));
            assert_eq!(e.text(), want);
            let bare = |s: Option<String>| s.map(|s| s.replace('*', ""));
            assert_eq!(
                bare(e.selected_text()),
                bare(words),
                "the same words stay selected"
            );
            assert!(e.undo());
            assert_eq!(e.text(), raw);
        }
    }

    /// What's typed into a note or a link is as the rest of it is.
    #[test]
    fn nothing_starts_in_the_middle_of_a_note_or_a_link() {
        for (raw, x, want) in [
            ("%%oil %%", 6, "%%oil lamp%%"),
            ("[[Wren|her ]] sea", 11, "[[Wren|her lamp]] sea"),
        ] {
            let mut e = page(raw);
            e.cx = x;
            assert!(e.toggle_look(0));
            assert_eq!(e.look(), [false; 2], "{raw}");
            e.insert_str("lamp");
            assert_eq!(e.text(), want);
        }
        let mut e = page("%%oil %%");
        e.cx = 8;
        assert!(e.toggle_look(0));
        e.insert_str("lamp");
        assert_eq!(e.text(), "%%oil %%*lamp*");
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

    /// Ada wrote a note to herself over two lines, in the middle of her text.
    /// She goes back into its first line and presses Enter there.
    #[test]
    fn enter_in_a_note_over_two_lines_changes_nothing_in_the_book() {
        let text = "She left. %% ask Bo\nabout the year %% Then it rained.\n\n\
                    It rained all week.\n\n%% check %% Then it stopped.";
        let book = |e: &Editor| {
            let text = crate::notes::strip_notes(&e.text()).replace('\\', "");
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let want = "She left. Then it rained. It rained all week. Then it stopped.";
        assert_eq!(book(&page(text)), want);
        for shift in [false, true] {
            let mut e = page(text);
            e.place(0, "She left. %% ask ".len());
            if shift {
                e.line_break()
            } else {
                e.newline()
            }
            assert_eq!(book(&e), want, "the page is now {:?}", e.text());
        }
    }

    /// Every letter is in these pages once, so each can be followed. Some
    /// stand in a note that goes on over lines. Whatever a writer does at
    /// whatever place, what's in the book stays there, and what's private too.
    #[test]
    fn nothing_moves_between_the_book_and_a_note_over_several_lines() {
        let pages = [
            "ab %% cd ef\ngh ij %% kl mn\n\nop %% qr %% st",
            "ab *cd* %%ef\n\ngh ij\n\nkl%% *mn* op\n%%qr%%st",
            "- ab %%cd\n- ef gh\nij%% kl\n> mn",
            "%%\nab cd\n%% ef",
            "ab\\\ncd %% ef\\\ngh %% ij\nkl",
            "%%ab%% *cd* %%ef\ngh%% ij **kl** %%mn\nop%%",
            "ab %% cd ef\n\ngh ij",
            "ab %% cd\nef *gh*\nij",
            "ab %% cd\n```\nef *gh*\n```\nij %% kl",
            "ab\n```\nef\n```\nij %% kl\nmn %% op",
        ];
        let book = |text: &str| -> String {
            let text = crate::notes::strip_notes(text);
            text.chars()
                .filter(|c| c.is_alphabetic() || *c == '%')
                .collect()
        };
        let mut wrong = Vec::new();
        for text in pages {
            let was = page(text);
            let public = book(text);
            let mut places = Vec::new();
            for y in 0..was.lines.len() {
                let face = was.face(y);
                // Between the two signs of a fence that shows is no place for
                // this: whoever parts one means to.
                let sign = |k: usize| face.cells.get(k).is_some_and(|c| c.c == '%');
                let parts =
                    |x: usize| face.slot(x) > 0 && sign(face.slot(x) - 1) && sign(face.slot(x));
                let stands = |&x: &usize| face.stand(x) == x && x >= face.front && !parts(x);
                places.extend((0..=was.line_len(y)).filter(stands).map(|x| (y, x)));
            }
            let mut look = |what: String, now: &str| {
                let after = book(now);
                let moved = now.chars().filter(|c| {
                    text.contains(*c)
                        && c.is_alphabetic()
                        && public.contains(*c) != after.contains(*c)
                });
                let moved: String = moved.collect();
                if !moved.is_empty() || after.contains('%') {
                    wrong.push(format!("{text:?}\n  {what}: {now:?} moved {moved:?}"));
                }
            };
            type Act = fn(&mut Editor);
            let acts: [(&str, Act); 7] = [
                ("Enter", |e| e.newline()),
                ("Shift+Enter", |e| e.line_break()),
                ("a letter", |e| e.insert('Z')),
                ("a word", |e| e.insert_str("XY")),
                ("paragraphs", |e| e.insert_str("XY\n\nWZ")),
                ("Backspace", |e| e.backspace()),
                ("Delete", |e| e.delete()),
            ];
            for &(y, x) in &places {
                let cells = was.face(y).cells;
                let sign = |c: Option<&clean::Cell>| c.is_some_and(|c| c.c == '%');
                let k = was.face(y).slot(x);
                for (name, act) in acts {
                    // Who rubs out or parts a sign that shows means to.
                    let (left, right) = (k > 0 && sign(cells.get(k - 1)), sign(cells.get(k)));
                    if left && name == "Backspace" || right && name == "Delete" {
                        continue;
                    }
                    let mut e = page(text);
                    e.place(y, x);
                    act(&mut e);
                    look(format!("{name} at {y} {x}"), &e.text());
                }
            }
            for (n, &from) in places.iter().enumerate() {
                for &to in &places[n + 1..] {
                    let face = was.face(from.0);
                    if from.0 == to.0
                        && face.cells[face.between(from.1, to.1)]
                            .iter()
                            .any(|c| c.c == '%')
                    {
                        continue;
                    }
                    let mut e = page(text);
                    e.select(from, to);
                    let cut = e.selected_text_for_cut().unwrap_or_default();
                    look(format!("copied {from:?} to {to:?}"), &cut);
                    e.replace_selection_with("");
                    look(format!("cut {from:?} to {to:?}"), &e.text());
                    let mut e = page(text);
                    e.select(from, to);
                    e.toggle_look(1);
                    look(format!("bold {from:?} to {to:?}"), &e.text());
                }
            }
        }
        let some = wrong.iter().take(12).cloned().collect::<Vec<_>>();
        assert!(
            wrong.is_empty(),
            "{} times:\n{}",
            wrong.len(),
            some.join("\n")
        );
    }

    /// The page reads a note the way the book does, over lines too.
    #[test]
    fn a_note_over_several_lines_shows_as_one() {
        let e = page("She left. %%ask Bo\nabout\nthe year%% Then it rained.");
        let seen = |y: usize, kind: Kind| -> String {
            let cells = e.face(y).cells;
            cells
                .iter()
                .filter(|c| c.kind == kind)
                .map(|c| c.c)
                .collect()
        };
        assert_eq!(seen(0, Kind::Word), "She left. ");
        assert_eq!(seen(0, Kind::Note), "ask Bo");
        assert_eq!(seen(1, Kind::Note), "about");
        assert_eq!(seen(2, Kind::Note), "the year");
        assert_eq!(seen(2, Kind::Word), " Then it rained.");
    }

    /// Each line closes the italics and bold that it has, as after Enter.
    #[test]
    fn lines_pasted_into_a_note_in_italics_leave_no_stars_behind() {
        for mark in ["*", "**", "***"] {
            for (text, before, after) in [
                ("M%%red lamp%%M", "", ""),
                ("Oil M%%red lamp%%M here.", "Oil ", " here."),
                ("M%%red lamp%% out.M", "", " out."),
                ("MSay %%red lamp%%M", "Say ", ""),
                ("MSay %%red lamp%% out.M", "Say ", " out."),
            ] {
                let text = text.replace('M', mark);
                for (from, to) in [(1, 8), (1, 4), (3, 3), (8, 8), (0, 3)] {
                    for paste in [".\n", "x\ny", "x\n\ny", "\ny", "x\nand\n", "a%\nb%"] {
                        let mut e = Editor::from_text(&text);
                        e.clean = true;
                        let note = text[..text.find("red").unwrap()].chars().count();
                        (e.cy, e.cx) = (0, note + to);
                        e.anchor = Some((0, note + from));
                        if from == to {
                            e.anchor = None;
                        }
                        e.replace_selection_with(paste);
                        let now = e.text();
                        let shown: Vec<String> = (0..e.lines.len())
                            .map(|y| e.face(y).cells.iter().map(|c| c.c).collect())
                            .collect();
                        let case = format!("{text:?} {from}..{to} {paste:?}: {now:?}");
                        assert!(shown.iter().all(|l| !l.contains('*')), "{case}");
                        let public = crate::notes::strip_notes(&now);
                        let public = public.replace(['*', '\n'], "");
                        assert_eq!(public, format!("{before}{after}"), "{case}");
                    }
                }
            }
        }
    }

    /// Ada pastes research into a note to herself. It has a note of its own,
    /// and ends with a percent sign.
    #[test]
    fn what_is_pasted_into_a_note_stays_out_of_the_book() {
        let text = "She left. %%ask Bo%% It rained.";
        let never_closed = "She left.\nIt rained. %%ask Bo";
        let mut wrong = Vec::new();
        for pasted in [
            "The ship had two masts.\n\n%%see%% It sank in June.",
            "one %%two%% three",
            "up 50%",
            "% of it",
            "up 50%\nup 60%",
        ] {
            for at in ["ask", " Bo", "%% It"] {
                let mut e = page(text);
                e.place(0, text.find(at).unwrap());
                e.insert_str(pasted);
                let text = e.text();
                let book = crate::notes::strip_notes(&text);
                let book = book.split_whitespace().collect::<Vec<_>>().join(" ");
                let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count();
                let whole =
                    letters(&text) == letters("She left. ask Bo It rained.") + letters(pasted);
                if book != "She left. It rained." || !whole {
                    wrong.push(format!("{pasted:?} before {at:?}: {text:?}"));
                }
            }
            for x in ["It rained. %%".len(), "It rained. %%ask".len()] {
                let mut e = page(never_closed);
                e.place(1, x);
                e.insert_str(pasted);
                let text = e.text();
                let book = crate::notes::strip_notes(&text);
                let book = book.split_whitespace().collect::<Vec<_>>().join(" ");
                if book != "She left. It rained." {
                    wrong.push(format!("{pasted:?} at {x} of the last line: {text:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A link's words are only words. What can't stand among them goes beside
    /// the link, which stays one.
    #[test]
    fn what_is_pasted_into_a_link_leaves_it_a_link() {
        let text = "See [the lighthouse](https://example.org) there.";
        let mut wrong = Vec::new();
        for pasted in [
            "%%a note%%",
            "[@reed]",
            "[1]",
            "x](y",
            "[old](https://a.org)",
        ] {
            let mut e = page(text);
            e.place(0, text.find("lighthouse").unwrap());
            e.insert_str(pasted);
            let face = e.face(0);
            let words = face.cells.iter().filter(|c| c.kind == Kind::Link);
            let words: String = words.map(|c| c.c).collect();
            if !words.contains("lighthouse") || !e.text().contains("](https://example.org)") {
                wrong.push(format!("{pasted:?}: {:?}", e.text()));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Another program left a lone backslash at the end of a line, and a note
    /// or a footnote begins the next one. Ada joins the two.
    #[test]
    fn what_is_joined_behind_a_backslash_stays_what_it_was() {
        let mut wrong = Vec::new();
        for next in ["%%ask Bo%% It", "[^1] It", "*ask* It", "[a](b) It"] {
            let kinds = |line: &Line| -> Vec<(Kind, Look)> {
                let cells = line
                    .cells
                    .iter()
                    .filter(|c| c.c.is_alphabetic() || c.kind.whole());
                cells.map(|c| (c.kind, c.look)).collect()
            };
            let want = kinds(&page(next).face(0));
            for first in ["\\", "- \\", "left.\n\\", "left. \\\\\\"] {
                let y = first.lines().count() - 1;
                let mut e = page(&format!("{first}\n{next}"));
                e.place(y, e.line_len(y));
                e.delete();
                let now = kinds(&e.face(y));
                if !now.ends_with(&want) {
                    wrong.push(format!("{first:?} and {next:?}: {:?}", e.text()));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// What is typed after a cut stands where the words were, on the right side
    /// of a star that stayed. Every short line with stars in it, and every cut.
    #[test]
    fn a_cut_leaves_the_cursor_where_the_words_were() {
        let said = |cells: &[clean::Cell]| cells.iter().map(|c| c.c).collect::<String>();
        let mut wrong = Vec::new();
        let (mut tried, mut lines) = (0, vec![String::new()]);
        for _ in 0..8 {
            lines = (lines.iter())
                .flat_map(|l| ["a", "*", " "].map(|c| format!("{l}{c}")))
                .collect();
            for text in lines.iter().filter(|l| l.contains("**a")) {
                let line = page(text).face(0);
                let n = line.cells.len();
                for (from, to) in (0..n).flat_map(|a| (a + 1..=n).map(move |b| (a, b))) {
                    let mut e = page(text);
                    e.select((0, line.place(from)), (0, line.place(to)));
                    e.delete_selection();
                    let now = e.face(0);
                    // Stars that are marks again aren't shown.
                    if now.cells.len() != n - (to - from) {
                        continue;
                    }
                    tried += 1;
                    let before = now.slot(e.cx);
                    if before != from {
                        let all = said(&now.cells);
                        wrong.push(format!("{text:?} {from}..{to}: {all:?} at {before}"));
                    }
                }
            }
        }
        assert!(tried > 10_000, "{tried}");
        wrong.sort_by_key(String::len);
        assert!(
            wrong.is_empty(),
            "{}: {:#?}",
            wrong.len(),
            &wrong[..wrong.len().min(12)]
        );
    }

    /// The page after `words` were cut and pasted in front of `before`.
    fn cut_and_pasted(text: &str, words: &str, before: &str) -> Editor {
        let mut e = page(text);
        let at = |e: &Editor, word: &str| e.text().find(word).unwrap();
        let from = at(&e, words);
        e.select((0, from), (0, from + words.len()));
        let cut = e.selected_text_for_cut().unwrap();
        e.delete_selection();
        let to = at(&e, before);
        e.place(0, to);
        e.insert_str(&cut);
        e
    }

    /// Ada puts the words of a note to herself in another order.
    #[test]
    fn words_cut_and_pasted_inside_a_note_stay_out_of_the_book() {
        let e = cut_and_pasted("She left. %% ask Bo about Ada %%", "about ", "ask");
        let text = e.text();
        let book = crate::notes::strip_notes(&text);
        assert_eq!(book.trim(), "She left.", "the page is now {text:?}");
    }

    /// And the words of a link.
    #[test]
    fn words_cut_and_pasted_inside_a_link_leave_it_a_link() {
        let text = "See [the old lighthouse](https://example.org/lamp) now.";
        let e = cut_and_pasted(text, "old ", "the");
        let shown: String = e.face(0).letters().into_iter().collect();
        assert_eq!(shown, "See old the lighthouse now.", "{:?}", e.text());
    }
}
