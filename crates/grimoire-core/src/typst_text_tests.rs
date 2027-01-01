//! Working text to Typst and back, letter for letter.

use super::*;
use crate::dice::many;

#[test]
fn r6_text_inline_typst_content_does_not_become_a_heading_or_list() {
    fn structural(node: &SyntaxNode) -> bool {
        matches!(
            node.kind(),
            SyntaxKind::Heading
                | SyntaxKind::ListItem
                | SyntaxKind::EnumItem
                | SyntaxKind::TermItem
        ) || node.children().any(structural)
    }

    for text in [
        "[= Door](place)",
        "_= Door_",
        "__+ Door__",
        "[7. Door](place)",
    ] {
        let typst = to_typst(text);
        assert!(!structural(&typst_syntax::parse(&typst)), "{text}: {typst}");
        assert_eq!(to_working(&typst), text);
    }
    assert!(structural(&typst_syntax::parse(&to_typst("# Door"))));
}

/// A sign that would begin a list or a heading is kept as a word by a
/// backslash. With words typed before it in Source it needs none, and the line
/// stays the writer's words and no block of source.
#[test]
fn words_typed_before_a_protected_sign_in_source_stay_words() {
    for line in [
        "7.", "7. Door", "- eggs", "-", "+ eggs", "+", "/ eggs", "= Door", "== Door", "==",
    ] {
        for (front, before, after) in [
            ("", "", ""),
            ("{.center} ", "#align(center)[", "]"),
            ("> ", "#quote(block: true)[\n  ", "\n]"),
        ] {
            let typst = to_typst(&format!("{front}{line}"));
            let inside = typst
                .strip_prefix(before)
                .and_then(|t| t.strip_suffix(after));
            let inside = inside.unwrap_or_else(|| panic!("{line}: {typst}"));
            assert!(inside.starts_with('\\'), "{line}: {typst}");
            let typed = format!("{before}Lamp {inside}{after}");
            assert_eq!(to_working(&typed), format!("{front}Lamp {line}"), "{typed}");
        }
    }
}

/// Each way of saying something, in both.
const FORMS: &[(&str, &str)] = &[
    ("The rain came.", "The rain came."),
    ("One.\nTwo.\n\nThree.\n", "One.\n\nTwo.\n\n\nThree.\n"),
    ("\n\nLate start.", "\n\nLate start."),
    ("a *b* c", "a _b_ c"),
    ("a **b** c", "a *b* c"),
    ("***both***", "_*both*_"),
    ("**bold *and italic* too**", "*bold _and italic_ too*"),
    ("*italic **and bold***", "_italic *and bold*_"),
    ("***bold** and on*", "_*bold* and on_"),
    ("***italic* and on**", "*_italic_ and on*"),
    ("an _old_ way", "an #emph[old] way"),
    ("an __old__ way", "an #strong[old] way"),
    ("un*real*ly", "un#text(style: \"italic\")[real]ly"),
    ("*word*(s)", "_word_(s)"),
    ("_word_(s)", "#emph[word];(s)"),
    ("_word_.", "#emph[word]."),
    ("f**k and 5*3", "f\\*\\*k and 5\\*3"),
    ("snake_case", "snake\\_case"),
    ("\\*not italic\\*", "\\u{2a}not italic\\u{2a}"),
    ("C:\\Users", "C:\\\\Users"),
    ("# The Door", "= The Door"),
    ("### *The* Door", "=== _The_ Door"),
    ("***", "#scene-break(\"***\")"),
    ("#", "#scene-break(\"#\")"),
    ("• eggs", "- eggs"),
    // A line of talk that begins with a hyphen is no list.
    ("- eggs", "\\- eggs"),
    ("{.center} The *End*", "#align(center)[The _End_]"),
    (
        "{.right} # One\n{.center} ",
        "#align(right)[= One]\n\n#align(center)[]",
    ),
    ("{.right} • eggs", "#align(right)[- eggs]"),
    (
        "{.center} > Roses\n{.center} > are red",
        "#align(center)[#quote(block: true)[\n  Roses \\\n  are red\n]]",
    ),
    ("{.center} Red\\\nblue", "#align(center)[Red\\\nblue]"),
    ("{.left} Red", "{.left} Red"),
    ("12. eggs", r"\12. eggs"),
    ("1984. That year", r"\1984. That year"),
    ("+ eggs", "\\+ eggs"),
    ("= eggs", "\\= eggs"),
    ("/ eggs: two", "\\/ eggs: two"),
    ("1999.", "\\1999."),
    (
        "> Roses are red\n>\n> Violets are *blue*",
        "#quote(block: true)[\n  Roses are red \\\n  \\\n  Violets are _blue_\n]",
    ),
    ("Roses are red\\\nViolets", "Roses are red\\\nViolets"),
    ("Red\\\n- blue", "Red\\\n\\- blue"),
    ("Red\\\n - blue", "Red\\\n \\- blue"),
    ("Red\\\n\t 1. blue", "Red\\\n\t \\1. blue"),
    ("1984.\u{a0}That year", "\\1984.\u{a0}That year"),
    ("-\u{2003}eggs", "\\-\u{2003}eggs"),
    ("Wait -- no", "Wait --- no"),
    ("Wait --- no", "Wait #dash(3) no"),
    ("It was -5", "It was \\-5"),
    ("Rain %%check: why?%% fell", "Rain #note[check: why?] fell"),
    (
        "Rain %%[TK] *later*",
        "Rain #open-note[\\[TK\\] \\*later\\*]",
    ),
    ("Rain%%a%%[b]", "Rain#note[a]\\[b\\]"),
    (
        "See [[Wren]] or [[Wren|her]]",
        "See #to(\"Wren\") or #to(\"Wren\", \"her\")",
    ),
    ("Said.[^1]", "Said.#footnote-mark(\"1\")"),
    ("[^1]: In *Rivers*.", "#footnote-text(\"1\")[In _Rivers_.]"),
    ("So [@smith] says", "So @smith says"),
    ("So [@smith, p. 12–14].", "So @smith[12–14]."),
    ("So [@smith].", "So #cites(\"@smith\")."),
    // Without the `;` Typst would look for a field of that name.
    ("At [@smith].org", "At #cites(\"@smith\");.org"),
    ("[@a; @b, p. 3]", "#cites(\"@a; @b, p. 3\")"),
    ("[-@smith, p. 3]", "#cites(\"-@smith, p. 3\")"),
    (
        "[here](https://a.example/b_c)",
        "#link(\"https://a.example/b_c\")[here]",
    ),
    ("![A map](map.png)", "#picture(\"map.png\", \"A map\")"),
    // One of the two is enough: Typst sees no comment.
    ("At https://a.example/b", "At https:\\//a.example/b"),
    ("#hashtag and $5 @home", "\\#hashtag and \\$5 \\@home"),
    ("a < b ~ `c` [d]", "a \\< b \\~ \\`c\\` \\[d\\]"),
    (" two spaces  ", "\\u{20}two spaces\\u{20}\\u{20}"),
    (
        "```python\nprint(1)\n\nend\n```",
        "```python\nprint(1)\n\nend\n```",
    ),
    (
        "```typst\n#table(columns: 2)[a][b]\n```",
        "#table(columns: 2)[a][b]",
    ),
];

#[test]
fn numbered_lists_in_typst_keep_dates_and_the_number_after_a_paragraph() {
    let text =
        "24. December\n1. First\nA pause\n3. Oktober 1990\n2. Second\n1984. That was the year";
    let typst = to_typst(text);
    let root = typst_syntax::parse(&typst);
    let items = root
        .children()
        .filter(|n| n.kind() == SyntaxKind::EnumItem)
        .count();
    assert_eq!(items, 2, "{typst}");
    assert!(typst.contains("\n2. Second"), "{typst}");
    assert_eq!(to_working(&typst), text);
}

#[test]
fn r5_text_explicit_typst_list_items_go_back_to_the_same_typst() {
    for typst in [
        "1984. That year",
        "1. First\n\n7. Seventh",
        "10. Ten\n11. Next",
    ] {
        assert_eq!(to_typst(&to_working(typst)), typst);
    }
}

#[test]
fn each_form_is_said_one_way_and_comes_back() {
    for (text, typst) in FORMS {
        assert_eq!(&to_typst(text), typst, "{text:?}");
        assert_eq!(&to_working(typst), text, "{typst:?}");
    }
}

/// What a writer could type, and what a file from elsewhere could hold.
const PIECES: &[&str] = &[
    "rain",
    " ",
    " ",
    "The",
    "é",
    "雨",
    ".",
    ",",
    "?",
    "\n",
    "\n",
    "\n\n",
    "*",
    "**",
    "***",
    "_",
    "__",
    "\\",
    "\\*",
    "-",
    "--",
    "---",
    "...",
    "%%",
    "%%note%%",
    "[[",
    "]]",
    "[[Wren]]",
    "|",
    "[^1]",
    "[^1]: ",
    "[@key]",
    "[@key, p. 4]",
    "[@a; @b]",
    "[",
    "]",
    "(",
    ")",
    "](",
    "#",
    "# ",
    "## ",
    "> ",
    ">",
    "\n> ",
    "\n>\n",
    "- ",
    "1. ",
    "+ ",
    "= ",
    "/ ",
    "//",
    "/*",
    "*/",
    "http://",
    "$",
    "`",
    "```",
    "```\n",
    "\n```\n",
    "```typst\n",
    "<",
    ">",
    "@",
    "~",
    "\"",
    "'",
    "“",
    "”",
    "\t",
    "\r",
    "\u{b}",
    "\u{2028}",
    "\u{a0}",
    "{",
    "}",
    ";",
    ":",
    "5",
    "TK",
    "#md(",
    "\\u{2a}",
    "\\\n",
    "!",
    "&",
    "• ",
    "{.center} ",
    "{.right} ",
    "\n{.center} > ",
    "=",
    "/",
];

#[test]
fn any_text_comes_back_letter_for_letter() {
    many(20_000, |_, d| {
        let n = 1 + d.below(12);
        let text: String = (0..n).map(|_| *d.pick(PIECES)).collect();
        let typst = to_typst(&text);
        assert!(!wrong(&typst_syntax::parse(&typst)), "{text:?} {typst:?}");
        let again = to_working(&typst);
        // Only a fence around something with a form of its own may differ,
        // and what it says is still the same.
        let inner = text.trim_matches('\n');
        let mut rest = inner;
        let mut source = false;
        while !rest.is_empty() {
            let (one, after) = rest.split_at(unit(rest, None));
            source |= fenced_source(one, one.len() == inner.len()).is_some();
            rest = after.trim_start_matches('\n');
        }
        if !source {
            assert_eq!(again, text, "{typst:?}");
        }
        assert_eq!(to_typst(&again), typst, "{text:?}");
    });
}

#[test]
fn r4_text_unaccepted_source_fences_are_literal() {
    for text in [
        "```typst\nrain",
        "Clouds ```typst\nrain",
        "```typst\n[\n```",
        "```typst\nrain\n````",
    ] {
        assert_eq!(to_working(&to_typst(text)), text);
    }
}

#[test]
fn r4_text_limits_work_while_keeping_hard_breaks() {
    let text = format!("{}x", "x\\\n".repeat(1500));
    STEPS.set(0);
    let typst = to_typst(&text);
    assert!(STEPS.get() < text.len() * 8, "{}", STEPS.get());
    assert_eq!(to_working(&typst), text);
}

#[test]
fn r4_text_reverse_keeps_a_comment_with_many_apparent_calls() {
    const CHILD: &str = "WROS_R4_TYPST_COMMENT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let typst = format!("// {}", "#emph[".repeat(20_000));
        let text = to_working(&typst);
        assert_eq!(to_typst(&text), typst);
        return;
    }
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "typst_text::tests::r4_text_reverse_keeps_a_comment_with_many_apparent_calls",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
}

#[test]
fn any_typst_comes_back_letter_for_letter() {
    let bits = [
        "Rain",
        " ",
        "\n",
        "\n\n",
        "\n\n\n",
        "_a_",
        "*b*",
        "_",
        "*",
        "= H",
        "- i",
        "#let x = 1",
        "#x",
        "#table(columns: 2)[a][b]",
        "[",
        "]",
        "/* c */",
        "// c",
        "$x^2$",
        "#note[a]",
        "#md(\"a\")",
        "#quote(block: true)[\n  a\n]",
        "@key",
        "@key[4]",
        "\\*",
        "\\u{2a}",
        "\\",
        "```\nraw\n\nraw\n```",
        "#emph[a]",
        ";",
        "(b)",
        "---",
        "--",
        "~",
        "<label>",
        "  ",
        "\"",
        "#scene-break(\"#\")",
        "#to(\"Wren\")",
        "#align(center)[a]",
        "#align(right)[- a]",
        "#align(center)[",
        "https://a.example",
    ];
    many(20_000, |_, d| {
        let n = 1 + d.below(10);
        let typst: String = (0..n).map(|_| *d.pick(&bits)).collect();
        if wrong(&typst_syntax::parse(&typst)) {
            return;
        }
        let said = to_working(&typst);
        let back = to_typst(&said);
        // A backslash that isn't needed in the middle of a line can go.
        let bare = |typst: &str| typst.replace("\\= ", "= ").replace("\\- ", "- ");
        assert_eq!(bare(&back), bare(&typst), "{said:?}");
        assert_eq!(to_working(&back), said, "{typst:?}");
    });
}

/// Typst drops the spaces at either end of a file, but they are the writer's.
#[test]
fn typst_with_spaces_at_its_ends_comes_back() {
    for typst in [
        "Rain ",
        " Rain",
        "\tRain\u{a0}",
        " One.\n\nTwo.\n\nThree ",
        "\n\n  Rain \n",
        "  ",
        "#table(columns: 2)[a][b] ",
    ] {
        let text = to_working(typst);
        assert_eq!(to_typst(&text), typst, "{text:?}");
    }
}

/// Between two paragraphs a space would run into the empty lines beside it, so
/// there the box waits as it is.
#[test]
fn a_box_of_typst_with_spaces_comes_back_wherever_it_stands() {
    let boxes = ["Rain ", " Rain", " Rain ", "  "];
    for inside in boxes {
        let block = format!("```typst\n{inside}\n```");
        for text in [
            block.clone(),
            format!("One.\n{block}"),
            format!("{block}\nTwo."),
            format!("One.\n{block}\nTwo."),
            format!("\n{block}\n\n{block}\n"),
        ] {
            assert_eq!(to_working(&to_typst(&text)), text, "{text:?}");
        }
    }
}

/// Every word Typst would print is a word the exports print.
#[test]
fn typst_reads_the_same_words() {
    fn words(n: &SyntaxNode, out: &mut String) {
        match n.kind() {
            SyntaxKind::Text | SyntaxKind::Space => out.push_str(n.leaf_text()),
            SyntaxKind::Escape => {
                let t = n.leaf_text();
                match hear_hex(t.strip_prefix("\\u").unwrap_or_default()) {
                    Some((c, _)) => out.push(c),
                    None => out.push_str(&t[1..]),
                }
            }
            SyntaxKind::SmartQuote => out.push_str(n.leaf_text()),
            SyntaxKind::Args => {
                let said = n
                    .children()
                    .filter(|c| c.kind() == SyntaxKind::ContentBlock);
                said.for_each(|c| words(c, out));
            }
            _ => n.children().for_each(|c| words(c, out)),
        }
    }
    for text in [
        "She was *un*real, she said, and \"5*3\" is `15` #2 at 50% [sic] of $3.",
        "Don't *stop*, don't **ever** stop; not_here, not \\*there\\*.",
    ] {
        let typst = to_typst(text);
        let mut said = String::new();
        words(&typst_syntax::parse(&typst), &mut said);
        assert_eq!(said, prose::plain(text), "{typst}");
    }
}

#[test]
fn whats_kept_as_it_was_is_named() {
    let t = turn("Fine.\n> a\n>b\nFine.");
    assert_eq!(t.kept, ["> a\n>b"]);
    assert_eq!(t.typst, "Fine.\n\n#md(\"> a\\n>b\")\n\nFine.");
    // Half-typed source waits, and hides nothing after it.
    let t = turn("```typst\n#table([\n```\nFine.");
    assert_eq!(t.kept.len(), 1);
    assert!(t.typst.ends_with("\n\nFine."));
    for open in ["/* later", "/* a /* b */", "/*/**/", "/*/"] {
        let t = turn(&format!("```typst\n{open}\n```\nFine."));
        assert_eq!(t.kept.len(), 1, "{open}");
    }
    let t = turn("```typst\n/* a /* b */ c */\n```\nFine.");
    assert!(t.kept.is_empty());
}

/// A paragraph that Typst can't read becomes a block, and no other one does.
#[test]
fn only_the_paragraph_that_cant_be_read_becomes_a_block() {
    let broken = "#align(center)[Low";
    let block = "```typst\n#align(center)[Low\n```";
    for (typst, text) in [
        // The bracket is never closed, so what comes after is part of it.
        (
            format!("{broken}\n\nShe _was_ tired.\n\nYes."),
            "```typst\n#align(center)[Low\n\nShe _was_ tired.\n\nYes.\n```".to_string(),
        ),
        (
            format!("= One\n\nShe _was_ tired.\n\n\n{broken}\n\n\\- Yes.\n"),
            "# One\nShe *was* tired.\n\n```typst\n#align(center)[Low\n\n\\- Yes.\n```\n"
                .to_string(),
        ),
        (
            format!("She _was_ tired.\n\n{broken}\n"),
            format!("She *was* tired.\n{block}\n"),
        ),
        // A star is over with its paragraph: first, in the middle, last, two.
        (
            "*wor\n\nShe _was_ tired.".to_string(),
            "```typst\n*wor\n```\nShe *was* tired.".to_string(),
        ),
        (
            "\nOne.\n\n_wor\n\n\nShe _was_ tired.".to_string(),
            "\nOne.\n```typst\n_wor\n```\n\nShe *was* tired.".to_string(),
        ),
        (
            "She _was_ tired.\n\n*wor".to_string(),
            "She *was* tired.\n```typst\n*wor\n```".to_string(),
        ),
        (
            "*wor\n\nShe _was_ tired.\n\n_lo\n\nYes.".to_string(),
            "```typst\n*wor\n```\nShe *was* tired.\n```typst\n_lo\n```\nYes.".to_string(),
        ),
    ] {
        let said = to_working(&typst);
        assert_eq!(said, text, "{typst:?}");
        // As Typst the block waits as it is, and comes back as it is.
        let kept = turn(&said);
        assert!(!wrong(&typst_syntax::parse(&kept.typst)), "{typst:?}");
        assert_eq!(kept.kept.len(), said.matches("```typst\n").count());
        assert_eq!(to_working(&kept.typst), said, "{typst:?}");
    }
}

/// Every letter of Typst that can't be read is still there, in blocks.
#[test]
fn no_letter_of_broken_typst_is_lost() {
    let bits = [
        "Rain",
        " ",
        "\n",
        "\n\n",
        "_a_",
        "*b*",
        "_",
        "*",
        "[",
        "]",
        "(",
        "$",
        "\"",
        "/*",
        "*/",
        "```",
        "#",
        "#x",
        "#align(center)[",
        "= H",
        "- i",
        "\\",
        "@key",
        "#md(\"a\")",
        "é",
    ];
    many(20_000, |_, d| {
        let n = 1 + d.below(10);
        let typst: String = (0..n).map(|_| *d.pick(&bits)).collect();
        if !wrong(&typst_syntax::parse(&typst)) {
            return;
        }
        let said = to_working(&typst);
        let kept = turn(&said).typst;
        assert!(!wrong(&typst_syntax::parse(&kept)), "{typst:?} {kept:?}");
        assert_eq!(to_working(&kept), said, "{typst:?}");
        // The blocks opened again are the source that went in.
        let mut opened = kept;
        while let Some(at) = opened.find("#md(") {
            let (text, rest) = hear_string(&opened[at + 4..]).unwrap();
            let Some(rest) = rest.strip_prefix(')') else {
                break;
            };
            let ticks = fence(text.lines().next().unwrap());
            let inside = (text.get(ticks..))
                .and_then(|t| t.strip_prefix("typst\n"))
                .and_then(|t| t.strip_suffix(&text[..ticks]))
                .and_then(|t| t.strip_suffix('\n'));
            let Some(inside) = inside else {
                return; // It was a note of its own before.
            };
            if inside.contains("#md(") {
                return;
            }
            opened = format!("{}{inside}{rest}", &opened[..at]);
        }
        assert_eq!(opened, typst, "{said:?}");
    });
}
