//! Working text to Typst and back, letter for letter.

use super::*;
use crate::dice::many;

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
    ("12. eggs", "12. eggs"),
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
        if !text.contains("```typst\n") {
            assert_eq!(again, text, "{typst:?}");
        }
        assert_eq!(to_typst(&again), typst, "{text:?}");
    });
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
        if wrong(&typst_syntax::parse(&typst))
            || typst.trim_matches('\n').trim() != typst.trim_matches('\n')
        {
            return;
        }
        assert_eq!(
            to_typst(&to_working(&typst)),
            typst,
            "{:?}",
            to_working(&typst)
        );
    });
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
    let t = turn("```typst\n/* later\n```\nFine.");
    assert_eq!(t.kept.len(), 1);
}
