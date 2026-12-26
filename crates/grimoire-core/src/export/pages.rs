//! The manuscript as Typst, for its PDF. It is read from the paragraphs of the
//! Word file, so the two can't say different things.
use super::*;

/// How much of a line is under its letters, in ems.
const FEET: f64 = 0.3;

/// `opening` is the title page or the author's own front matter, `body` the
/// story with its page numbers.
pub(super) fn document(
    b: &Book,
    look: &Look,
    opening: &[Para],
    body: &[Para],
    footnotes: &docx_footnotes::Footnotes,
) -> Result<String> {
    let notes = footnotes
        .notes()
        .iter()
        .map(|xml| note(xml))
        .collect::<Result<Vec<_>>>()?;
    let pt = |twips: u32| f64::from(twips) / 20.0;
    let line = pt(look.leading());
    let title = typst_string(&b.title);
    let mut s = format!(
        "#set document(title: {title}{})\n\
         #let head = align(top + right, pad(top: 36pt, [#{}#context (here().page() - locate(<story>).page() + 1)]))\n\
         #set page(width: {}pt, height: {}pt, margin: {}pt, header-ascent: 0pt)\n\
         #set text(font: \"{}\", size: 12pt, lang: \"en\", hyphenate: false, top-edge: {:.3}em, bottom-edge: -{FEET}em)\n\
         #set par(justify: false, leading: 0pt, spacing: 0pt)\n\
         #set block(spacing: 0pt)\n\
         #set footnote.entry(gap: 0pt)\n\
         #show footnote.entry: set text(size: 10pt, top-edge: 0.85em)\n\
         #show heading: it => it.body\n\
         #show heading: set text(size: 1em, weight: \"regular\")\n{}",
        if b.author.is_empty() {
            String::new()
        } else {
            format!(", author: {}", typst_string(b.author))
        },
        typst_string(&header_text(b)),
        pt(look.width),
        pt(look.height),
        pt(look.margin),
        if look.classic {
            "Liberation Mono"
        } else {
            "Liberation Serif"
        },
        line / 12.0 - FEET,
        noted::HELPERS,
    );
    let quote = pt(look.width) - 2.0 * pt(look.margin) - 72.0;
    let page = Page { line, quote };
    for para in opening {
        paragraph(para, &page, &notes, &mut s)?;
    }
    // A header is read before the page under it, so a counter set there would
    // only count from the next page on.
    s.push_str("#pagebreak(weak: true)\n#set page(header: head)\n#metadata(none) <story>\n");
    for para in body {
        paragraph(para, &page, &notes, &mut s)?;
    }
    Ok(s)
}

/// In points: how high a line is, and how wide a quotation.
struct Page {
    line: f64,
    quote: f64,
}

fn paragraph(p: &Para, page: &Page, notes: &[String], s: &mut String) -> Result<()> {
    let line = page.line;
    let noted = p.runs.contains("<w:footnoteReference");
    let quote = p.style == "Quote" && noted;
    if p.page_break {
        s.push_str("#pagebreak(weak: true)\n");
    }
    if let Some(before) = p.before {
        let _ = writeln!(s, "#v({}pt)", f64::from(before) / 20.0);
    }
    let words = runs(&p.runs, notes, if quote { NOTED_QUOTE } else { p.style })?;
    if words.is_empty() {
        // An empty line is as high as any other.
        let high = if p.style == "TitlePageLine" {
            SINGLE
        } else {
            line
        };
        let _ = writeln!(s, "#v({high:.2}pt)");
    } else if quote {
        let rows: Vec<Vec<String>> = (words.split(ROW))
            .map(|row| row.split(WORD).filter(|w| !w.is_empty()))
            .map(|words| words.map(str::to_string).collect())
            .collect();
        let _ = writeln!(
            s,
            "#by-line({}, {wide:.2}pt, {wide:.2}pt, none, (it, _) => \
             block(width: 100%, inset: (x: 0.5in), breakable: false, par(it)))",
            noted::rows(&rows),
            wide = page.quote,
        );
    } else {
        let block = "#block(width: 100%, sticky: true, align(center";
        let single = SINGLE / 12.0 - FEET;
        let (open, close) = match p.style {
            "Heading1" => (format!("{block}, heading(level: 1)["), "]))"),
            "Heading2" => (format!("{block}, heading(level: 2)["), "]))"),
            "Title" | "ChapterTitle" | "SceneBreak" => (format!("{block})["), "])"),
            "Picture" => (
                "#block(width: 100%, above: 12pt, below: 6pt, sticky: true, align(center)[".into(),
                "])",
            ),
            "Caption" => (
                format!(
                    "#block(width: 100%, below: 12pt, {{ set text(top-edge: {single:.3}em); align(center)["
                ),
                "] })",
            ),
            "TitlePageLine" => (
                format!("#block(width: 100%, {{ set text(top-edge: {single:.3}em); par["),
                "] })",
            ),
            "Quote" => (
                format!(
                    "#block(width: 100%, inset: (x: 0.5in), {}(par[",
                    if notes.is_empty() { "" } else { "alone" }
                ),
                "]))",
            ),
            style => {
                let words = match style {
                    "Centered" => "align(center, par[",
                    "RightAligned" => "align(right, par[",
                    "Unindented" => "align(left, par[",
                    "ListItem" => {
                        "align(left, par(first-line-indent: (amount: 0.5in, all: true), hanging-indent: 0.75in)["
                    }
                    _ => "align(left, par(first-line-indent: (amount: 0.5in, all: true))[",
                };
                if noted {
                    (format!("#alone({words}"), "]))")
                } else {
                    (format!("#{words}"), "])")
                }
            }
        };
        let _ = writeln!(s, "{open}{words}{close}");
    }
    if p.gap_after {
        let _ = writeln!(s, "#v({line:.2}pt)");
    }
    Ok(())
}

/// A quotation with a note in it: [`WORD`] stands after each of its words, and
/// [`ROW`] where a line of it ends. No writer's words can hold either.
const NOTED_QUOTE: &str = "NotedQuote";
const WORD: char = '\u{0}';
const ROW: char = '\u{1}';

/// A line of the title page, in points.
const SINGLE: f64 = 13.8;

fn parsed<T>(xml: &str, read: impl FnOnce(roxmltree::Node) -> T) -> Result<T> {
    let whole = format!("<w:x xmlns:w=\"{W_NS}\">{xml}</w:x>");
    let doc = roxmltree::Document::parse(&whole).context("reading the manuscript's own pages")?;
    Ok(read(doc.root_element()))
}

fn runs(xml: &str, notes: &[String], style: &str) -> Result<String> {
    if xml.is_empty() {
        return Ok(String::new());
    }
    parsed(xml, |root| said(root, notes, style))
}

/// A note's paragraphs. Its own number is Typst's to write.
fn note(xml: &str) -> Result<String> {
    parsed(xml, |root| {
        root.descendants()
            .filter(|n| n.tag_name().name() == "p")
            .map(|p| said(p, &[], "FootnoteText"))
            .collect::<Vec<_>>()
            .join("#parbreak()")
    })
}

fn said(root: roxmltree::Node, notes: &[String], style: &str) -> String {
    let mut s = String::new();
    let mut after_number = false;
    for run in root.descendants().filter(|n| n.tag_name().name() == "r") {
        let has = |name: &str| {
            run.descendants().any(|n| {
                n.tag_name().name() == name
                    && !n
                        .attributes()
                        .any(|a| a.name() == "val" && matches!(a.value(), "0" | "none"))
            })
        };
        let (bold, italic, line) = (has("b"), has("i"), has("u"));
        let code = run.descendants().any(|n| n.tag_name().name() == "rFonts");
        for bit in run.children() {
            match bit.tag_name().name() {
                "t" => {
                    let mut text = bit.text().unwrap_or_default();
                    if std::mem::take(&mut after_number) {
                        text = text.trim_start();
                    }
                    if text.is_empty() {
                        continue;
                    }
                    if style == NOTED_QUOTE {
                        for word in text.split_inclusive(' ') {
                            let said = word.trim_end_matches(' ');
                            if !said.is_empty() {
                                s.push_str(&dressed(said, bold, italic, line, code));
                            }
                            if word.ends_with(' ') {
                                s.push(WORD);
                            }
                        }
                    } else {
                        s.push_str(&dressed(text, bold, italic, line, code));
                    }
                }
                "drawing" => s.extend(drawn::typst_of(bit)),
                "br" if style == NOTED_QUOTE => s.push(ROW),
                "br" => s.push_str("#linebreak()"),
                "tab" if style == "TitlePageLine" => s.push_str("#h(1fr)"),
                "tab" if style == "ListItem" => {
                    // The words line up after the dot or number.
                    s = format!("#box(width: 0.25in)[{s}]");
                }
                "tab" => s.push_str("#h(0.5in)"),
                "footnoteReference" => {
                    let id = bit.attributes().find(|a| a.name() == "id");
                    let id = id.and_then(|a| a.value().parse::<usize>().ok());
                    if let Some(note) = id.and_then(|id| notes.get(id.checked_sub(1)?)) {
                        let _ = write!(s, "#footnote[{note}]");
                    }
                }
                "footnoteRef" => after_number = true,
                _ => {}
            }
        }
    }
    s
}

fn dressed(text: &str, bold: bool, italic: bool, line: bool, code: bool) -> String {
    let mut words = typst_string(text);
    if bold || italic || code {
        words = format!(
            "text({}{}{}{words})",
            if code {
                "font: \"Liberation Mono\", "
            } else {
                ""
            },
            if italic { "style: \"italic\", " } else { "" },
            if bold { "weight: \"bold\", " } else { "" },
        );
    }
    if line {
        words = format!("underline({words})");
    }
    format!("#{words}")
}
