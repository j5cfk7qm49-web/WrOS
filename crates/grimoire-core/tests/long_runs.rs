//! What the long runs of the random writer (`play_writer.rs`, rounds 150,000
//! and up) found on the page, each in its fewest steps. Every test here fails
//! until its fault is fixed.
#![cfg(test)]

use grimoire_core::clean::Block;
use grimoire_core::editor::Editor;

/// A page as it's set when WrOS is new: the signs are out of sight.
fn page(text: &str) -> Editor {
    let mut e = Editor::from_scene(text);
    e.clean = true;
    e
}

fn write(e: &mut Editor, words: &str) {
    for c in words.chars() {
        e.delete_selection();
        e.insert(c);
    }
}

fn go(e: &mut Editor, y: usize, k: usize) {
    let x = e.face(y).place(k);
    e.place(y, x);
}

/// Select from one line and letter to another, as the page counts them.
fn choose(e: &mut Editor, from: (usize, usize), to: (usize, usize)) {
    let place = |e: &Editor, (y, k): (usize, usize)| (y, e.face(y).place(k));
    let (from, to) = (place(e, from), place(e, to));
    e.select(from, to);
}

/// Each line as the page shows it: what it is, and its words.
fn shown(e: &Editor) -> Vec<(Block, String)> {
    let line = |y| {
        let face = e.face(y);
        (face.block, face.letters().into_iter().collect())
    };
    (0..e.lines.len()).map(line).collect()
}

/// The words of a line that are in italics (0) or in bold (1).
fn in_look(e: &Editor, y: usize, which: usize) -> String {
    let cells = e.face(y).cells;
    let some = cells.iter().filter(|cell| cell.look[which]);
    some.map(|cell| cell.c).collect()
}

/// The cursor goes in front of a few words in italics, and a word is typed
/// there. On the way the italics begin in the middle of a word, so their stars
/// show. With the space they could go, but they're words by then.
#[test]
fn a_word_typed_before_italics_leaves_them_italics() {
    for (text, which, words) in [
        ("She went aboard the *Mary Rose* again.", 0, "Mary Rose"),
        ("She went aboard the **Mary Rose** again.", 1, "Mary Rose"),
    ] {
        let mut e = page(text);
        go(&mut e, 0, 20);
        write(&mut e, "old ");
        assert_eq!(shown(&e)[0].1, "She went aboard the old Mary Rose again.");
        assert_eq!(in_look(&e, 0, which), words);
    }
}

/// A paragraph is set to the middle or to the right, and has a line break in
/// it. All the words before the break are taken away to write others.
#[test]
fn an_emptied_first_line_in_the_middle_shows_no_backslash() {
    for side in ["", "{.center} ", "{.right} "] {
        let mut e = page(&format!("{side}For Ada\\\nwho kept the lamp"));
        choose(&mut e, (0, 0), (0, 7));
        e.delete_selection();
        assert_eq!(shown(&e)[0].1, "", "{side}");
        e.toggle_wrap("**");
        write(&mut e, "For Nell");
        assert_eq!(in_look(&e, 0, 1), "For Nell", "{side}");
    }
}

/// Inside a paragraph is an item with nothing in it but its line break. The
/// line above it is emptied, so there is nothing to go on from any more.
#[test]
fn an_empty_item_shows_no_backslash_when_the_line_above_it_goes() {
    for (sign, block) in [
        ("• ", Block::Bullet),
        ("## ", Block::Heading(2)),
        ("> ", Block::Quote),
    ] {
        let mut e = page(&format!("Lamps\\\n{sign}oil\\\nand wicks"));
        choose(&mut e, (1, 0), (1, 3));
        e.delete_selection();
        assert_eq!(shown(&e)[1], (block, String::new()));
        choose(&mut e, (0, 0), (0, 5));
        e.delete_selection();
        assert_eq!(shown(&e)[1], (block, String::new()));
    }
}

/// A cut from a paragraph into the heading or item below, of which only signs
/// are left. What it was goes with the cut, as it does with words.
#[test]
fn a_cut_into_a_heading_of_signs_leaves_no_sign_of_it() {
    let cut = |below: &str, k| {
        let mut e = page(&format!("The lamp\n{below}"));
        choose(&mut e, (0, 8), (1, k));
        e.delete_selection();
        shown(&e).remove(0).1
    };
    assert_eq!(cut("# Part two", 4), "The lamp two");
    assert_eq!(cut("# Part ***", 4), "The lamp ***");
    assert_eq!(cut("• Part ***", 4), "The lamp ***");
}

/// A line has a word in italics, and ends with a quote or a bracket that was
/// just opened, right behind a word. Made bold as a whole it stays as it was.
#[test]
fn a_line_that_ends_in_an_open_quote_can_be_made_bold() {
    for text in ["*Ada* said: “", "*Ada* said—“", "*他*说：“"] {
        let mut e = page(text);
        let before = shown(&e);
        let all = e.face(0).cells.len();
        choose(&mut e, (0, 0), (0, all));
        e.toggle_wrap("**");
        assert!(made_bold(&before, &e), "{text}: {:?}", e.text());
    }
}

fn made_bold(before: &[(Block, String)], e: &Editor) -> bool {
    let bold = in_look(e, 0, 1);
    let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count();
    shown(e) == before && letters(&bold) == letters(&before[0].1)
}

#[test]
fn r14_bold_cannot_lose_the_italic_word() {
    let before = shown(&page("*Ice* fell"));
    assert!(!made_bold(&before, &page("**fell**")));
}

/// Words are chosen with the dash or colon in front of them, which stands right
/// behind another word or a footnote. The sign can't be bold there, so none of
/// it is. The words can.
#[test]
fn words_chosen_with_the_dash_before_them_can_be_made_bold() {
    for (text, from, to) in [
        ("He stopped—no, he ran", 10, 13),
        ("He ran.[^1]—no one saw\n\n[^1]: Ada", 8, 11),
        ("Ada:no", 3, 6),
    ] {
        let mut e = page(text);
        let before = shown(&e);
        choose(&mut e, (0, from), (0, to));
        e.toggle_wrap("**");
        assert_eq!(shown(&e), before);
        assert!(in_look(&e, 0, 1).ends_with("no"), "{:?}", e.text());
    }
}

/// Words are rubbed out back to the quote that was opened before them. A word
/// in bold, further up in the same italics, isn't bold any more.
#[test]
fn rubbing_out_back_to_a_quote_leaves_the_bold_before_it() {
    for text in ["*Ada **really** said “No*", "*Ada **really** said—“No*"] {
        let mut e = page(text);
        let all = e.face(0).cells.len();
        go(&mut e, 0, all);
        for left in ["“N", "“"] {
            e.backspace();
            assert!(shown(&e)[0].1.ends_with(left));
            assert_eq!(in_look(&e, 0, 1), "really", "{:?}", e.text());
        }
    }
}

/// Words are taken away from the middle of an item to the line below, and only
/// stars or dashes are left in front. The cursor should be where they were. It
/// stands two letters further on, and what's typed next lands there.
#[test]
fn a_cut_out_of_an_item_of_signs_leaves_the_cursor_there() {
    for signs in ["* *", "- -", "***"] {
        let mut e = page(&format!("• {signs} oil\nand wicks, and lamps"));
        choose(&mut e, (0, 4), (1, 9));
        e.delete_selection();
        write(&mut e, "lamps");
        let words = format!("{signs} lamps, and lamps");
        assert_eq!(shown(&e), [(Block::Bullet, words)]);
    }
}

/// The same word typed and rubbed out again, and one that Enter parts from the
/// italics behind it.
#[test]
fn italics_come_back_when_the_word_before_them_goes() {
    let mut e = page("aboard the *Mary Rose* again.");
    go(&mut e, 0, 11);
    write(&mut e, "old");
    for _ in 0..3 {
        e.backspace();
    }
    assert_eq!(shown(&e)[0].1, "aboard the Mary Rose again.");
    assert_eq!(in_look(&e, 0, 0), "Mary Rose");

    write(&mut e, "old");
    e.newline();
    assert_eq!(shown(&e)[0].1, "aboard the old");
    assert_eq!(shown(&e)[1].1, "Mary Rose again.");
    assert_eq!(in_look(&e, 1, 0), "Mary Rose");
}

/// Stars that were typed as signs are words, whatever goes on beside them.
#[test]
fn stars_typed_as_signs_stay_when_a_space_comes() {
    let mut e = page(r"aboard\*Mary Rose\* again.");
    go(&mut e, 0, 6);
    write(&mut e, " ");
    assert_eq!(shown(&e)[0].1, "aboard *Mary Rose* again.");
    assert_eq!(in_look(&e, 0, 0), "");
}

/// A line in bold begins with a dash. Backspace joins it to the line above, and
/// its words stay bold.
#[test]
fn a_bold_line_that_begins_with_a_dash_stays_bold_when_joined() {
    for (above, below) in [
        ("He ran", "**—no one** saw"),
        ("He *ran*", "**—no one** saw"),
    ] {
        let mut e = page(&format!("{above}\n{below}"));
        let bold = in_look(&e, 1, 1).replace('—', "");
        e.place(1, 0);
        e.backspace();
        assert_eq!(e.lines.len(), 1);
        let now = in_look(&e, 0, 1).replace('—', "");
        assert_eq!(now, bold, "{:?}", e.text());
    }
}

/// The words above come back, and the empty item goes on as it did.
#[test]
fn an_empty_item_goes_on_again_when_the_words_above_it_do() {
    let text = "Lamps\\\n• \\\nand wicks";
    let mut e = page(text);
    choose(&mut e, (0, 0), (0, 5));
    e.delete_selection();
    write(&mut e, "Oils");
    assert_eq!(e.lines.join("\n"), text.replace("Lamps", "Oils"));
}

/// A note of the writer's own stands between a footnote and the words. Bold is
/// for the words, and the key takes it off them again.
#[test]
fn words_chosen_with_a_note_before_them_can_be_made_bold_and_plain_again() {
    let text = "He ran.[^1]%%sure?%%no one saw\n\n[^1]: Ada";
    let mut e = page(text);
    let before = shown(&e);
    choose(&mut e, (0, 8), (0, 16));
    e.toggle_wrap("**");
    assert_eq!(shown(&e), before);
    assert!(in_look(&e, 0, 1).ends_with("no"), "{:?}", e.text());
    e.toggle_wrap("**");
    assert_eq!(shown(&e), before);
    assert_eq!(in_look(&e, 0, 1), "", "{:?}", e.text());
}

/// The stars of `*w2w1*` show when words come right behind them. What's copied
/// from between them is what's chosen.
#[test]
fn words_copied_between_stars_that_show_are_those_chosen() {
    let mut e = page("*w2w1*34 5");
    e.place(0, 7);
    write(&mut e, " ");
    e.place(0, 7);
    let all: String = shown(&e).remove(0).1;
    for from in 0..all.chars().count() {
        for to in from + 1..=all.chars().count() {
            choose(&mut e, (0, from), (0, to));
            let copied = e.selected_text().unwrap();
            let words = shown(&page(&copied)).remove(0).1;
            let want: String = all.chars().skip(from).take(to - from).collect();
            assert_eq!(words, want, "{from}..{to} {copied:?}");
        }
    }
}

/// A backslash is a word like any other, and Shift-Enter breaks the line after
/// it.
/// The stars of italics that were cut don't join those that show.
#[test]
fn stars_that_show_stay_when_the_italics_before_them_go() {
    let mut e = page("*She* ran ❤\u{fe0f}**3**5.");
    choose(&mut e, (0, 0), (0, 8));
    e.delete_selection();
    assert_eq!(shown(&e)[0].1, "❤\u{fe0f}**3**5.", "{:?}", e.text());
}

/// A word of a list that is a dot itself is copied, too.
#[test]
fn a_dot_that_is_a_word_is_copied_from_an_item() {
    for (k, want) in [(3, "• •"), (2, "• "), (4, "• •x")] {
        let mut e = page("• • \\•x y");
        choose(&mut e, (0, 0), (0, k));
        let copied = e.selected_text().unwrap();
        let mut other = page("");
        other.insert_str(&copied);
        let words: String = shown(&other).into_iter().map(|l| l.1).collect();
        assert_eq!(words, want, "{copied:?}");
    }
}

/// A number that is words keeps the line break behind it.
#[test]
fn a_number_in_a_paragraph_goes_on_when_it_gets_one_of_its_own() {
    let mut e = page("The year was\\\n1. \\\n");
    go(&mut e, 1, 0);
    e.newline();
    assert_eq!(e.text(), "The year was\\\n\n1\\. \\\n");
}

/// Ada copies two lines of a comment, parted with Shift-Enter, into another one.
#[test]
fn lines_copied_from_a_comment_go_into_another_as_they_were() {
    for (copied, was, x, want) in [
        (
            "%%She slept.%%\\\n%%He ran.%%",
            "%%Ask Bo.%%",
            2,
            "%%She slept.%%\\\n%%He ran.Ask Bo.%%",
        ),
        // Whole lines come before the one they're put in front of.
        (
            "%%She slept.%%\\\n",
            "> %%Ask Bo.%%",
            4,
            "%%She slept.%%\\\n> %%Ask Bo.%%",
        ),
    ] {
        let mut e = page(was);
        e.place(0, x);
        e.insert_str(copied);
        assert_eq!(e.text(), want, "{copied:?} into {was:?}");
    }
}

/// The end of the cut is in an item, and a comment goes on into it.
#[test]
fn a_cut_over_a_comment_that_goes_on_takes_only_what_was_chosen() {
    for sign in ["• ", "1. ", "> ", "{.center} • "] {
        let mut e = page(&format!("ab %%cd\n{sign}ef%% gh"));
        let end = sign.chars().count() + 1;
        e.select((0, 1), (1, end));
        e.delete_selection();
        assert_eq!(e.text(), "a%%f%% gh", "{sign}");
        // And where it's over before the end of the cut.
        let mut e = page(&format!("ab %%cd\n{sign}ef%% ghijkl"));
        e.select((0, 1), (1, end + 5));
        e.delete_selection();
        assert_eq!(e.text(), "ahijkl", "{sign}");
    }
}

/// What the cut leaves is nothing but signs for a moment, and the page shows
/// them all.
#[test]
fn words_typed_over_others_between_signs_stay_in_their_place() {
    for (text, from, to, want) in [
        ("## - word", (0, 2), (0, 6), "## - new"),
        ("## - word -", (0, 2), (0, 6), "## - new -"),
        ("## - one\ntwo", (0, 2), (1, 3), "## - new"),
        ("{.center} ## - word", (0, 2), (0, 6), "{.center} ## - new"),
        ("• — word", (0, 2), (0, 6), "• — new"),
    ] {
        let mut e = page(text);
        choose(&mut e, from, to);
        write(&mut e, "new");
        assert_eq!(e.text(), want);
        let mut e = page(text);
        choose(&mut e, from, to);
        e.delete_selection();
        e.insert_str("new");
        assert_eq!(e.text(), want);
    }
}

#[test]
fn a_line_breaks_after_a_backslash_of_its_own() {
    let mut e = page("");
    e.insert('\\');
    e.line_break();
    write(&mut e, "oil");
    let words: Vec<String> = shown(&e).into_iter().map(|line| line.1).collect();
    assert_eq!(words, ["\\", "oil"]);
    assert!(e.face(0).goes_on);
}

/// A cut from the empty line above takes all the words of an item that goes on.
#[test]
fn a_cut_that_empties_an_item_from_above_shows_no_backslash() {
    for sign in ["• ", "1. ", "# ", "> ", "{.center} "] {
        let mut e = page(&format!("\n{sign}oil\\\nand wicks"));
        choose(&mut e, (0, 0), (1, 3));
        e.delete_selection();
        assert_eq!(shown(&e)[0].1, "", "{sign}");
    }
}

/// A paragraph in bold or in italics has a private note in it, and two lines
/// are pasted into the note. Each line should have its stars, as when Enter
/// parts it there. The first is left with one end of them and the second with
/// the other: the stars show, and neither is in bold any more.
#[test]
fn lines_pasted_into_a_note_in_bold_stay_bold() {
    for (sign, which) in [("**", 1), ("*", 0)] {
        let text = format!("{sign}Ada left. %%ask Bo%% It rained.{sign}");
        let parted = |how: fn(&mut Editor)| {
            let mut e = page(&text);
            go(&mut e, 0, "Ada left. ask".len());
            how(&mut e);
            e
        };
        let e = parted(Editor::newline);
        assert_eq!(shown(&e)[0].1, "Ada left. ask");
        assert!(in_look(&e, 1, which).ends_with("It rained."));

        let e = parted(|e| e.replace_selection_with(" Nell\nor Cy"));
        let lines: Vec<_> = shown(&e).into_iter().map(|line| line.1).collect();
        assert_eq!(lines, ["Ada left. ask Nell", "or Cy Bo It rained."]);
        assert!(in_look(&e, 0, which).starts_with("Ada left."));
        assert!(in_look(&e, 1, which).ends_with("It rained."));
    }
}

/// A paragraph is in bold and begins with a dot that is a word of it, `• oil`,
/// as in a file from another program. Backspace joins the next one, in bold
/// too. That makes an item of a list of it. The same with italics, and with
/// Delete at the end of the first.
#[test]
fn a_bold_line_that_begins_with_a_dot_is_no_item_when_joined() {
    for sign in ["**", "*"] {
        for back in [true, false] {
            let mut e = page(&format!("{sign}• oil{sign}\n {sign}and wick{sign}"));
            assert_eq!(shown(&e)[0], (Block::Text, "• oil".to_string()));
            if back {
                go(&mut e, 1, 0);
                e.backspace();
            } else {
                go(&mut e, 0, "• oil".chars().count());
                e.delete();
            }
            let want = [(Block::Text, "• oil and wick".to_string())];
            assert_eq!(shown(&e), want, "{:?}", e.lines);
        }
    }
}
