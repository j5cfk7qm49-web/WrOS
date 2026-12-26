//! The paperback as Typst, for its PDF: the same sections, paragraphs and looks as the
//! Word file, with nothing but Typst needed to print them.

use super::{
    Heads, Layout, Note, Para, Print, Section, Span, Start, Style, lang_country, look, margins,
    split_cap,
};
use crate::export::{Book, noted, typst_string};
use std::fmt::Write as _;

/// The font it is set in, and whether that one has small capitals of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    pub family: String,
    pub small_caps: bool,
}

/// How much of a line is under its letters, in ems.
const FEET: f64 = 0.3;

/// Small capitals for a font that has none.
const MADE_CAPS: &str = r##"#let made-caps(it) = {
  show regex("\p{Ll}+"): it => text(size: 0.8em, upper(it))
  it
}
#let caps(it) = made-caps(it)
"##;

const HELPERS: &str = r##"
#show heading: it => it.body
#show heading: set text(size: 1em, weight: "regular")
#let folio = align(center, text(size: small, context counter(page).display("1")))
#let head = context {
  let page = here().page()
  if query(<opener>).any(m => m.location().page() == page) { return }
  let says = if calc.even(page) { left-head } else { right-head }
  align(center, caps(text(size: small, tracking: 1.5pt, says)))
}
#let tall(it) = measure(text(top-edge: "cap-height", bottom-edge: "baseline", it)).height
// A letter two lines high, with the start of the paragraph beside it.
#let drop(cap, words, noted: false) = context {
  let first = tall("H")
  let letter = text(size: 1em * ((line + first) / tall(cap)), top-edge: "cap-height", bottom-edge: "baseline", cap)
  let wide = measure(letter).width + 0.04in
  let room = page-wide - wide
  let n = 0
  while n < words.len() {
    let more = words.slice(0, n + 1).join([ ])
    if measure(width: room, more).height > 2 * line + 0.1pt { break }
    n += 1
  }
  let beside = words.slice(0, n).join([ ])
  let rest = words.slice(n)
  block(width: 100%, breakable: false, grid(
    columns: (wide, room),
    rows: 2 * line,
    place(top + left, dy: line - FEET - first, letter),
    if rest.len() > 0 { beside + linebreak(justify: true) } else { beside },
  ))
  if rest.len() > 0 {
    if noted { alone(par(rest.join([ ]))) } else { par(rest.join([ ])) }
  }
}
// The room above or under words that stand on the page without a block.
#let gap(above, below) = if above + below > 0pt { block(above: above, below: below, height: 0pt) }
"##;

pub(super) fn document(
    b: &Book,
    pr: &Print,
    sections: &[Section],
    notes: &[Note],
    pages: usize,
    face: &Face,
) -> String {
    let layout = &pr.layout;
    let (w, h) = layout.trim.inches();
    let (top, bottom, inside, outside) = margins(pages);
    let (lang, country) = lang_country(pr.meta.language());
    let title = typst_string(&b.title);
    let author = typst_string(if b.author.is_empty() {
        &b.title
    } else {
        b.author
    });
    let mut s = format!(
        "#set document(title: {title}{})\n\
         #set page(width: {w}in, height: {h}in, margin: (inside: {inside}in, outside: {outside}in, \
         top: {top}in, bottom: {bottom}in), header-ascent: 0.15in, footer-descent: 0.15in)\n\
         #set text(font: {}, size: {size}pt, lang: {}{}, hyphenate: true, top-edge: {}em, bottom-edge: -{FEET}em)\n\
         #set par(justify: true, leading: 0pt, spacing: 0pt)\n\
         #set footnote.entry(gap: 0pt)\n\
         #show footnote.entry: set text(size: {}pt)\n\
         #show footnote.entry: set par(justify: true)\n\
         #let small = {}pt\n#let line = {}pt\n#let page-wide = {}in\n#let left-head = {author}\n#let right-head = {title}\n",
        if b.author.is_empty() {
            String::new()
        } else {
            format!(", author: {author}")
        },
        typst_string(&face.family),
        typst_string(&lang),
        if country.is_empty() {
            String::new()
        } else {
            format!(", region: {}", typst_string(&country))
        },
        number(1.3 - FEET),
        number(layout.size * 0.8),
        number(layout.size * 0.85),
        number(layout.leading()),
        number(w - inside - outside),
        size = number(layout.size),
    );
    s.push_str(if face.small_caps {
        "#let caps(it) = smallcaps(it)\n"
    } else {
        MADE_CAPS
    });
    s.push_str(noted::HELPERS);
    s.push_str(&HELPERS.replace("FEET", &format!("{FEET}em.to-absolute()")));
    for style in Style::ALL {
        s.push_str(&style_of(
            style,
            layout,
            w - inside - outside,
            !notes.is_empty(),
        ));
    }

    for (i, section) in sections.iter().enumerate() {
        if i > 0 {
            // Nothing stands on a page that is skipped.
            s.push_str("#set page(header: none, footer: none)\n");
            s.push_str(match section.start {
                Start::Right => "#pagebreak(weak: true, to: \"odd\")\n",
                Start::Next => "#pagebreak(weak: true)\n",
            });
        }
        if section.heads == Heads::Chapter {
            s.push_str("#set page(header: head, footer: folio)\n#metadata(none) <opener>\n");
        }
        if section.restart {
            s.push_str("#counter(page).update(1)\n");
        }
        let paras = &section.paras;
        for (i, p) in paras.iter().enumerate() {
            let same = |other: Option<&Para>| other.is_some_and(|o| o.style == p.style);
            let together = look(p.style, layout).together;
            let joins = |yes: bool| together && yes;
            paragraph(
                p,
                layout,
                notes,
                joins(i > 0 && same(paras.get(i - 1))),
                joins(same(paras.get(i + 1))),
                &mut s,
            );
        }
    }
    s
}

fn number(n: f64) -> String {
    let s = format!("{n:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// `#let sBody(above, below, it) = …`, and `nBody` for a paragraph with a note in it.
/// `wide` is how wide the words of a page are, in inches; `notes`: are there any?
fn style_of(style: Style, l: &Layout, wide: f64, notes: bool) -> String {
    let k = look(style, l);
    let mut set = format!(
        "set text(size: {}pt, top-edge: {}em{}{})",
        number(k.size),
        number(k.line / k.size - FEET),
        if k.italic { ", style: \"italic\"" } else { "" },
        if k.tracking > 0.0 {
            format!(", tracking: {}pt", number(k.tracking))
        } else {
            String::new()
        }
    );
    let mut it = "it".to_string();
    if k.caps {
        it = format!("upper({it})");
    }
    if k.small_caps {
        it = format!("caps({it})");
    }
    if let Some(level) = k.heading {
        it = format!("heading(level: {}, {it})", level + 1);
    }
    let par = if style == Style::Picture {
        // Typst leaves a picture out of a paragraph, and only warns.
        it
    } else if k.indent < 0.0 {
        format!("par(hanging-indent: {}pt, {it})", number(-k.indent))
    } else {
        format!(
            "par(first-line-indent: (amount: {}pt, all: true), {it})",
            number(k.indent)
        )
    };
    match k.align {
        "justify" => {}
        side => {
            let _ = write!(set, "; set align({side}); set par(justify: false)");
        }
    }
    let id = style.id();
    let left = k.margin_lr + k.indent.min(0.0);
    let boxed = |more: &str, par: &str| {
        format!(
            "block(width: 100%, {more}above: above, below: below, \
             inset: (left: {}pt, right: {}pt), {{ {set}; {par} }})",
            number(left),
            number(k.margin_lr),
        )
    };
    let (plain, noted) = if k.keep_next || k.heading.is_some() {
        let plain = boxed(&format!("sticky: {}, ", k.keep_next), &par);
        let noted = format!(
            "kept(above, {}pt, {})",
            number(l.leading() * 3.0),
            boxed("", &par)
        );
        (plain, noted)
    } else if k.margin_lr > 0.0 {
        // With notes on the pages a block may lose a line it keeps for later.
        let plain = if notes { format!("alone({par})") } else { par };
        let room = wide * 72.0 - k.margin_lr * 2.0;
        let line = format!(
            "block(width: 100%, breakable: false, \
             inset: (left: if start {{ {}pt }} else {{ {rest}pt }}, right: {rest}pt), par(it))",
            number(left),
            rest = number(k.margin_lr),
        );
        let end = if k.align == "justify" {
            "linebreak(justify: true)"
        } else {
            "none"
        };
        let noted = format!(
            "{{ gap(above, 0pt); {{ {set}; by-line(it, {}pt, {}pt, {end}, \
             (it, start) => {line}) }}; gap(0pt, below) }}",
            number(room - k.indent.min(0.0)),
            number(room),
        );
        (boxed("", &plain), noted)
    } else {
        let bare =
            |par: &str| format!("{{ gap(above, 0pt); {{ {set}; {par} }}; gap(0pt, below) }}");
        (bare(&par), bare(&format!("alone({par})")))
    };
    let mut s =
        format!("#let s{id}(above, below, it) = {plain}\n#let n{id}(above, below, it) = {noted}\n");
    if style == Style::BodyFirst {
        let _ = writeln!(
            s,
            "#let first-drop(cap, words, noted) = {{ {set}; drop(cap, words, noted: noted) }}"
        );
    }
    s
}

fn paragraph(p: &Para, l: &Layout, notes: &[Note], joined: bool, joins: bool, s: &mut String) {
    let k = look(p.style, l);
    if let Some(drawn) = &p.picture {
        let (above, below) = (number(k.before), number(k.after));
        let _ = writeln!(s, "#sPicture({above}pt, {below}pt)[{}]", drawn.typst);
        return;
    }
    if p.style == Style::Blank || p.spans.is_empty() {
        let _ = writeln!(s, "#v({}pt)", number(k.line));
        return;
    }
    let (above, below) = (
        if joined { 0.0 } else { k.before },
        if joins { 0.0 } else { k.after },
    );
    let noted = p.spans.iter().any(|sp| sp.note.is_some());
    if p.drop
        && let Some((cap, rest)) = split_cap(&p.spans)
    {
        let _ = write!(s, "#first-drop({}, (", typst_string(&cap));
        for word in words(&rest, notes) {
            let _ = write!(s, "[{word}],");
        }
        let _ = writeln!(s, "), {noted})");
        return;
    }
    let _ = write!(
        s,
        "#{}{}({}pt, {}pt",
        if noted { 'n' } else { 's' },
        p.style.id(),
        number(above),
        number(below)
    );
    if noted && k.margin_lr > 0.0 {
        let _ = writeln!(s, ", {})", noted::rows(&by_row(p, k.indent, notes)));
    } else {
        s.push_str(")[");
        let mut spans = &p.spans[..];
        if p.style == Style::Item
            && let Some((mark, rest)) = spans.split_first()
        {
            // The words line up after it.
            s.push_str(&item_mark(mark, k.indent));
            spans = rest;
        }
        for sp in spans {
            span(sp, notes, s);
        }
        s.push_str("]\n");
    }
}

/// The dot or number of an item, in the room before its words.
fn item_mark(mark: &Span, indent: f64) -> String {
    let words = typst_string(mark.text.trim_end());
    format!("#box(width: {}pt, {words})", number(-indent))
}

/// The words of each line that the writer ended.
fn by_row(p: &Para, indent: f64, notes: &[Note]) -> Vec<Vec<String>> {
    let mut spans = p.spans.clone();
    let mark = (p.style == Style::Item && !spans.is_empty()).then(|| spans.remove(0));
    let mut lines: Vec<Vec<Span>> = vec![Vec::new()];
    for sp in spans {
        for (i, text) in sp.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push(Span {
                    text: text.to_string(),
                    ..sp.clone()
                });
            }
        }
    }
    let mut rows: Vec<Vec<String>> = lines.iter().map(|line| words(line, notes)).collect();
    if let (Some(mark), Some(row)) = (mark, rows.first_mut()) {
        let mark = item_mark(&mark, indent);
        match row.first_mut() {
            Some(word) => word.insert_str(0, &mark),
            None => row.push(mark),
        }
    }
    rows
}

fn span(sp: &Span, notes: &[Note], s: &mut String) {
    if let Some(n) = sp.note {
        s.push_str("#footnote[");
        for (i, para) in notes.get(n - 1).into_iter().flatten().enumerate() {
            if i > 0 {
                s.push_str("#parbreak()");
            }
            for sp in para {
                span(sp, &[], s);
            }
        }
        s.push(']');
        return;
    }
    for (i, line) in sp.text.split('\n').enumerate() {
        if i > 0 {
            s.push_str("#linebreak()");
        }
        if line.is_empty() {
            continue;
        }
        let mut words = typst_string(line);
        if sp.italic || sp.bold {
            words = format!(
                "text({}{}{words})",
                if sp.italic { "style: \"italic\", " } else { "" },
                if sp.bold { "weight: \"bold\", " } else { "" },
            );
        }
        if sp.small {
            words = format!("caps({words})");
        }
        s.push('#');
        s.push_str(&words);
    }
}

/// The spans word by word, without the spaces between them. What stands right
/// after a word (a note, a comma in italics) stays with it.
fn words(spans: &[Span], notes: &[Note]) -> Vec<String> {
    let mut out: Vec<String> = vec![String::new()];
    let mut ended = false;
    for sp in spans {
        let pieces: Vec<&str> = if sp.note.is_some() {
            vec![""]
        } else {
            sp.text.split_inclusive([' ', '\n']).collect()
        };
        for piece in pieces {
            if ended {
                out.push(String::new());
            }
            let one = Span {
                text: piece.trim_end_matches(' ').to_string(),
                ..sp.clone()
            };
            if let Some(word) = out.last_mut() {
                span(&one, notes, word);
            }
            ended = piece.ends_with([' ', '\n']);
        }
    }
    out.retain(|w| !w.is_empty());
    out
}
