# RC37: the editor

**Draft: not yet approved by the owner.** Decided by the owner: typing on the page is in RC37; the editor opens in clean text;
formatting shows while typing, with a setting to turn it off; headings while typing are bold and colour by default, with big letters
and a book font as options; `Enter` starts a paragraph and `Shift-Enter` a line; scenes stay; Typst makes the PDFs; the page is for
the desk and the console has text only. How it is built, and everything marked *proposal*, is new here.

## Three ways to look at one text

| View | What it is |
|---|---|
| **Clean text** (default) | The page as now, with the marks out of sight: italics are italic, a heading is bold and in the accent, a citation reads *(Rao 42)*, a note to yourself is quiet |
| **Source** | The scene as Typst, coloured, with what Typst can't read named under it |
| **Page** | The chapter as it will print. You can type on it |

They share one text, one cursor and one Undo. What is saved stays the working text of the storage slice, so spelling, search, history,
exports and RC36 go on working.

## Clean text

`grimoire_core::clean` reads a line into *cells*: what each letter is, how it looks, and which signs in the line belong to it. A mark
takes no room. A citation, a footnote number or a picture is one cell however long it is written.

- **Where the cursor stands.** Marks are stepped over. At the edge of italics the cursor belongs to the letter before it, so what you
  type goes on as it was. `Ctrl-I` there turns it off. A paragraph's end is outside its marks, as today.
- **Every change keeps the marks whole.** WrOS works out which letters, in which look, should be there after the change, and writes the
  line that reads back as exactly that. It prefers the line with the fewest changed signs. If no line can say it, the plain change is
  made and the marks show themselves. So a deletion across the edge of italics can't leave a stray star, and `Enter` inside bold leaves
  two bold halves.
- **Marks you type still work.** `*word*` turns italic when the second star is typed. A star with no partner stays a star.
- `Backspace` after a citation, footnote or picture selects it first, and removes it the second time.

*Settings › Writing › Editor › Formatting while typing: shown / signs.* With *signs* the page is as in RC36. Weighed against showing the
signs on the line you're on: the paragraph would wrap again each time the cursor enters it, and the page view can't do it anyway.

**Differs from the mock-ups:** a scene is still a page of its own. The mock-up's rule with the next scene under it is a proposal; the
page view does show the whole chapter.

## Lines, lists, sides

| You want | In the working text | In Typst |
|---|---|---|
| a new line in the paragraph | `\` at the end of the line | `\` |
| a heading | `# `, `## `, `### ` | `=`, `==`, `===` |
| a quotation, a poem, a letter | `> ` | `#quote(block: true)[…]` |
| a list | `• `, `1. ` | `-`, `1.` |
| a line somebody says | `- ` | `\-` |
| the middle, the right | `{.center} `, `{.right} ` | `#align(center)[…]` |

All of them reach Word, EPUB, the paperback, Markdown and the MLA paper. *Edit › Format ›* and `Ctrl-K` have them all.
`Ctrl-Alt-1` to `3` make a heading and `Ctrl-Alt-0` plain text (*proposal*).

A line that begins with a hyphen is dialogue in many languages, so it isn't a list. A number of four digits isn't one either:
`1984. That was the year` stays a paragraph. A single `\` at the end of a paragraph means nothing and isn't shown or printed.

An essay in MLA used to join lines with no empty line between them. Now each line is a paragraph there too, as on the page and in every
other export.

RC36 opens such a scene and prints the signs of the last row, the dot of a list and the `\` as they stand. Lists and sides aren't read
from Word files yet: a list comes in as its words.

## The page

```
the app ── the chapter as Typst, and where each piece came from ──▶ wros-page (own process: Typst, no files, no network)
        ◀── pages as pictures, and the place of every letter ─────
```

- `grimoire_core::page` writes the chapter out with the look of the export (manuscript, paperback or MLA paper) and keeps a map from
  each piece of Typst to the scene, line and letters it stands for.
- `wros-page` compiles it and answers with the letters' places for the whole chapter, and pictures of the part in view. It has the
  PDF reader's limits: no new files, no network, a memory limit, and it is killed if it doesn't answer. If it dies, the page says so,
  the words are where they were, and it is started again at the next change. It is restarted when it has grown too large.
- **A letter shows at once.** Until the new page comes, WrOS draws what you typed itself, in the page's own letters, at the cursor.
- Typst never fails on half-typed text, because the writer's words go in as letters and not as code.
- What the page can't edit (a table, a formula, code) is a locked block with a dotted edge. `Enter` on it opens Source there.
- Citations and footnotes show as they print. Page numbers, chapter numbers and the running head are guesses until the whole project
  is laid out, and are drawn quieter.

`Ctrl-P` changes between clean text and page (*proposal*). *View › Writing view ›* has the three, and *Page beside*, which is the
same page in a tile of its own and follows the cursor (`Ctrl-Alt-P`, *proposal*). The toolbar of the mock-up is a proposal and isn't
built: the same things are in *Edit › Format ›*.

## Headings while typing

*Settings › Writing › Editor › Headings: bold / big letters / book font.* Bold is the default and is ordinary text. The other two take two
rows, drawn as a picture: the screen font doubled, or a book font from `wros-page`. On the console they are bold.

## PDFs

The paperback and the manuscript are written as Typst from the same model as the Word file, so both have the same words, order, notes
and measures. LibreOffice isn't used any more in WrOS. Outside WrOS, where there is no Typst, it still is.

## Writing in Brain

*Settings › Writing › Editor › Writing in Brain: outline beside / page alone.* Default: beside.

## Order

1. Clean text in the core, then in the app. 2. Lines, lists and sides, with the exports. 3. Source. 4. PDFs from Typst. 5. The page:
seeing, clicking, typing, formatting. 6. The page beside. 7. Writing in Brain. 8. Big headings. 9. Pictures.
Then the details pane in Brain, as its own part.

## To measure on the HP Stream

Time from key to letter, time to a new page in a 2,500- and a 10,000-word chapter, and the helper's memory after an hour. None of it
has been measured there. If a new page takes longer than half a second, the page is laid out in the pauses only.

## Questions for the owner

1. The keys above. 2. A scene with the next one under it in clean text? 3. The toolbar on the page? 4. Whether `*stars*` should go on
turning into italics as you type.
