# Footnotes in exports

A footnote is written as Markdown in the scene: a mark in the text and its note further
down. Exports turn it into the real thing for each format. The scene file is never
changed.

| Export | What a note becomes |
|---|---|
| Word, manuscript and paperback | A real Word footnote, at the foot of its page |
| PDF, manuscript and paperback | A footnote at the foot of its page, set by Typst |
| EPUB | A numbered link to the note, and a link back |
| Markdown | The same marks as in the scene |

## Rules for every format

- Each mark gets the next number. Two marks for one note repeat the note.
- Names of notes belong to their scene. The same name in two scenes is two notes.
- A note can have several paragraphs, emphasis, code, headings and quotations. A link is
  printed as text with its address, and nothing is fetched.
- Private notes (`%% … %%`) never appear.
- A scene without footnotes goes through the ordinary export.

## What stops an export

WrOS refuses before it writes anything, and says which scene:

- a mark without its note, a note without a mark, or two notes with one name
- an empty note, or a note inside a note
- a list, a table or raw HTML where the format can't set it in a scene with footnotes
- more than 2 MiB of text or 8,192 marks in a scene, 64 KiB in one note, 4,096 notes, or
  16 MiB of notes altogether

**Export for readers** shows these first, with `p` for the review.

## In an EPUB

Notes use `epub:type="footnote"` and `role="doc-footnote"`, with names that a screen
reader can say. See
[W3C EPUB structural semantics](https://www.w3.org/TR/epub-ssv-11/#notes-and-annotations)
and [DPUB-ARIA](https://www.w3.org/TR/dpub-aria-1.1/#doc-backlink). Reading programs still
differ in how they show a note.

## Tests

`crates/grimoire-core/src/footnotes.rs` has the rules. `test_epub_footnotes.py` gives the
EPUB to EPUBCheck. `test_docx_footnotes_render.py` lays the Word file out with LibreOffice
and checks where each note lands, also a note that runs over to the next page. Both run in
`app-suite`. LibreOffice, Java and EPUBCheck are for the tests only.

How this was built, with its Debian results, is in the archive:
[manuscript](archive/MANUSCRIPT_FOOTNOTES.md), [EPUB](archive/EPUB_FOOTNOTES.md).
