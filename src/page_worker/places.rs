//! Where the scene's letters stand on the pages, and the way back: from a
//! click, from the cursor, from a selection.

use super::protocol::Letter;
use grimoire_core::export::page::Chapter;

/// A place in a scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub scene: usize,
    pub line: usize,
    pub col: usize,
}

/// Something printed, and the chars of the scene that it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    at: At,
    to: usize,
    c: char,
    x: f32,
    width: f32,
    /// It's in words that run from right to left, as in Hebrew.
    back: bool,
}

impl Spot {
    /// Where the cursor stands before it, and where behind it.
    fn sides(&self) -> (f32, f32) {
        let (left, right) = (self.x, self.x + self.width);
        if self.back {
            (right, left)
        } else {
            (left, right)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    page: u32,
    baseline: f32,
    size: f32,
    spots: std::ops::Range<usize>,
}

/// Part of a line of a page, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub page: u32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub baseline: f32,
}

#[derive(Debug, Default)]
pub struct Places {
    spots: Vec<Spot>,
    rows: Vec<Row>,
}

impl Row {
    fn top(&self) -> f32 {
        self.baseline - self.size * 0.95
    }
    fn bottom(&self) -> f32 {
        self.baseline + self.size * 0.3
    }
    fn band(&self, left: f32, right: f32) -> Band {
        Band {
            page: self.page,
            left,
            right,
            top: self.top(),
            bottom: self.bottom(),
            baseline: self.baseline,
        }
    }
}

impl Places {
    pub fn new(chapter: &Chapter, letters: &[Letter]) -> Places {
        let mut places = Places::default();
        for letter in letters {
            let at = chapter
                .pieces
                .binary_search_by_key(&(letter.piece as usize), |p| p.at);
            // The running head and the headings aren't in any scene.
            let Some(piece) = at.ok().map(|i| &chapter.pieces[i]) else {
                continue;
            };
            let first = piece.letters.partition_point(|l| l.byte < letter.from);
            let said: Vec<_> = piece.letters[first..]
                .iter()
                .take_while(|l| l.byte < letter.from + letter.len.max(1))
                .collect();
            let (Some(one), Some(last)) = (said.first(), said.last()) else {
                continue;
            };
            let same_row = places.rows.last().is_some_and(|r| {
                r.page == letter.page
                    // A raised or lowered glyph still belongs to this line.
                    && (r.baseline - letter.baseline).abs() < 0.5 * r.size.max(letter.size)
                    // With Hebrew in it, a line's words can come in any order.
                    && ((r.baseline - letter.baseline).abs() < 0.01
                        || places.spots.last().is_some_and(|s| s.x <= letter.x + 0.5))
            });
            if !same_row {
                let end = places.spots.len();
                places.rows.push(Row {
                    page: letter.page,
                    baseline: letter.baseline,
                    size: letter.size,
                    spots: end..end,
                });
            }
            // Two letters drawn as one are still two places.
            let width = letter.width / said.len() as f32;
            let whole = one.from == last.from;
            for (n, l) in said.iter().enumerate() {
                if whole && n > 0 {
                    break;
                }
                places.spots.push(Spot {
                    at: At {
                        scene: piece.scene,
                        line: piece.line,
                        col: l.from,
                    },
                    to: l.to,
                    c: l.c,
                    x: letter.x + width * n as f32,
                    width: if whole { letter.width } else { width },
                    back: false,
                });
            }
            if let Some(row) = places.rows.last_mut() {
                row.spots.end = places.spots.len();
                if letter.size > row.size {
                    row.baseline = letter.baseline;
                    row.size = letter.size;
                }
            }
        }
        for row in &places.rows {
            let spots = &mut places.spots[row.spots.clone()];
            spots.sort_by(|a, b| a.x.total_cmp(&b.x));
            // From the left, each Hebrew letter comes before the one that was
            // written before it.
            for right in 1..spots.len() {
                let (one, two) = (spots[right - 1], spots[right]);
                let same = (one.at.scene, one.at.line) == (two.at.scene, two.at.line);
                if same && two.to == one.at.col {
                    spots[right - 1].back = true;
                    spots[right].back = true;
                }
            }
        }
        places.rows.sort_by(|a, b| {
            let page = a.page.cmp(&b.page);
            page.then(a.baseline.total_cmp(&b.baseline))
        });
        places
    }

    /// Where the cursor stands: the row, and how far along.
    fn stands(&self, at: At) -> Option<(usize, f32)> {
        let row_of = |i: usize| self.rows.iter().position(|r| r.spots.contains(&i));
        let here = |s: &Spot| (s.at.scene, s.at.line) == (at.scene, at.line);
        let spots = || self.spots.iter().enumerate().filter(|(_, s)| here(s));
        let before = spots().filter(|(_, s)| s.at.col < at.col);
        let before = before.max_by_key(|(_, s)| s.at.col).map(|(i, _)| i);
        let after = spots().filter(|(_, s)| s.at.col >= at.col);
        let after = after.min_by_key(|(_, s)| s.at.col).map(|(i, _)| i);
        if let Some(b) = before {
            let (row, spot) = (row_of(b)?, self.spots[b]);
            // Between two rows: the start of the next one. A raised number is a
            // row of its own too, but it stands further on.
            if let Some(a) = after
                && let Some(next) = row_of(a)
                && next != row
                && (spot.c == ' '
                    || self.spots[a].at.col > at.col
                    || (self.spots[a].x <= spot.x) != spot.back)
            {
                return Some((next, self.spots[a].sides().0));
            }
            // Spaces at the end of a row take no room there.
            let hidden = if after.is_none() {
                at.col.saturating_sub(spot.to)
            } else {
                0
            };
            let space = self.rows[row].size * if spot.back { -0.25 } else { 0.25 };
            return Some((row, spot.sides().1 + hidden as f32 * space));
        }
        let a = after?;
        Some((row_of(a)?, self.spots[a].sides().0))
    }

    /// A line as high as the letters, where the cursor stands.
    pub fn caret(&self, at: At) -> Option<Band> {
        let (row, x) = self.stands(at)?;
        Some(self.rows[row].band(x, x))
    }

    fn in_row(&self, row: usize, x: f32) -> Option<At> {
        let spots = &self.spots[self.rows[row].spots.clone()];
        let spot = spots.iter().min_by(|a, b| {
            let off = |s: &Spot| (s.x - x).max(x - s.x - s.width).max(0.0);
            off(a).total_cmp(&off(b))
        })?;
        let after = (x > spot.x + spot.width / 2.0) != spot.back;
        self.beside(row, spot, after)
    }

    /// Before or after a letter of a row, and still in that row.
    fn beside(&self, row: usize, spot: &Spot, after: bool) -> Option<At> {
        let spots = &self.spots[self.rows[row].spots.clone()];
        // After the space that ends a row the cursor would be in the next.
        let last = spots.iter().max_by_key(|s| s.at)?;
        let ends_here = last.at == spot.at && spot.c == ' ' && spots.len() > 1;
        let col = if after && !ends_here {
            spot.to
        } else {
            spot.at.col
        };
        let to = At { col, ..spot.at };
        if self.stands(to).is_none_or(|(there, _)| there == row) {
            return Some(to);
        }
        // Where a row breaks inside a word, its end is the start of the next.
        // Before its last letter the cursor stays in it.
        Some(last.at)
    }

    /// The place nearest to a point on a page.
    pub fn at(&self, page: u32, x: f32, y: f32) -> Option<At> {
        let row = (self.rows.iter().enumerate())
            .filter(|(_, r)| r.page == page)
            .min_by(|(_, a), (_, b)| {
                let off = |r: &Row| (r.top() - y).max(y - r.bottom()).max(0.0);
                off(a).total_cmp(&off(b))
            })?
            .0;
        self.in_row(row, x)
    }

    /// A row up or down, `x` along. None: there is no such row.
    pub fn row_from(&self, at: At, rows: isize, x: f32) -> Option<At> {
        let (row, _) = self.stands(at)?;
        let row = row
            .checked_add_signed(rows)
            .filter(|r| *r < self.rows.len())?;
        self.in_row(row, x)
    }

    /// The two ends of the row the cursor is in.
    pub fn ends(&self, at: At) -> Option<(At, At)> {
        let (row, _) = self.stands(at)?;
        // By what was written first and last. Where Hebrew and English share a
        // row, neither has to be at a side of it.
        let spots = &self.spots[self.rows[row].spots.clone()];
        let first = spots.iter().min_by_key(|s| s.at)?;
        let last = spots.iter().max_by_key(|s| s.at)?;
        Some((
            self.beside(row, first, false)?,
            self.beside(row, last, true)?,
        ))
    }

    /// The rows from one place to another in the same scene, each as far as
    /// it is taken in.
    pub fn between(&self, from: At, to: At) -> Vec<Band> {
        let mut bands = Vec::new();
        for row in &self.rows {
            let taken = |s: &Spot| s.at >= from && s.at < to && s.at.scene == from.scene;
            let spots = &self.spots[row.spots.clone()];
            // What's taken in can stand in two places, around words that aren't.
            for run in spots.chunk_by(|a, b| taken(a) == taken(b)) {
                if !run.first().is_some_and(taken) {
                    continue;
                }
                let left = run.iter().map(|s| s.x).reduce(f32::min);
                let right = run.iter().map(|s| s.x + s.width).reduce(f32::max);
                if let (Some(left), Some(right)) = (left, right) {
                    bands.push(row.band(left, right));
                }
            }
        }
        bands
    }

    /// The letters of a row right of the cursor, as a band: what moves aside
    /// for a letter that isn't on the page yet.
    pub fn after(&self, at: At) -> Option<Band> {
        let (row, x) = self.stands(at)?;
        // In Hebrew it's what's on the left. The page shows that itself, a
        // moment later.
        if self.spots[self.rows[row].spots.clone()]
            .iter()
            .any(|s| s.back)
        {
            return None;
        }
        let end = self.spots[self.rows[row].spots.clone()]
            .iter()
            .map(|s| s.x + s.width)
            .reduce(f32::max)?;
        Some(self.rows[row].band(x, end.max(x)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grimoire_core::export::page::{Letter as Said, Piece};

    /// Letters ten wide and rows twenty high; a row takes five letters.
    fn laid(lines: &[&str]) -> Places {
        let mut chapter = Chapter::default();
        let mut letters = Vec::new();
        let mut row = 0;
        for (line, text) in lines.iter().enumerate() {
            let at = 100 * (line + 1);
            let said = text.chars().enumerate().map(|(i, c)| Said {
                byte: i as u32,
                c,
                from: i,
                to: i + 1,
            });
            chapter.pieces.push(Piece {
                at,
                scene: 7,
                line,
                letters: said.collect(),
                locked: false,
            });
            for i in 0..text.len() {
                letters.push(Letter {
                    page: 0,
                    piece: at as u32,
                    from: i as u32,
                    len: 1,
                    x: (i % 5) as f32 * 10.0,
                    baseline: (row + i / 5) as f32 * 20.0 + 15.0,
                    width: 10.0,
                    size: 12.0,
                });
            }
            row += text.len().div_ceil(5);
        }
        Places::new(&chapter, &letters)
    }

    fn at(line: usize, col: usize) -> At {
        At {
            scene: 7,
            line,
            col,
        }
    }

    #[test]
    fn a_click_and_the_cursor_agree() {
        let places = laid(&["The lamp", "went out"]);
        for (line, col) in [(0, 0), (0, 3), (0, 6), (0, 8), (1, 0), (1, 7)] {
            let caret = places.caret(at(line, col)).unwrap();
            let y = (caret.top + caret.bottom) / 2.0;
            assert_eq!(
                places.at(0, caret.left, y),
                Some(at(line, col)),
                "{line}:{col}"
            );
        }
        // Left of the middle of a letter is before it.
        assert_eq!(places.at(0, 14.0, 10.0), Some(at(0, 1)));
        assert_eq!(places.at(0, 16.0, 10.0), Some(at(0, 2)));
        assert_eq!(places.at(0, 500.0, 500.0), Some(at(1, 8)));
        assert_eq!(places.at(3, 0.0, 0.0), None);
    }

    #[test]
    fn r2_end_stays_on_a_row_that_breaks_inside_a_word() {
        let places = laid(&["Thelampwentout"]);
        let end = places.ends(at(0, 1)).unwrap().1;
        assert_eq!(end, at(0, 4));
        assert_eq!(places.caret(end).unwrap().baseline, 15.0);
    }

    #[test]
    fn r6_click_at_the_end_of_a_wrap_stays_on_that_row() {
        let places = laid(&["Thelampwentout"]);
        assert_eq!(places.at(0, 49.0, 15.0), Some(at(0, 4)));
        let one = laid(&["Then"]);
        assert_eq!(one.at(0, 49.0, 15.0), Some(at(0, 4)));
    }

    #[test]
    fn r5_end_stays_after_the_word_at_a_real_typst_line_wrap() {
        let text = "Then she";
        let prefix = "#set page(width: 36pt, height: 100pt, margin: 2pt)\n\
                      #set text(font: \"Liberation Mono\", size: 10pt)\n#par[#";
        let mut chapter = Chapter::default();
        chapter.pieces.push(Piece {
            at: prefix.len(),
            scene: 7,
            line: 0,
            letters: text
                .char_indices()
                .map(|(i, c)| Said {
                    byte: i as u32,
                    c,
                    from: i,
                    to: i + 1,
                })
                .collect(),
            locked: false,
        });
        let mut helper = super::super::Helper::start().unwrap();
        let layout = helper.lay_out(&format!("{prefix}\"{text}\"]")).unwrap();
        let places = Places::new(&chapter, &layout.letters);
        let first = places.caret(at(0, 0)).unwrap().baseline;
        assert!(places.caret(at(0, 5)).unwrap().baseline > first);
        let (_, end) = places.ends(at(0, 0)).unwrap();
        assert_eq!(end, at(0, 4));
        assert_eq!(places.caret(end).unwrap().baseline, first);
        assert_eq!(places.at(0, 35.0, first), Some(end));
    }

    /// Hebrew runs from right to left, and the page names its letters from the
    /// left. A word in English stands the other way round among them.
    #[test]
    fn the_cursor_stands_right_in_a_language_from_right_to_left() {
        let (words, mixed) = (
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5d1}\u{5d0}",
            "\u{5d0}\u{5d1} sea \u{5d2}\u{5d3}",
        );
        for (text, english) in [(words, 0..0), (mixed, 3..6)] {
            let prefix = "#set text(size: 10pt, lang: \"he\")\n#par[#";
            let mut chapter = Chapter::default();
            let said = text.char_indices().enumerate().map(|(n, (i, c))| Said {
                byte: i as u32,
                c,
                from: n,
                to: n + 1,
            });
            chapter.pieces.push(Piece {
                at: prefix.len(),
                scene: 7,
                line: 0,
                letters: said.collect(),
                locked: false,
            });
            let mut helper = super::super::Helper::start().unwrap();
            let layout = helper.lay_out(&format!("{prefix}\"{text}\"]")).unwrap();
            let places = Places::new(&chapter, &layout.letters);
            let spot = |col: usize| *places.spots.iter().find(|s| s.at.col == col).unwrap();
            let count = text.chars().count();
            let (left, right) = (spot(count - 1).x, spot(0).x + spot(0).width);
            assert!(left < spot(0).x, "the page has it from left to right");
            assert_eq!(places.caret(at(0, 0)).unwrap().left, right);
            assert_eq!(places.caret(at(0, count)).unwrap().left, left);
            assert_eq!(places.ends(at(0, 2)), Some((at(0, 0), at(0, count))));
            for col in 0..count {
                let (one, back) = (spot(col), !english.contains(&col));
                let behind = if back { one.x } else { one.x + one.width };
                assert_eq!(
                    places.caret(at(0, col + 1)).unwrap().left,
                    behind,
                    "{text} {col}"
                );
                // One half of a letter is before it, and the other behind it.
                let y = places.rows[0].baseline;
                for (x, half) in [
                    (one.x + one.width * 0.3, back),
                    (one.x + one.width * 0.7, !back),
                ] {
                    let col = col + usize::from(half);
                    assert_eq!(places.at(0, x, y), Some(at(0, col)), "{text} {col}");
                }
            }
        }
    }

    /// English and Hebrew in one row, whichever of them the paragraph is in.
    #[test]
    fn a_row_in_two_directions_has_its_ends_and_what_is_selected() {
        let (ab, gd) = ("\u{5d0}\u{5d1}", "\u{5d2}\u{5d3}");
        let rows = [
            format!("sea {ab}"),
            format!("{ab} sea"),
            format!("{ab} sea {gd}"),
            format!("sea {ab} tide"),
        ];
        for (text, lang) in rows.iter().flat_map(|t| [(t, "en"), (t, "he")]) {
            let prefix = format!("#set text(size: 10pt, lang: \"{lang}\")\n#par[#");
            let said = text.char_indices().enumerate().map(|(n, (i, c))| Said {
                byte: i as u32,
                c,
                from: n,
                to: n + 1,
            });
            let mut chapter = Chapter::default();
            chapter.pieces.push(Piece {
                at: prefix.len(),
                scene: 7,
                line: 0,
                letters: said.collect(),
                locked: false,
            });
            let mut helper = super::super::Helper::start().unwrap();
            let layout = helper.lay_out(&format!("{prefix}\"{text}\"]")).unwrap();
            let places = Places::new(&chapter, &layout.letters);
            assert_eq!(places.rows.len(), 1, "{text} {lang}");
            let count = text.chars().count();
            for col in 0..=count {
                let ends = places.ends(at(0, col));
                assert_eq!(ends, Some((at(0, 0), at(0, count))), "{text} {lang} {col}");
            }
            for from in 0..count {
                for to in from + 1..=count {
                    let bands = places.between(at(0, from), at(0, to));
                    for spot in &places.spots {
                        let middle = spot.x + spot.width / 2.0;
                        let inside = bands.iter().filter(|b| b.left < middle && middle < b.right);
                        let want = usize::from((from..to).contains(&spot.at.col));
                        assert_eq!(inside.count(), want, "{text} {lang} {from}..{to}: {spot:?}");
                    }
                    if from + 1 == to {
                        assert_eq!(bands.len(), 1);
                    }
                }
            }
        }
    }

    #[test]
    fn rows_are_walked_and_their_ends_found() {
        let places = laid(&["The lamp", "went out"]);
        assert_eq!(places.row_from(at(0, 1), 1, 10.0), Some(at(0, 6)));
        assert_eq!(places.row_from(at(0, 6), 1, 10.0), Some(at(1, 1)));
        assert_eq!(places.row_from(at(0, 6), -2, 10.0), None);
        assert_eq!(places.ends(at(0, 6)), Some((at(0, 5), at(0, 8))));
        // The space at the end of a row belongs to it, and what's after it doesn't.
        let places = laid(&["Then she"]);
        assert_eq!(places.ends(at(0, 1)), Some((at(0, 0), at(0, 4))));
        assert_eq!(places.caret(at(0, 5)).unwrap().left, 0.0);
    }

    #[test]
    fn a_row_that_breaks_inside_a_word_ends_where_the_next_begins() {
        let places = laid(&["Thelampwentout"]);
        let caret = places.caret(at(0, 5)).unwrap();
        assert_eq!((caret.left, caret.baseline), (0.0, 35.0));
        assert_eq!(places.at(0, 0.0, 35.0), Some(at(0, 5)));
        // Up and Down go through every row, at either side.
        for x in [0.0, 500.0] {
            let mut now = at(0, 0);
            for (step, baseline) in [(1, 35.0), (1, 55.0), (-1, 35.0), (-1, 15.0)] {
                now = places.row_from(now, step, x).unwrap();
                let caret = places.caret(now).unwrap();
                assert_eq!(caret.baseline, baseline, "{x}: {now:?}");
            }
        }
    }

    #[test]
    fn a_selection_is_a_band_in_each_row() {
        let places = laid(&["The lamp", "went out"]);
        let bands = places.between(at(0, 4), at(1, 2));
        let sides: Vec<_> = bands.iter().map(|b| (b.left, b.right)).collect();
        assert_eq!(sides, [(40.0, 50.0), (0.0, 30.0), (0.0, 20.0)]);
        assert_eq!(places.after(at(0, 6)).unwrap().right, 30.0);
    }

    #[test]
    fn a_space_the_page_leaves_out_still_moves_the_cursor() {
        let places = laid(&["Lamp"]);
        let end = places.caret(at(0, 4)).unwrap().left;
        assert_eq!(places.caret(at(0, 5)).unwrap().left, end + 3.0);
    }

    #[test]
    fn r3_a_raised_letter_does_not_split_a_row() {
        let mut chapter = Chapter::default();
        let mut letters = Vec::new();
        let mut said = Vec::new();
        for (i, c) in "a¹b".chars().enumerate() {
            said.push(Said {
                byte: i as u32,
                c,
                from: i,
                to: i + 1,
            });
            letters.push(Letter {
                page: 0,
                piece: 100,
                from: i as u32,
                len: 1,
                x: i as f32 * 10.0,
                baseline: if i == 1 { 11.0 } else { 15.0 },
                width: 10.0,
                size: if i == 1 { 8.0 } else { 12.0 },
            });
        }
        chapter.pieces.push(Piece {
            at: 100,
            scene: 7,
            line: 0,
            letters: said,
            locked: false,
        });
        let places = Places::new(&chapter, &letters);
        assert_eq!(places.at(0, 29.0, 15.0), Some(at(0, 3)));
        assert_eq!(places.row_from(at(0, 1), 1, 15.0), None);
    }
}
