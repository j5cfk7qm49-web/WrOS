//! What a reader sees as one letter.
//!
//! Text can hold several codes for one letter: an accent as a code of its own
//! after the letter it sits on (how a Mac spells file names, and how much
//! pasted text arrives), the vowel signs of Hindi, an emoji joined out of
//! three. The cursor, the wrap and deleting all go by the whole letter, so
//! nothing stops inside one and pulls it apart.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Letters that never sit on the one before them. Not all there are, but the
/// ones most prose is made of: Latin, Greek and Cyrillic, dashes and quotes,
/// Chinese, Japanese and Korean.
fn stands_alone(c: char) -> bool {
    matches!(c,
        '\0'..='\u{2ff}'
        | '\u{370}'..='\u{482}'
        | '\u{48a}'..='\u{590}'
        | '\u{1e00}'..='\u{200a}'
        | '\u{2010}'..='\u{2027}'
        | '\u{3000}'..='\u{3029}'
        | '\u{3030}'..='\u{3098}'
        | '\u{309b}'..='\u{a66e}'
        | '\u{ac00}'..='\u{d7a3}')
}

/// Does a letter surely end between `a` and `b`, whatever stands before them?
fn parts(a: char, b: char) -> bool {
    if stands_alone(a) && stands_alone(b) {
        return true;
    }
    // Two codes can be in one letter because of what comes before both: an
    // emoji that is joined to the next, a letter of Hindi that is tied to it.
    // Halves of flags pair up from the first, so between two it's never sure.
    // (A woman, and Ka with its joining sign: as codes, since no screen shows them.)
    ["", "\u{1f469}", "\u{915}\u{94d}"].iter().all(|before| {
        let text = format!("{before}{a}{b}");
        let between = text.len() - b.len_utf8();
        text.grapheme_indices(true).any(|(at, _)| at == between)
    })
}

/// Where the letter that char `at` is part of begins and ends.
fn letter(chars: &[char], at: usize) -> (usize, usize) {
    // Either way to a place where one surely ends, however far that is.
    let mut start = at;
    while start > 0 && !parts(chars[start - 1], chars[start]) {
        start -= 1;
    }
    let mut stop = at + 1;
    while stop < chars.len() && !parts(chars[stop - 1], chars[stop]) {
        stop += 1;
    }
    if stop - start == 1 {
        return (start, stop);
    }
    let near: String = chars[start..stop].iter().collect();
    for g in near.graphemes(true) {
        let end = start + g.chars().count();
        if at < end {
            return (start, end);
        }
        start = end;
    }
    (at, at + 1)
}

/// The next place after `at` that a cursor may stand.
pub fn after(chars: &[char], at: usize) -> usize {
    if at >= chars.len() {
        return chars.len();
    }
    letter(chars, at).1
}

/// The last place before `at` that a cursor may stand.
pub fn before(chars: &[char], at: usize) -> usize {
    match at.min(chars.len()) {
        0 => 0,
        at => letter(chars, at - 1).0,
    }
}

/// `at`, or the start of the letter it is in the middle of.
pub fn start_of(chars: &[char], at: usize) -> usize {
    if at == 0 || at >= chars.len() {
        return at.min(chars.len());
    }
    letter(chars, at).0
}

/// Where Backspace at `at` deletes back to: the whole letter, except in the
/// scripts whose vowel signs and tone marks are typed one at a time, where it
/// takes back the last one typed.
pub fn rubbed_out(chars: &[char], at: usize) -> usize {
    let at = at.min(chars.len());
    let start = before(chars, at);
    match chars.get(start) {
        Some(c)
            if matches!(*c, '\u{590}'..='\u{109f}' | '\u{1700}'..='\u{1cff}' | '\u{a800}'..='\u{aaff}' | '\u{11000}'..='\u{11fff}')
                && c.is_alphabetic()
                && at > start =>
        {
            at - 1
        }
        _ => start,
    }
}

/// The columns `c` takes on screen by itself. The terminal draws a tab or
/// other control character as nothing, and an accent on the letter before it.
fn width(c: char) -> usize {
    if c.is_control() {
        0
    } else {
        c.width().unwrap_or(0)
    }
}

/// The columns each char takes on screen, the one measure the wrap and the
/// cursor both use. A letter of several codes is measured whole, as the
/// screen draws it, and its columns are put down to the first.
pub fn widths(chars: &[char]) -> Vec<usize> {
    let mut out: Vec<usize> = chars.iter().map(|c| width(*c)).collect();
    if !chars.iter().all(|c| stands_alone(*c)) {
        let text: String = chars.iter().collect();
        let mut i = 0;
        for g in text.graphemes(true) {
            let n = g.chars().count();
            if n > 1 {
                out[i] = g.width();
                out[i + 1..i + n].fill(0);
            }
            i += n;
        }
    }
    out
}

/// A code that shows on, or inside, the letter before it.
pub fn is_mark(c: char) -> bool {
    width(c) == 0 && !c.is_control() && !matches!(c, '\u{200b}' | '\u{2028}' | '\u{2029}')
}

/// Whether char `i` is part of a word: letters, digits, the apostrophe inside
/// "don't", and the marks on any of them.
pub fn in_word(chars: &[char], i: usize) -> bool {
    let letter = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’');
    letter(chars[i])
        || (is_mark(chars[i])
            && chars[..i]
                .iter()
                .rev()
                .find(|c| !is_mark(**c))
                .is_some_and(|c| letter(*c)))
}

/// Chinese and Japanese, which are written without spaces: a line may break
/// between any two of their letters.
fn unspaced(c: char) -> bool {
    matches!(c,
        '\u{2e80}'..='\u{312f}'
        | '\u{31f0}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3ffff}')
}

/// Whether a row may end before char `at`: after a space, and between letters
/// written without them. Never in the middle of a letter, and never so that a
/// row opens with a full stop or closes with an opening quote.
pub fn may_break(chars: &[char], at: usize) -> bool {
    const CLOSES: &str = "、。，．・：；？！）」』】〉》〕｝〟ー々ゝゞヽヾ…—～”’,.:;?!)]}%";
    const OPENS: &str = "（「『【〈《〔｛〝“‘([{";
    let (a, b) = (chars[at - 1], chars[at]);
    let between = (unspaced(a) || unspaced(b)) && b != ' ';
    (a == ' ' || (between && !CLOSES.contains(b) && !OPENS.contains(a)))
        && start_of(chars, at) == at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn a_letter_of_several_codes_is_one() {
        for (letter, wide) in [
            ("e", 1),
            ("é", 1),
            ("e\u{301}", 1),
            ("e\u{301}\u{323}", 1),
            ("中", 2),
            ("❤\u{fe0f}", 2),
            ("👩\u{200d}🚀", 2),
            ("👍🏽", 2),
            ("🇫🇷", 2),
            ("한", 2),
            ("का", 2),
        ] {
            let s = chars(&format!("a{letter}b"));
            let n = letter.chars().count();
            assert_eq!(after(&s, 1), 1 + n, "{letter:?}");
            assert_eq!(before(&s, 1 + n), 1, "{letter:?}");
            for i in 1..=n {
                assert_eq!(start_of(&s, i), 1, "{letter:?} at {i}");
            }
            let w = widths(&s);
            assert_eq!(w.iter().sum::<usize>(), wide + 2, "{letter:?} {w:?}");
            assert_eq!((w[0], w[n + 1]), (1, 1), "{letter:?}");
        }
        assert_eq!((after(&[], 0), before(&[], 0), start_of(&[], 3)), (0, 0, 0));
    }

    #[test]
    fn the_columns_are_the_ones_the_screen_uses() {
        // The screen takes a line letter by letter, each as wide as it says.
        let mut d = crate::dice::Dice::new(7);
        for _ in 0..20_000 {
            let s: String = (0..d.below(12))
                .map(|_| *d.pick(crate::dice::LETTERS))
                .collect();
            let columns = widths(&chars(&s));
            let mut i = 0;
            for g in s.graphemes(true) {
                let shown = if g.contains(char::is_control) {
                    0
                } else {
                    g.width()
                };
                let n = g.chars().count();
                assert_eq!(columns[i], shown, "{s:?} at {i}");
                assert!(columns[i + 1..i + n].iter().all(|w| *w == 0), "{s:?}");
                i += n;
            }
        }
    }

    #[test]
    fn a_letter_that_stands_alone_never_joins_another() {
        for c in (0..=0x10ffff).filter_map(char::from_u32) {
            if stands_alone(c) && c != '\n' {
                for before in ['a', '\r', 'क', '中', '👩'] {
                    let two = format!("{before}{c}");
                    assert_eq!(two.graphemes(true).count(), 2, "{two:?}");
                }
                let two = format!("{c}a");
                assert_eq!(two.graphemes(true).count(), 2, "{two:?}");
            }
        }
    }

    #[test]
    fn a_letter_of_very_many_codes_is_still_one() {
        let accents = chars(&format!("a{}", "\u{301}".repeat(64)));
        assert_eq!((after(&accents, 0), before(&accents, 65)), (65, 0));
        for letter in [
            format!("a{}", "\u{301}".repeat(200)),
            format!("👩{}", "\u{200d}👩".repeat(100)),
            format!("क{}", "\u{94d}क".repeat(100)),
            "❤\u{fe0f}".repeat(100),
            "कु".repeat(100),
        ] {
            let line = format!("b{letter}c");
            let s = chars(&line);
            let mut start = 0;
            for g in line.graphemes(true) {
                let end = start + g.chars().count();
                for at in start..end {
                    assert_eq!((start_of(&s, at), after(&s, at)), (start, end), "{line:?}");
                }
                assert_eq!(before(&s, end), start, "{line:?}");
                start = end;
            }
        }
    }

    #[test]
    fn a_row_of_flags_is_taken_two_halves_at_a_time() {
        let s: Vec<char> = "🇫🇷".repeat(100).chars().collect();
        for at in 0..s.len() {
            assert_eq!(start_of(&s, at), at / 2 * 2);
            assert_eq!(after(&s, at), at / 2 * 2 + 2);
        }
    }

    #[test]
    fn a_row_ends_after_a_space_or_between_unspaced_letters() {
        let breaks = |s: &str| -> Vec<usize> {
            let s = chars(s);
            (1..s.len()).filter(|i| may_break(&s, *i)).collect()
        };
        assert_eq!(breaks("one two"), [4]);
        assert_eq!(breaks("one-two"), [0usize; 0]);
        assert_eq!(breaks("中文中"), [1, 2]);
        assert_eq!(
            breaks("他说：“好。”"),
            [1, 3],
            "marks stay with their words"
        );
        assert_eq!(
            breaks("a \u{e33}b"),
            [0usize; 0],
            "the sign sits on the space"
        );
    }

    #[test]
    fn stepping_through_a_line_meets_every_letter_once() {
        let mut d = crate::dice::Dice::new(8);
        for _ in 0..20_000 {
            let s: Vec<char> = (0..d.below(20))
                .flat_map(|_| d.pick(crate::dice::LETTERS).chars())
                .collect();
            let mut stops = vec![0];
            while *stops.last().unwrap() < s.len() {
                let at = *stops.last().unwrap();
                stops.push(after(&s, at));
                assert!(stops.last().unwrap() > &at, "{s:?}");
            }
            let mut back = vec![s.len()];
            while *back.last().unwrap() > 0 {
                back.push(before(&s, *back.last().unwrap()));
            }
            back.reverse();
            assert_eq!(stops, back, "{s:?}");
        }
    }

    #[test]
    fn backspace_takes_a_typed_sign_back_and_a_whole_emoji() {
        let at = |s: &str| rubbed_out(&chars(s), s.chars().count());
        assert_eq!(at("cafe\u{301}"), 3);
        assert_eq!(at("a👩\u{200d}🚀"), 1);
        assert_eq!(at("कि"), 1, "only the vowel sign");
        assert_eq!(at("ที่"), 2, "only the tone mark");
        assert_eq!(at("中文"), 1);
        assert_eq!(at(""), 0);
    }

    #[test]
    fn marks_belong_to_the_word_they_sit_on() {
        let words = |s: &str| -> Vec<bool> {
            let s = chars(s);
            (0..s.len()).map(|i| in_word(&s, i)).collect()
        };
        assert!(words("cafe\u{301}s").iter().all(|w| *w));
        assert!(words("संस्कृत").iter().all(|w| *w));
        assert!(words("don’t").iter().all(|w| *w));
        assert!(!words("❤\u{fe0f}").iter().any(|w| *w), "not a word");
        assert_eq!(words("a\u{200b}b"), [true, false, true]);
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r2_rub_out_a_latin_letter() {
        assert_eq!(rubbed_out(&['\u{1ea1}', '\u{301}'], 2), 0);
    }
}
