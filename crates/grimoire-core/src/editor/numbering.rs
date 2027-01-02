//! Keep a scene's paragraph context beside its lines. Editing a word in a
//! paragraph leaves the context of all its neighbours alone.

use super::Editor;
use crate::clean::{self, At, Block, Noted, Scan, Side};
use std::ops::Range;

/// How this edit arrived at a line: newly typed syntax, or a paragraph whose
/// meaning was already known before the edit.
#[derive(Debug, Clone, Copy)]
pub(super) enum Form {
    Read,
    Keep(Block, usize),
    Continue(u32),
}

impl Editor {
    pub(super) fn at(&self, y: usize) -> At {
        self.paragraphs
            .borrow_mut()
            .get_or_insert_with(|| clean::paragraphs(&self.lines))[y]
    }

    /// The one changed line, whether signs are on screen or not.
    pub(super) fn write_line(&mut self, y: usize, text: String, form: Form) {
        self.write_rows(y..y + 1, [(text, form)]);
    }

    /// Replace a range whose new paragraphs are in order. Other paragraphs
    /// keep their membership from before the edit. Stop when the next line's
    /// context is what it was. A changed fence can affect lines above it.
    ///
    /// Returns how many empty lines below left the paragraph they were in.
    pub(super) fn write_rows(
        &mut self,
        old: Range<usize>,
        new: impl IntoIterator<Item = (String, Form), IntoIter: ExactSizeIterator>,
    ) -> usize {
        let (mut left, mut back) = (0, self.lost.breaks);
        let new = new.into_iter();
        let size = new.len();
        let end = old.start + size;
        let start = old.start;
        let known = self
            .paragraphs
            .get_mut()
            .get_or_insert_with(|| clean::paragraphs(&self.lines));
        let removed_start = old
            .clone()
            .rev()
            .find(|&y| known[y].kind(&self.lines[y]).0 == Block::Number(1));
        let mut restart = removed_start;
        let fence_changed = self.lines[old.clone()].iter().any(|l| clean::fence(l) != 0);
        // What is in a note is read from the whole scene again when a sign that
        // can change it comes or goes, and when one goes on over lines.
        let signs = |l: &str| l.contains("%%") || l.contains('`');
        let mut notes = old.len() != size
            || self.lines[old.clone()].iter().any(|l| signs(l))
            || known.iter().any(|at| at.noted != Noted::default());
        let mut has_fence = false;
        let mut forms = Vec::new();
        self.lines.splice(
            old.clone(),
            new.map(|(text, form)| {
                has_fence |= clean::fence(&text) != 0;
                notes |= signs(&text);
                forms.push(form);
                text
            }),
        );
        let source = (fence_changed || has_fence).then(|| clean::source_lines(&self.lines));

        let removed = old.len();
        if removed != size {
            let in_source = known.get(start).is_some_and(|at| at.source)
                && (!old.is_empty() || start > 0 && known[start - 1].source);
            known.splice(
                old,
                std::iter::repeat_n(
                    At {
                        source: in_source,
                        ..At::default()
                    },
                    size,
                ),
            );
        }
        // The lines whose notes changed, as far as from the first to the last.
        let noted = notes.then(|| clean::noted(&self.lines));
        let changed = noted.as_ref().and_then(|noted| {
            let differs = |y: &usize| known[*y].noted != noted[*y];
            let first = (0..noted.len()).find(differs)?;
            Some((first, (0..noted.len()).rfind(differs)?))
        });
        if let Some(noted) = noted {
            for (at, noted) in known.iter_mut().zip(noted) {
                at.noted = noted;
            }
        }
        let first = if source.is_some() {
            0
        } else {
            changed.map_or(start, |(first, _)| start.min(first))
        };
        let mut scan = first
            .checked_sub(1)
            .map_or(Scan::default(), |y| known[y].after(&self.lines[y]));
        for (y, (text, at)) in self.lines.iter_mut().zip(known).enumerate().skip(first) {
            let fresh = (start..end).contains(&y);
            let source_here = source.as_ref().map_or(at.source, |source| source[y]);
            let settled = y >= end && changed.is_none_or(|(_, last)| y > last);
            if settled && source.is_none() && scan == at.scan && restart.is_none() {
                break;
            }
            // Words are there again for the empty lines below to go on from.
            if y >= end && back > 0 {
                let words = &Side::of(text).1[at.kind(text).1..];
                let again = !source_here && scan.is_continued() && words.is_empty();
                back = if again { back - 1 } else { 0 };
                if again {
                    text.push('\\');
                }
            }
            // An empty line or item has only its sign to go on in the next one, and with
            // nothing above to go on from it would be a backslash.
            let was = match forms.get(y.wrapping_sub(start)) {
                Some(Form::Read) => scan,
                Some(Form::Keep(block, _)) => At::for_block(*block).scan,
                Some(Form::Continue(n)) => Scan::for_block(Block::Number(*n)),
                None => at.scan,
            };
            if self.clean
                && !source_here
                && (fresh || at.scan.is_continued())
                && !scan.is_continued()
                && &Side::of(text).1[was.kind(text).1..] == "\\"
            {
                text.pop();
                left += usize::from(!fresh);
                let end = text.chars().count();
                if y == self.cy {
                    self.cx = self.cx.min(end);
                }
                if let Some((row, x)) = &mut self.anchor
                    && *row == y
                {
                    *x = (*x).min(end);
                }
            }
            if !source_here {
                let form = if fresh {
                    forms[y - start]
                } else if at.source {
                    Form::Read
                } else {
                    let origin = if y < start { y } else { y + removed - size };
                    Form::Keep(at.kind(text).0, origin)
                };
                let rebase = matches!(form, Form::Keep(Block::Number(n), origin)
                    if n > 1 && restart.is_some_and(|first| origin > first));
                if y >= start
                    && (rebase
                        || matches!(form, Form::Continue(_))
                        || !scan.is_continued()
                            && (matches!(scan.kind(text).0, Block::Heading(_))
                                || crate::prose::is_scene_break(Side::of(text).1))
                        || matches!(form, Form::Keep(Block::Number(1), origin)
                            if restart.is_some_and(|first| origin >= first))
                        || matches!(form, Form::Read) && scan.kind(text).0 == Block::Number(1))
                {
                    restart = None;
                }
                if let Some((prefix, delta)) = carry_list(text, scan, form, rebase) {
                    let move_to = |x: usize| {
                        if x >= prefix {
                            x.saturating_add_signed(delta)
                        } else {
                            x
                        }
                    };
                    if y == self.cy {
                        self.cx = move_to(self.cx);
                    }
                    if let Some((row, x)) = &mut self.anchor
                        && *row == y
                    {
                        *x = move_to(*x);
                    }
                }
            }
            *at = At {
                scan,
                source: source_here,
                noted: at.noted,
            };
            scan = at.after(text);
        }
        left
    }
}

/// Keep a previously read list item, or keep a paragraph's literal number.
/// The changes are to signs only, with the corresponding move of the caret.
pub(super) fn carry_list(
    text: &mut String,
    scan: Scan,
    form: Form,
    rebase: bool,
) -> Option<(usize, isize)> {
    match form {
        Form::Read => None,
        Form::Keep(Block::Number(was), _) | Form::Continue(was) => {
            let (side, words) = Side::of(text);
            let (_, sign) = Scan::for_block(Block::Number(was)).kind(text);
            let sign = (sign > 0 && words.as_bytes().first().is_some_and(u8::is_ascii_digit))
                .then_some(sign)?;
            let n = if rebase || was == 1 && !matches!(form, Form::Continue(_)) {
                1
            } else {
                scan.next()
            };
            if n == was {
                return None;
            }
            let start = side.sign().len();
            let replacement = Block::Number(n).sign();
            // If the new place is inside a paragraph, its original digits
            // are still words on that line. Leave them alone.
            if scan.kind(&replacement).0 != Block::Number(n) {
                return None;
            }
            let delta = replacement.len() as isize - sign as isize;
            text.replace_range(start..start + sign, &replacement);
            Some((start + sign, delta))
        }
        Form::Keep(..) => scan.keep_prose(text).map(|at| (at, 1)),
    }
}
