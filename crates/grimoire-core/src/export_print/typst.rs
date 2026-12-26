//! The paperback as Typst, for its PDF: the same sections, paragraphs and looks as the
//! Word file, with nothing but Typst needed to print them.

use super::{
    Heads, Layout, Note, Para, Print, Section, Span, Start, Style, lang_country, look, margins,
    split_cap,
};
use crate::export::{Book, typst_string};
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
#let drop(cap, words) = layout(size => {
  let first = tall("H")
  let letter = text(size: 1em * ((line + first) / tall(cap)), top-edge: "cap-height", bottom-edge: "baseline", cap)
  let wide = measure(letter).width + 0.04in
  let room = size.width - wide
  let n = 0
  while n < words.len() {
    let more = words.slice(0, n + 1).join()
    if measure(width: room, more).height > 2 * line + 0.1pt { break }
    n += 1
  }
  let beside = words.slice(0, n).join()
  let rest = words.slice(n)
  grid(
    columns: (wide, room),
    rows: 2 * line,
    place(top + left, dy: line - FEET - first, letter),
    if rest.len() > 0 { beside + linebreak(justify: true) } else { beside },
  )
  rest.join()
})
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
         #let small = {}pt\n#let line = {}pt\n#let left-head = {author}\n#let right-head = {title}\n",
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
        size = number(layout.size),
    );
    s.push_str(if face.small_caps {
        "#let caps(it) = smallcaps(it)\n"
    } else {
        MADE_CAPS
    });
    s.push_str(&HELPERS.replace("FEET", &format!("{FEET}em.to-absolute()")));
    for style in Style::ALL {
        s.push_str(&style_of(style, layout));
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

/// `#let sBody(above, below, it) = …`
fn style_of(style: Style, l: &Layout) -> String {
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
    format!(
        "#let s{}(above, below, it) = block(width: 100%, sticky: {}, above: above, below: below, \
         inset: (left: {}pt, right: {}pt), {{ {set}; {par} }})\n",
        style.id(),
        k.keep_next,
        number(k.margin_lr + k.indent.min(0.0)),
        number(k.margin_lr),
    )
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
    let _ = write!(
        s,
        "#s{}({}pt, {}pt)[",
        p.style.id(),
        number(above),
        number(below)
    );
    if p.drop
        && let Some((cap, rest)) = split_cap(&p.spans)
    {
        let _ = write!(s, "#drop({}, (", typst_string(&cap));
        for word in words(&rest, notes) {
            let _ = write!(s, "[{word}],");
        }
        s.push_str("))");
    } else {
        let mut spans = &p.spans[..];
        if p.style == Style::Item
            && let Some((mark, rest)) = spans.split_first()
        {
            // The words line up after it.
            let _ = write!(
                s,
                "#box(width: {}pt, {})",
                number(-k.indent),
                typst_string(mark.text.trim_end())
            );
            spans = rest;
        }
        for sp in spans {
            span(sp, notes, s);
        }
    }
    s.push_str("]\n");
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

/// The spans word by word, each with the space after it. What stands right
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
                text: piece.to_string(),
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
