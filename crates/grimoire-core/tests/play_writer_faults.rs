//! What the random writer found on the page (`play_writer.rs`), each in its
//! fewest steps. Every test here fails until its fault is fixed. Then the
//! detour round it in `writer/page.rs` can go: look for the test's name.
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

/// Select from one line and letter to another, as the page counts them.
fn choose(e: &mut Editor, from: (usize, usize), to: (usize, usize)) {
    let place = |e: &Editor, (y, k): (usize, usize)| (y, e.face(y).place(k));
    let (from, to) = (place(e, from), place(e, to));
    e.select(from, to);
}

fn go(e: &mut Editor, y: usize, k: usize) {
    let x = e.face(y).place(k);
    e.place(y, x);
}

/// Each line as the page shows it: what it is, and its words.
fn shown(e: &Editor) -> Vec<(Block, String)> {
    let line = |y| {
        let face = e.face(y);
        (face.block, face.letters().into_iter().collect())
    };
    (0..e.lines.len()).map(line).collect()
}

fn text(words: &str) -> (Block, String) {
    (Block::Text, words.into())
}

#[test]
fn replacing_a_newline_keeps_the_two_sides_in_their_own_style() {
    let original = "**一今侐**\n***4*. 3. don’t4**";
    let mut e = page(original);
    choose(&mut e, (0, 3), (1, 0));
    e.replace_selection_with("\n");
    assert_eq!(e.text(), original);
}

/// The letters and numbers of the page, each with its italics and bold.
fn looks(e: &Editor) -> Vec<(char, [bool; 2])> {
    (0..e.lines.len())
        .flat_map(|y| e.face(y).cells)
        .filter(|cell| cell.c.is_alphanumeric())
        .map(|cell| (cell.c, cell.look))
        .collect()
}

/// No line can say bold right beside bold italics, so the two sides must not
/// become one line on the way to being parted again.
#[test]
fn whatever_replaces_a_selection_leaves_both_sides_in_their_own_style() {
    type Way = (&'static str, usize, fn(&mut Editor));
    let ways: [Way; 5] = [
        ("a pasted line break", 0, |e| e.replace_selection_with("\n")),
        ("Enter", 0, |e| write(e, "\n")),
        ("Shift-Enter", 0, |e| {
            e.delete_selection();
            e.line_break();
        }),
        ("a space", 0, |e| write(e, " ")),
        ("pasted words", 3, |e| e.replace_selection_with(" and ")),
    ];
    for (original, from, to) in [
        ("**一今侐**\n***4*. 3. don’t4**", (0, 3), (1, 0)),
        ("**一今侐**, ***4*. 3. don’t4**", (0, 3), (0, 5)),
    ] {
        for (way, added, replace) in ways {
            let mut e = page(original);
            let before = looks(&e);
            choose(&mut e, from, to);
            replace(&mut e);
            let mut after = looks(&e);
            after.drain(3..3 + added);
            assert_eq!(after, before, "{way}: {:?}", e.text());
        }
    }
}

/// The marks of a pasted word stand right beside those of the page, and must
/// not pair up with them.
#[test]
fn a_pasted_word_keeps_its_style_beside_words_that_have_one() {
    const PLAIN: [bool; 2] = [false, false];
    const ITALIC: [bool; 2] = [true, false];
    const BOLD: [bool; 2] = [false, true];
    let table = [
        ("{.center} *1. é1à*", 0, "*1. w2*", [ITALIC, ITALIC]),
        ("*rain*", 0, "*w2*", [ITALIC, ITALIC]),
        ("**rain**", 0, "*w2* ", [ITALIC, BOLD]),
        ("**rain**", 4, " *w2*", [ITALIC, BOLD]),
        ("**rain fell**", 5, "*w2* ", [ITALIC, BOLD]),
        ("*rain fell*", 5, "**w2** ", [BOLD, ITALIC]),
        ("rain fell", 5, "**w2** ", [BOLD, PLAIN]),
    ];
    for (original, at, put, [new, old]) in table {
        let mut e = page(original);
        go(&mut e, 0, at);
        e.insert_str(put);
        check_paste(&e, original, at, put, new, old);
        assert!(e.undo());
        assert_eq!(e.text(), original);
    }
}

/// The same for the first and the last of several pasted lines.
#[test]
fn pasted_lines_keep_their_style_beside_words_that_have_one() {
    for (original, put, words) in [
        ("*rain*", "*w1*\n*w2*", ["raw1", "w2in"]),
        ("**rain**", "**w1**\n**w2**", ["raw1", "w2in"]),
        ("*rain*\\\nfell", "*w1*\n*w2*", ["raw1", "w2in"]),
    ] {
        let mut e = page(original);
        let look = e.face(0).cells[0].look;
        go(&mut e, 0, 2);
        e.insert_str(put);
        for (y, words) in words.into_iter().enumerate() {
            assert_eq!(shown(&e)[y], text(words), "{put:?} in {original:?}");
            assert!(e.face(y).cells.iter().all(|cell| cell.look == look));
        }
        assert_eq!(e.face(1).goes_on, original.contains('\\'), "{original:?}");
        write(&mut e, "x");
        assert_eq!(
            shown(&e)[1],
            text("w2xin"),
            "the cursor is behind the paste"
        );
    }
}

/// What was cut can leave the cursor inside the mark that ends the italics,
/// and the sign for the next line stands behind that mark.
#[test]
fn a_paragraph_goes_on_after_lines_pasted_at_the_end_of_italics() {
    let original = "*rain* fell\\\nall night";
    let mut e = page(original);
    choose(&mut e, (0, 2), (0, 11));
    e.replace_selection_with("in\nsnow");
    let lines = [text("rain"), text("snow"), text("all night")];
    assert_eq!(shown(&e), lines, "{:?}", e.text());
    assert!(e.face(1).goes_on, "{:?}", e.text());

    let mut e = page("*rain*\\\nall night");
    e.place(0, 5);
    e.insert_str(" and\nsnow");
    assert!(e.face(1).goes_on, "{:?}", e.text());
}

/// The writer never sees the line that's there for a moment when something
/// takes the place of a selection, so nothing may come of it.
#[test]
fn what_replaces_a_selection_joins_the_words_that_are_left() {
    // The first paragraph is gone with its first letter, and its form too.
    for sign in ["### ", "> ", "• ", "1. "] {
        for put in ["one ", "x", "2 \\• w"] {
            let mut e = page(&format!("{sign}Two\n*three*"));
            choose(&mut e, (0, 0), (1, 0));
            e.replace_selection_with(put);
            let words = put.replace('\\', "") + "three";
            assert_eq!(shown(&e), [text(&words)], "{sign}");
        }
    }
    // What is left can begin like a heading or an item.
    for left in ["• two", "# two", "> two"] {
        let original = format!("5. {left}");
        let mut e = page(&original);
        choose(&mut e, (0, 0), (0, 3));
        e.replace_selection_with("one ");
        assert_eq!(shown(&e), [text(&format!("one {left}"))]);
        let mut e = page(&original);
        choose(&mut e, (0, 0), (0, 3));
        write(&mut e, "x");
        assert_eq!(shown(&e), [text(&format!("x{left}"))]);
        let mut e = page(&original);
        choose(&mut e, (0, 0), (0, 3));
        e.replace_selection_with("one\nand ");
        assert_eq!(shown(&e), [text("one"), text(&format!("and {left}"))]);
    }
    let mut e = page("**1 four** two3 x");
    let before = looks(&e);
    choose(&mut e, (0, 1), (0, 10));
    e.replace_selection_with("**5 six**");
    let mut after = looks(&e);
    assert!(after.drain(1..5).all(|(_, look)| look == [false, true]));
    assert_eq!(
        after,
        [&before[..1], &before[8..]].concat(),
        "{:?}",
        e.text()
    );
}

/// Of two paragraphs, the one with words left says what the line is.
#[test]
fn what_replaces_a_paragraph_and_a_break_takes_the_form_of_what_is_left() {
    for (sign, block) in [
        ("## ", Block::Heading(2)),
        ("> ", Block::Quote),
        ("• ", Block::Bullet),
        ("1. ", Block::Number(1)),
    ] {
        for first in ["", "• Two"] {
            for put in ["one ", "2 \\• w"] {
                let mut e = page(&format!("{first}\n{sign}*three*"));
                choose(&mut e, (0, 0), (1, 0));
                e.replace_selection_with(put);
                let words = put.replace('\\', "") + "three";
                assert_eq!(shown(&e), [(block, words)], "{:?}", e.text());
            }
        }
    }
}

/// Words that stood in the middle of a line stay words at its start.
#[test]
fn no_words_become_a_sign_when_those_before_them_go() {
    for left in ["• two", "# two", "> two", "1. two"] {
        let mut e = page(&format!("one {left}"));
        choose(&mut e, (0, 0), (0, 4));
        e.replace_selection_with("\n");
        assert_eq!(shown(&e), [text(""), text(left)], "{:?}", e.text());
        assert!(e.undo());
        choose(&mut e, (0, 0), (0, 4));
        e.delete_selection();
        assert_eq!(shown(&e), [text(left)], "{:?}", e.text());
    }
}

/// Nor when the last letter before them goes, or a whole line comes between.
#[test]
fn no_words_become_a_sign_behind_a_letter_or_a_pasted_line() {
    for left in ["• two", "• **two**", "# two", "> two", "1. two"] {
        let words = text(&left.replace('*', ""));
        for back in [false, true] {
            let mut e = page(&format!("x{left}"));
            go(&mut e, 0, usize::from(back));
            if back {
                e.backspace()
            } else {
                e.delete()
            };
            assert_eq!(
                shown(&e),
                std::slice::from_ref(&words),
                "{left} {back}: {:?}",
                e.text()
            );
            e.insert('y');
            assert_eq!(shown(&e)[0].1, format!("y{}", words.1), "{:?}", e.text());
        }
        let mut e = page(&format!("x{left}"));
        go(&mut e, 0, 1);
        e.insert_str("one\n");
        assert_eq!(
            shown(&e),
            [text("xone"), words.clone()],
            "{left}: {:?}",
            e.text()
        );
        e.insert('y');
        assert_eq!(shown(&e)[1].1, format!("y{}", words.1), "{:?}", e.text());
    }
}

/// Nor when they get a line of their own.
#[test]
fn no_words_become_a_sign_when_a_line_begins_before_them() {
    for left in [
        "• two",
        "• **two**",
        "**• two**",
        "# two",
        "> two",
        "1. two",
    ] {
        for soft in [false, true] {
            let mut e = page(&format!("one {left}"));
            go(&mut e, 0, 4);
            if soft {
                e.line_break()
            } else {
                e.newline()
            };
            let words = left.replace('*', "");
            assert_eq!(shown(&e)[1], text(&words), "{left} {soft}: {:?}", e.text());
            let mut e = page(&format!("one {left}"));
            choose(&mut e, (0, 0), (0, 4));
            e.delete_selection();
            let was = shown(&e);
            go(&mut e, 0, 0);
            if soft {
                e.line_break()
            } else {
                e.newline()
            };
            assert_eq!(
                shown(&e),
                [text(""), was[0].clone()],
                "{left} {soft}: {:?}",
                e.text()
            );
        }
    }
}

/// The first line of an address or a verse is written anew.
#[test]
fn a_line_break_stays_when_all_the_words_before_it_are_replaced() {
    for word in ["one", "*one*"] {
        for put in ["x", "three", "**three**", "three\nfour"] {
            let mut e = page(&format!("{word}\\\ntwo"));
            choose(&mut e, (0, 0), (0, 3));
            e.replace_selection_with(put);
            let last = e.lines.len() - 2;
            assert!(e.face(last).goes_on, "{put} for {word}: {:?}", e.text());
            assert_eq!(shown(&e)[last + 1], text("two"));
        }
        // Enter parts the lines, and so does nothing in their place.
        let mut e = page(&format!("{word}\\\ntwo"));
        choose(&mut e, (0, 0), (0, 3));
        write(&mut e, "\n");
        assert_eq!(shown(&e), [text(""), text(""), text("two")]);
    }
}

/// The break of an empty line has nothing to go on from when the line above
/// goes, and must not turn up as a backslash.
#[test]
fn no_backslash_turns_up_when_the_first_line_of_a_paragraph_goes() {
    type Way = (&'static str, fn(&mut Editor));
    let ways: [Way; 3] = [
        ("deleted", |e| {
            choose(e, (0, 0), (0, 1));
            e.delete_selection();
        }),
        ("rubbed out", |e| {
            go(e, 0, 1);
            e.backspace();
        }),
        ("parted", |e| {
            go(e, 0, 1);
            write(e, "\n");
        }),
    ];
    for (way, change) in ways {
        for word in ["x", "*x*"] {
            let mut e = page(&format!("{word}\\\n\\\n\\\ntwo"));
            change(&mut e);
            let words: String = shown(&e).into_iter().map(|line| line.1).collect();
            assert!(!words.contains('\\'), "{way} {word}: {:?}", e.text());
            assert!(e.undo());
            assert_eq!(e.text(), format!("{word}\\\n\\\n\\\ntwo"));
        }
    }
}

#[test]
fn no_backslash_turns_up_under_a_heading_or_a_break_pasted_in_a_paragraph() {
    for put in ["# Three\n", "* * *\n", "* * *\n\n"] {
        let mut e = page("one\\\n\\\n\\\ntwo");
        go(&mut e, 1, 0);
        e.insert_str(put);
        let words: String = shown(&e).into_iter().map(|line| line.1).collect();
        assert!(!words.contains('\\'), "{put:?}: {:?}", e.text());
    }
}

/// An empty line that belongs to the paragraph above stands before an item.
#[test]
fn an_item_stays_one_when_the_line_break_before_it_is_written_again() {
    for above in ["one\\\n", "1. one\\\n"] {
        let n = if above.starts_with("1.") { 2 } else { 1 };
        let original = format!("{above}\n{n}. two");
        type Way = fn(&mut Editor);
        let ways: [Way; 2] = [|e| e.replace_selection_with("\n"), |e| write(e, "\n")];
        for way in ways {
            let mut e = page(&original);
            choose(&mut e, (1, 0), (2, 0));
            way(&mut e);
            let item = (Block::Number(n), "two".to_string());
            assert_eq!(shown(&e)[1..], [text(""), item], "{:?}", e.text());
            assert_eq!((e.cy, e.face(2).slot(e.cx)), (2, 0));
        }
    }
}

/// The empty lines of an address stay in it when its first line is replaced.
#[test]
fn empty_lines_stay_in_the_paragraph_when_its_first_words_are_replaced() {
    type Way = fn(&mut Editor);
    let ways: [Way; 3] = [
        |e| e.replace_selection_with("x"),
        |e| e.replace_selection_with("three\nx"),
        |e| write(e, "x"),
    ];
    for way in ways {
        let mut e = page("one\\\n\\\n\\\ntwo");
        choose(&mut e, (0, 0), (0, 3));
        way(&mut e);
        assert!(e.text().ends_with("x\\\n\\\n\\\ntwo"), "{:?}", e.text());
    }
}

/// One line or several, over the first line of an address.
#[test]
fn a_dash_pasted_in_place_of_a_first_line_makes_an_item() {
    for put in ["- x", "one\n- x"] {
        let mut e = page("two\\\nthree");
        choose(&mut e, (0, 0), (0, 3));
        e.replace_selection_with(put);
        let y = e.lines.len() - 2;
        assert_eq!(shown(&e)[y], (Block::Bullet, "x".into()), "{put:?}");
        assert!(e.face(y).goes_on);
    }
    // At the end of a line, only its break is behind what's pasted.
    let mut e = page("two\\\nthree");
    go(&mut e, 0, 3);
    e.insert_str("\n- x");
    let lines = [text("two"), (Block::Bullet, "x".into()), text("three")];
    assert_eq!(shown(&e), lines, "{:?}", e.text());
    assert!(e.face(1).goes_on);
}

#[test]
fn a_sign_that_is_words_stays_words_when_something_is_pasted_behind_it() {
    for sign in ["#", ">", "•"] {
        for rest in [" two", " **two**", "**two**"] {
            for put in [" one", " one\nthree", " *one*\nthree"] {
                let mut e = page(&format!("\\{sign}{rest}"));
                go(&mut e, 0, 1);
                e.insert_str(put);
                let line = shown(&e).swap_remove(0);
                assert_eq!(line.0, Block::Text, "{put:?}: {:?}", e.text());
                assert!(
                    line.1.starts_with(&format!("{sign} one")),
                    "{rest:?} {put:?} {line:?} {:?}",
                    e.text()
                );
            }
        }
    }
}

/// Alone, what is left of the line could be a scene break.
#[test]
fn a_sign_that_is_words_stays_words_when_something_is_pasted_before_it() {
    for original in ["*two* \\#", "*two* \\* \\*", "two \\#"] {
        for put in ["one", "*one*", "three\none", "three\n*one*"] {
            let mut e = page(original);
            let words = shown(&e).swap_remove(0).1.split_off(3);
            go(&mut e, 0, 3);
            e.insert_str(put);
            let line = shown(&e).pop().unwrap();
            assert!(
                line.1.ends_with(&format!("one{words}")),
                "{put:?} {line:?} {:?}",
                e.text()
            );
        }
    }
}

/// A line of nothing but signs shows all of them, so what keeps them words
/// would show too.
#[test]
fn signs_pasted_behind_signs_bring_no_backslash() {
    for put in ["* * *", "* * *\n", "\ntwo"] {
        let mut e = page("## \\• ");
        let before = shown(&e).swap_remove(0).1;
        go(&mut e, 0, before.chars().count());
        e.insert_str(put);
        let after = shown(&e).swap_remove(0).1;
        assert!(after.starts_with(&before), "{put:?}: {before:?} {after:?}");
    }
}

/// Two lines become one, and the second goes on with what looks like a sign.
#[test]
fn no_sign_is_lost_from_the_middle_of_a_line_when_two_are_joined() {
    for left in ["• four", "# four", "> four"] {
        let mut e = page(&format!("one two\nthree {left}"));
        choose(&mut e, (0, 4), (1, 6));
        e.delete_selection();
        assert_eq!(shown(&e), [text(&format!("one {left}"))]);
    }
}

#[test]
fn an_emptied_line_keeps_its_place_in_the_paragraph() {
    for word in ["x", "*x*", "**x**"] {
        let mut e = page(&format!("one\\\n{word}\\\ntwo"));
        go(&mut e, 1, 1);
        e.backspace();
        assert_eq!(shown(&e), [text("one"), text(""), text("two")], "{word}");
        assert!(e.face(1).goes_on, "{word}: {:?}", e.text());
    }
}

/// `• # • ` could be a scene break, and with a word behind it it's none.
#[test]
fn a_bold_word_after_nothing_but_signs_is_bold() {
    let mut e = page("• # • ");
    go(&mut e, 0, 6);
    e.toggle_wrap("**");
    write(&mut e, "x");
    assert_eq!(shown(&e), [text("• # • x")]);
    assert_eq!(looks(&e), [('x', [false, true])], "{:?}", e.text());
}

/// A scene break stands alone, also where a paragraph went on.
#[test]
fn a_scene_break_pasted_inside_a_paragraph_is_one() {
    use grimoire_core::prose::is_scene_break;
    for (original, at, put) in [
        ("one\\\ntwo", (0, 3), "\n* * *"),
        ("one\\\n\\\ntwo", (1, 0), "* * *"),
    ] {
        let mut e = page(original);
        go(&mut e, at.0, at.1);
        e.insert_str(put);
        assert!(is_scene_break(&e.lines[1]), "{:?}", e.text());
        assert_eq!(shown(&e)[2], text("two"));
    }
}

/// Copied alone, a line break is a backslash. Pasted where there is nothing
/// to go on, it must not wait there to change the line that's typed.
#[test]
fn a_backslash_pasted_on_an_empty_line_stays_one() {
    let mut e = page("\n1. two");
    go(&mut e, 0, 0);
    e.insert_str("\\\n");
    go(&mut e, 0, 0);
    write(&mut e, "one");
    assert!(!e.face(0).goes_on, "{:?}", e.text());
    let lines = [text("one\\"), text(""), (Block::Number(1), "two".into())];
    assert_eq!(shown(&e), lines);
    // Behind words it's the line break that was copied.
    let mut e = page("one");
    go(&mut e, 0, 3);
    e.insert_str("\\\ntwo");
    assert!(e.face(0).goes_on);
}

/// A heading of one dash alone would be a scene break, sign and all.
#[test]
fn a_sign_copied_from_a_heading_comes_without_the_headings_own() {
    for (original, to, copied) in [("### - Rain", 1, "-"), ("# *** Rain", 3, "***")] {
        let mut e = page(original);
        choose(&mut e, (0, 0), (0, to));
        assert_eq!(e.selected_text().as_deref(), Some(copied), "{original}");
    }
}

/// An empty line between lines of one paragraph looks like any empty line, so
/// a line pasted there becomes what it would become on any other.
#[test]
fn a_line_pasted_on_an_empty_line_inside_a_paragraph_keeps_its_sign() {
    for (put, block) in [
        ("### The tower", Block::Heading(3)),
        ("> The tower", Block::Quote),
        ("• The tower", Block::Bullet),
        ("- The tower", Block::Bullet),
    ] {
        let mut e = page("The lamp\\\n\\\nwent out.");
        go(&mut e, 1, 0);
        e.insert_str(put);
        assert_eq!(
            shown(&e),
            [
                text("The lamp"),
                (block, "The tower".into()),
                text("went out.")
            ],
            "{put}"
        );
        assert!(e.face(1).goes_on, "{put}: the paragraph goes on");
        assert!(e.undo());
        assert_eq!(e.text(), "The lamp\\\n\\\nwent out.", "{put}");
    }
}

/// Plain words have no sign to keep, and a number never starts a list there.
#[test]
fn words_pasted_on_an_empty_line_inside_a_paragraph_stay_words() {
    for put in ["The tower", "1. The tower"] {
        let mut e = page("The lamp\\\n\\\nwent out.");
        go(&mut e, 1, 0);
        e.insert_str(put);
        assert_eq!(
            shown(&e),
            [text("The lamp"), text(put), text("went out.")],
            "{put}"
        );
        assert!(e.face(1).goes_on, "{put}: the paragraph goes on");
    }
}

#[test]
fn a_note_does_not_break_a_styled_replacement_on_the_same_line() {
    use grimoire_core::search::Opts;
    for original in [
        "*Kestrel* sailed. %%Kestrel sailed%%",
        "%%Kestrel sailed%% *Kestrel* sailed.",
    ] {
        let mut e = page(original);
        assert_eq!(
            e.replace_matches("Kestrel sailed", "tern flew", Opts::default()),
            2
        );
        assert_eq!(
            e.text(),
            original
                .replace("*Kestrel* sailed", "*tern flew*")
                .replace("Kestrel sailed", "tern flew")
        );
        assert!(e.undo());
        assert_eq!(e.text(), original);
    }
}

#[test]
fn replacing_visible_words_keeps_the_marks_outside_the_match() {
    use grimoire_core::search::Opts;

    let mut e = page("The *Kestrel* sailed at dawn. **O**nce more. ❤️Kestrel.");
    for (find, replace) in [
        ("Kestrel sailed", "tern flew"),
        ("Once", "Now"),
        ("Kestrel", "Tern"),
    ] {
        assert_eq!(
            e.replace_matches(find, replace, Opts::default()),
            1,
            "{find}"
        );
    }
    assert_eq!(
        shown(&e),
        [text("The tern flew at dawn. Now more. ❤️Tern.")]
    );
    assert!(e.undo());
    assert_eq!(
        shown(&e),
        [text("The tern flew at dawn. Now more. ❤️Kestrel.")]
    );
}

fn heading(words: &str) -> (Block, String) {
    (Block::Heading(1), words.into())
}

/// A paragraph begins with a year. The writer selects from the paragraph above
/// to the middle of the year and cuts. What's left of the line begins with
/// `1. `, that's taken for the sign of a list, and three letters are gone.
#[test]
fn a_cut_that_ends_inside_a_number_keeps_the_rest_of_it() {
    let mut e = page("It rained.\n1851. The lamp went out.");
    choose(&mut e, (0, 2), (1, 3));
    e.delete_selection();
    assert_eq!(shown(&e), [text("It1. The lamp went out.")]);
}

/// Words that begin with typed signs, and then only the signs are left. They
/// are a scene break now, and the page showed a backslash nobody had typed. The
/// next Backspace made it stay.
#[test]
fn r8_signs_that_are_left_alone_show_no_backslash() {
    for (typed, left) in [("# # w1", "#  "), ("* * * w1", "* *  ")] {
        let mut e = page("");
        write(&mut e, &typed[..2]);
        e.replace_selection_with(&typed[2..]);
        let words = typed.chars().count();
        go(&mut e, 0, words);
        e.backspace();
        e.backspace();
        let alone = &typed[..words - 2];
        assert_eq!(shown(&e), [text(alone)], "{:?}", e.lines);
        go(&mut e, 0, words - 3);
        e.backspace();
        assert_eq!(shown(&e), [text(left)], "{:?}", e.lines);
    }
}

/// *Edit › Format › Large heading* on an empty line, and then the title. The
/// page shows `# The storm`, and that's what every export prints.
#[test]
fn a_heading_is_made_before_its_words() {
    let mut e = page("");
    e.set_paragraph(None, Some(Block::Heading(1)));
    write(&mut e, "The storm");
    assert_eq!(shown(&e), [heading("The storm")]);
}

/// Select the words of a heading and type others, or take them out one by one
/// first. The signs show, the new words stand before them, and it's no heading.
#[test]
fn a_heading_can_be_written_again() {
    let mut e = page("# Storm");
    choose(&mut e, (0, 0), (0, 5));
    write(&mut e, "Rain");
    assert_eq!(shown(&e), [heading("Rain")]);

    let mut e = page("# Storm");
    go(&mut e, 0, 5);
    for _ in 0..5 {
        e.backspace();
    }
    write(&mut e, "Rain");
    assert_eq!(shown(&e), [heading("Rain")]);
}

/// Select from a paragraph to the end of the heading below it, and delete.
/// `# ` is left standing in the paragraph.
#[test]
fn what_is_cut_leaves_no_signs_behind() {
    let mut e = page("It rained.\n# Storm\nIt stopped.");
    choose(&mut e, (0, 2), (1, 5));
    e.delete_selection();
    assert_eq!(shown(&e), [text("It"), text("It stopped.")]);
}

/// Copy the first word of a heading, an item or a quotation, and paste it in
/// the middle of a sentence. Its sign comes along and stands there as words.
#[test]
fn a_word_from_a_heading_is_pasted_as_a_word() {
    for line in ["# Storm warning", "1. Storm warning", "> Storm warning"] {
        let mut e = page(&format!("{line}\nThe  came."));
        choose(&mut e, (0, 0), (0, 5));
        let clip = e.selected_text().unwrap();
        go(&mut e, 1, 4);
        e.insert_str(&clip);
        assert_eq!(shown(&e)[1], text("The Storm came."), "{line}");
        e.scene_end();
        e.newline();
        e.insert_str(&clip);
        assert_eq!(shown(&e)[2], text("Storm"), "{line}");
    }
}

/// Paste text with a paragraph sign into its own line. The desk test covers
/// cutting those paragraphs from a scene as well.
#[test]
fn a_heading_that_is_pasted_alone_is_one() {
    for (clip, kind) in [("# Storm", Block::Heading(1)), ("> Storm", Block::Quote)] {
        let mut e = page("It rained.\n");
        go(&mut e, 1, 0);
        e.insert_str(clip);
        assert_eq!(shown(&e)[1], (kind, "Storm".into()));
    }
}

#[test]
fn typing_paragraph_signs_and_pasting_beside_words_keeps_them_literal() {
    for raw in ["# Storm", "- milk", "1. First", "> words"] {
        let mut e = page("");
        write(&mut e, raw);
        assert_eq!(shown(&e), [text(raw)]);

        for (at, want) in [(0, format!("{raw}Rain")), (4, format!("Rain{raw}"))] {
            let mut e = page("Rain");
            go(&mut e, 0, at);
            e.insert_str(raw);
            assert_eq!(shown(&e), [text(&want)]);
        }
    }
}

/// `Ctrl-Shift-↓` selects a paragraph up to the first letter of the next one.
/// If that's a heading or an item, its sign is copied too, and the paragraph
/// that stands after the place it's pasted at gets it.
#[test]
fn what_is_copied_stops_before_the_next_heading() {
    for sign in ["# ", "1. ", "> ", "{.center} "] {
        let mut e = page(&format!("It rained.\n{sign}Storm\nIt stopped."));
        e.extend_from_here();
        e.paragraph_down();
        let clip = e.selected_text().unwrap();
        go(&mut e, 2, 0);
        e.insert_str(&clip);
        assert_eq!(shown(&e)[2..], [text("It rained."), text("It stopped.")]);
    }
}

/// `Enter` after an item makes the next one. With an empty line under it,
/// `Backspace` on that line, or `Delete` on the item, makes it the word `2. `.
#[test]
fn an_empty_item_stays_one() {
    let mut e = page("1. one\n2. \n");
    go(&mut e, 2, 0);
    e.backspace();
    assert_eq!(shown(&e)[1], (Block::Number(2), String::new()));

    let mut e = page("1. one\n2. \n");
    go(&mut e, 1, 0);
    e.delete();
    assert_eq!(shown(&e)[1], (Block::Number(2), String::new()));
}

/// `Shift-Enter` at the end of a scene break shows a backslash after it.
#[test]
fn a_scene_break_shows_no_backslash() {
    let mut e = page("***");
    go(&mut e, 0, 3);
    e.line_break();
    assert!(!shown(&e)[0].1.contains('\\'), "{:?}", shown(&e));
}

/// A list counts 1, 2, 3. "02." is a word of the writer's, like a date, and the
/// page would show "2." for it.
#[test]
fn a_number_with_a_nought_before_it_is_no_item() {
    let e = page("1. One\n02. May\n2. Two\n03. June");
    let item = |n, words: &str| (Block::Number(n), words.to_string());
    let all = [
        item(1, "One"),
        text("02. May"),
        item(2, "Two"),
        text("03. June"),
    ];
    assert_eq!(shown(&e), all);
}

/// The dot and the bar are drawn in the empty columns before the words. A line
/// that goes on after `Shift-Enter` had none, so its sign wasn't seen at all.
#[test]
fn a_sign_after_a_line_break_has_room_on_the_page() {
    for above in ["One", "# One", "• One", "1. One"] {
        for (sign, block) in [("• ", Block::Bullet), ("> ", Block::Quote)] {
            let e = page(&format!("{above}\\\n{sign}two words"));
            let rows = e.layout(40);
            let row = rows.iter().find(|r| r.line == 1).unwrap();
            assert_eq!(e.face(1).block, block);
            assert!(row.pad >= 2, "{above:?}, {sign:?}: {}", row.pad);
        }
    }
    // A line without a sign begins where the one above it does.
    let rows = page("One\\\ntwo words").layout(40);
    assert_eq!(rows[1].pad, 0);
}

/// Two lines are joined, and what they make looks like an item, so its number
/// is protected with a backslash. The cursor is left between the backslash and
/// the dot. `Enter` there makes a line break in the paragraph, not a paragraph.
#[test]
fn enter_after_a_protected_number_parts_the_paragraph() {
    let mut e = page("1\n. one");
    go(&mut e, 1, 0);
    e.backspace();
    assert_eq!(shown(&e), [text("1. one")]);
    e.newline();
    assert_eq!(shown(&e), [text("1"), text(". one")]);
    assert_eq!(e.text(), "1\n. one");
}

/// A backslash that's typed isn't on the page. It goes to the end of the line,
/// where it says that the paragraph goes on, so the next one is joined to it.
#[test]
fn a_backslash_that_is_typed_stays() {
    let mut e = page("\nThe lamp went out.");
    write(&mut e, "either\\or");
    let one = shown(&e);
    assert!(!e.face(0).goes_on, "{:?}", e.text());
    assert_eq!(one[0], text("either\\or"));
}

#[test]
fn part_and_chapter_titles_keep_the_typed_words_when_made_and_renamed() {
    use grimoire_core::project::{self, Project};
    use std::fs;
    use std::path::Path;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manuscript = root.join("manuscript");
    fs::create_dir(&manuscript).unwrap();
    let check = |path: &Path, title| {
        let p = Project::load(root).unwrap();
        let node = p.nodes.iter().find(|n| n.path == path).unwrap();
        assert_eq!(node.title, title);
    };
    let names = ["Rain.", "Who?", "Twenty-Seven", "A/B", "🌧️"];
    for (title, next) in names.into_iter().zip(names.into_iter().cycle().skip(1)) {
        let part = project::create(&manuscript, title, true).unwrap();
        assert_eq!(part.parent(), Some(manuscript.as_path()));
        let chapter = project::create(&part, title, true).unwrap();
        assert_eq!(chapter.parent(), Some(part.as_path()));
        check(&part, title);
        check(&chapter, title);
        let changed = project::rename_with_dictionary(&chapter, next, &|_| false).unwrap();
        check(&changed.to, next);
        let back = project::rename_back(&changed, &|_| false).unwrap();
        check(&back.to, title);
        let changed = project::rename(&part, next).unwrap();
        check(&changed, next);
        let chapter = changed.join(chapter.file_name().unwrap());
        check(&chapter, title);
        let external = changed.with_file_name("99-A-Different-Name");
        fs::rename(&changed, &external).unwrap();
        check(&external, "A Different Name");
        check(&external.join(chapter.file_name().unwrap()), title);
        fs::remove_dir_all(external).unwrap();
    }
}

#[test]
fn a_chapter_keeps_its_title_when_its_old_folder_name_is_reused() {
    use grimoire_core::project::{self, Project};
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let manuscript = dir.path().join("manuscript");
    fs::create_dir(&manuscript).unwrap();
    let title = "Rain?";
    let chapter = project::create(&manuscript, title, true).unwrap();
    let went = project::trash(dir.path(), &chapter).unwrap();
    fs::create_dir(&chapter).unwrap();
    fs::write(chapter.join("01-Lamp.md"), "The lamp stayed lit.").unwrap();
    let back = project::restore(dir.path(), &went).unwrap();
    let book = Project::load(dir.path()).unwrap();
    assert_eq!(
        book.nodes.iter().find(|n| n.path == back).unwrap().title,
        title
    );
    assert!(book.nodes.iter().any(
        |n| n.path.is_file() && fs::read_to_string(&n.path).unwrap() == "The lamp stayed lit."
    ));
}

/// Words in italics that begin with a typed dot. Ctrl-I did nothing there,
/// because without the italics the dot would begin a list.
#[test]
fn r8_italics_go_off_again_behind_a_typed_dot() {
    for raw in ["*• 2. w31*", "*1\\. w31*", "*> w31*"] {
        let mut e = page(raw);
        let words = shown(&e);
        e.select((0, 0), (0, raw.chars().count()));
        e.toggle_wrap("*");
        assert_eq!(shown(&e), words, "{:?}", e.lines);
        assert!(looks(&e).iter().all(|l| !l.1[0]), "{:?}", e.lines);
    }
}

/// The same line in bold, and a few letters of it. They came without the dot.
#[test]
fn r8_a_typed_dot_is_copied_with_the_words_behind_it() {
    let mut e = page("**• 2 3 w4**");
    choose(&mut e, (0, 0), (0, 3));
    let cut = e.selected_text_for_cut().unwrap();
    assert_eq!(shown(&page(&cut)), [text("• 2")], "{cut:?}");
}

/// A heading whose words begin with a dash, and its end is cut together with
/// what's below. What was left looked like a scene break for a moment, and the
/// heading was gone.
#[test]
fn r8_a_heading_that_begins_with_a_dash_stays_one() {
    let mut e = page("## - w1\n4. w5");
    choose(&mut e, (0, 2), (1, 0));
    e.delete_selection();
    assert_eq!(
        shown(&e),
        [(Block::Heading(2), "- 4. w5".into())],
        "{:?}",
        e.lines
    );
}

/// What a cut leaves of an item can be nothing but stars, which shows as a scene
/// break. What's typed or pasted there comes before them, and behind the sign.
#[test]
fn r8_words_pasted_over_an_item_come_before_the_stars_it_leaves() {
    let mut e = page("ab\n• 10 * *");
    choose(&mut e, (0, 0), (1, 2));
    e.delete_selection();
    e.insert_str("x");
    assert_eq!(
        shown(&e),
        [(Block::Bullet, "x * *".into())],
        "{:?}",
        e.lines
    );
}

/// Italics next to bold, parted behind a quote that opens.
#[test]
fn r8_parting_a_line_behind_an_open_quote_keeps_its_looks() {
    let mut e = page("*a **b“c***");
    go(&mut e, 0, 4);
    e.newline();
    assert_eq!(shown(&e), [text("a b“"), text("c")]);
    let want = [
        ('a', [true, false]),
        ('b', [true, true]),
        ('c', [true, true]),
    ];
    assert_eq!(looks(&e), want, "{:?}", e.lines);
}

/// An item that begins with a typed dot, and the words behind it in italics are
/// rubbed out. The stars showed.
#[test]
fn r8_a_typed_dot_alone_in_italics_shows_no_stars() {
    let mut e = page("• *\\• 3*");
    go(&mut e, 0, 3);
    e.backspace();
    assert_eq!(shown(&e), [(Block::Bullet, "• ".into())], "{:?}", e.lines);
}

/// The same, and several lines are pasted over what was cut. The heading showed
/// its signs as words.
#[test]
fn several_lines_pasted_over_the_end_of_a_heading_or_an_item_keep_its_form() {
    for (raw, block, first) in [
        ("## - w1\nw2", Block::Heading(2), "- a"),
        ("• * w1\nw2", Block::Bullet, "* a"),
    ] {
        let mut e = page(raw);
        choose(&mut e, (0, 2), (1, 2));
        e.replace_selection_with("a\nb");
        assert_eq!(
            shown(&e),
            [(block, first.into()), text("b")],
            "{:?}",
            e.lines
        );
    }
}

/// Lines are cut up to the stars at the end of a heading. Its sign was pasted
/// into the words of the last line.
#[test]
fn lines_pasted_over_a_heading_that_keeps_only_stars_leave_its_sign_alone() {
    let mut e = page("one\n## w1**");
    choose(&mut e, (0, 0), (1, 2));
    e.replace_selection_with("a\nb\nc");
    assert_eq!(
        shown(&e),
        [(Block::Heading(2), "a".into()), text("b"), text("c**")],
        "{:?}",
        e.lines
    );
}

/// Nothing is left of an item, its sign included, and it doesn't come back with
/// what's pasted there. Whole lines pasted before its stars stand alone.
#[test]
fn lines_pasted_over_a_whole_item_dont_bring_its_sign_back() {
    let mut e = page("{.center} one\n• ");
    choose(&mut e, (0, 0), (1, 0));
    e.replace_selection_with("a\nb");
    assert_eq!(shown(&e), [text("a"), text("b")], "{:?}", e.lines);
    let mut e = page("one\n• w1* *");
    choose(&mut e, (0, 0), (1, 2));
    e.replace_selection_with("a\n");
    assert_eq!(shown(&e), [text("a"), text("• * *")], "{:?}", e.lines);
}

/// Without its italics a line that begins like an item gets a sign that keeps
/// it a paragraph. All of it stays selected, its last accent too.
#[test]
fn italics_that_go_off_leave_all_the_words_selected() {
    for (raw, from, to) in [
        ("*1. e\u{301}1o\u{308}*", 0, 8),
        ("*1. w1 w2*", 3, 5),
        ("*1. w1 w2*", 1, 9),
        ("one\n*1. w1 w2*", 0, 9),
    ] {
        let mut e = page(raw);
        let y = e.lines.len() - 1;
        choose(&mut e, (0, from), (y, to));
        let cells = |e: &Editor| {
            let ((a, from), (b, to)) = e.selection().unwrap();
            let all = |y: usize| e.face(y).cells.len();
            let end = e.face(b).between(0, to).end;
            (a, e.face(a).between(from, usize::MAX).start, b, end, all(b))
        };
        let before = cells(&e);
        for _ in 0..3 {
            e.toggle_wrap("*");
            assert_eq!(cells(&e), before, "{:?}", e.lines);
        }
    }
}

/// Whatever comes with its own fences becomes part of the note it's put in.
#[test]
fn a_note_pasted_on_an_empty_line_of_a_note_stays_private() {
    for put in ["%%private%%", "private", "%%private"] {
        let mut e = page("%%first\n\nlast%%");
        e.place(1, 0);
        e.replace_selection_with(put);
        let all = e.lines.join("\n");
        let public = grimoire_core::notes::strip_notes(&all);
        assert_eq!(public.trim(), "", "{put:?} made {all:?}");
        assert!(all.contains("private"), "{all:?}");
    }
}

/// What is typed in another window never leaves the cursor in half a letter.
#[test]
fn the_cursor_stays_out_of_a_letter_that_changed_elsewhere() {
    let mut e = page("e\u{301} one");
    e.follow("a\u{301} one");
    e.insert('b');
    assert_eq!(e.lines, ["a\u{301}b one"]);

    let mut e = page("one");
    e.place(0, 1);
    e.set_text("e\u{301}ne");
    e.insert('b');
    assert_eq!(e.lines, ["e\u{301}bne"]);
}

/// A cut that reaches into a heading brings it back when it's pasted there.
#[test]
fn a_cut_over_two_paragraphs_can_be_put_back() {
    for raw in ["one\n# Two", "one\n> Two", "one\n1. Two"] {
        let mut e = page(raw);
        choose(&mut e, (0, 2), (1, 2));
        let cut = e.selected_text_for_cut().unwrap();
        e.delete_selection();
        assert_eq!(e.lines, ["ono"]);
        e.replace_selection_with(&cut);
        assert_eq!(e.lines.join("\n"), raw);
    }
}

fn check_paste(e: &Editor, original: &str, at: usize, put: &str, new: [bool; 2], old: [bool; 2]) {
    let mut words: Vec<_> = shown(&page(original))[0]
        .1
        .chars()
        .map(|c| (c, old))
        .collect();
    words.splice(at..at, put.chars().filter(|&c| c != '*').map(|c| (c, new)));
    let expected: String = words.iter().map(|w| w.0).collect();
    assert_eq!(shown(e)[0].1, expected, "{put:?} in {original:?}");
    assert_eq!(shown(e).len(), 1);
    words.retain(|(c, _)| c.is_alphanumeric());
    assert_eq!(looks(e), words, "{put:?} in {original:?}");
}

#[test]
#[should_panic]
fn r15_missing_pasted_word_is_detected() {
    check_paste(
        &page(" **rain**"),
        "**rain**",
        0,
        "*w2* ",
        [true, false],
        [false, true],
    );
}
