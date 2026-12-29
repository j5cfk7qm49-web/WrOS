//! Paragraphs with a note in them, for the pages that Typst makes.
//!
//! A note has to start on the page of its number, and Typst sees to that line by
//! line, but only in a paragraph that stands on the page by itself. In a block it
//! gives the note all the room under the line with the number, and the note stays
//! behind when that line moves to the next page. The same happens to a line that is
//! kept together with the ones after it. A paragraph in a block can even lose a
//! line when a long note takes up the whole of the next page. So words stand on the
//! page without a block, and one with a note goes line by line.

/// A space before the end of a line would keep it from the edge, so the words come
/// without theirs.
///
/// `alone`: a paragraph whose lines needn't stay together. `by-line`: words of
/// which each line is put on the page by itself, for one with room on both sides.
/// `kept`: a heading with a note, and room under it for lines of what follows.
pub(crate) const HELPERS: &str = r##"#let alone(it) = { set text(costs: (widow: 0%, orphan: 0%)); it }
#let by-line(rows, first, room, end, put) = context {
  for (at, words) in rows.enumerate() {
    let from = 0
    while from < words.len() {
      let start = at == 0 and from == 0
      let wide = if start { first } else { room }
      let to = from + 1
      while to < words.len() {
        let more = words.slice(from, to + 1).join([ ])
        if measure(width: wide, par(more)).height > measure(more).height + 0.1pt { break }
        to += 1
      }
      put(words.slice(from, to).join([ ]) + if to < words.len() { end }, start)
      from = to
    }
  }
}
#let kept(above, room, it) = {
  block(width: 100%, above: above, breakable: false, it + v(room))
  v(-room)
}
"##;

/// `rows` as Typst takes them: each a list of words, with a line of its own where
/// there are none.
pub(crate) fn rows(rows: &[Vec<String>]) -> String {
    let mut s = String::from("(");
    for words in rows {
        s.push('(');
        for word in words {
            s.push('[');
            s.push_str(word);
            s.push_str("],");
        }
        if words.is_empty() {
            s.push_str("[~],");
        }
        s.push_str("),");
    }
    s.push(')');
    s
}
