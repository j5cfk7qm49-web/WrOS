// What the words in WrOS's plain copies mean. WrOS writes this file: change
// the look of the copies here if you like, WrOS makes its own books itself.

#let scene(id) = none
#let scene-break(sign) = align(center, if sign.trim() == "" { sym.ast.triple } else { sign })
#let note(body) = none
#let open-note(body) = none
#let dash(n) = "-" * n
#let to(target, ..words) = words.pos().at(0, default: target)
#let footnote-mark(label) = super(label)
#let footnote-text(label, body) = block(super(label) + [ ] + body)
#let cites(what) = [(#what.replace("@", ""))]
#let picture(file, words) = emph(if words == "" { file } else { words })
#let md(words) = words

#let wros(body) = {
  show ref: it => {
    let key = str(it.target)
    if it.supplement == auto { [(#key)] } else { [(#key #it.supplement)] }
  }
  body
}
