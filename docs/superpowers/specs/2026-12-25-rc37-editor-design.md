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

A line typed with a hyphen first can be dialogue, so it stays as written. With formatting shown, one line
pasted alone on an empty line is read as Markdown: `- eggs` becomes an item. A numbered list starts with `1. `.
Only the next number continues it. Ordinary paragraphs, pictures and quotations can stand between items.
A heading, a scene break or the start of a scene starts the count afresh. The number of digits does not matter.
`24. December was cold` and `1984. That was the year` stay paragraphs wherever they do not continue a list.
*Format › Numbered list* continues the paragraph just above if it is an item. Otherwise it starts at 1.
As items are edited, the list counts on and numbers in ordinary text stay as written. A single `\` at the end
of a paragraph means nothing and isn't shown or printed.

An essay in MLA used to join lines with no empty line between them. Now each line is a paragraph there too, as on the page and in every
other export.

RC36 opens such a scene and prints the signs of the last row, the dot of a list and the `\` as they stand.
Word imports keep the numbers in the file, even for lists that start above 1. Word alignment comes in as ordinary paragraphs.

## The page

```
the app ── the chapter as Typst, and where each piece came from ──▶ wros-page (own process: Typst, no files, no network)
        ◀── pages as pictures, and the place of every letter ─────
```

- `grimoire_core::export::page` writes the chapter out with the look of the manuscript or the MLA paper and keeps a map from
  each piece of Typst to the scene, line and letters it stands for.
- `wros-page` compiles it and answers with the letters' places for the whole chapter, and pictures of the part in view. It has the
  PDF reader's limits: no new files, no network, a memory limit, and it is killed if it doesn't answer. If it dies, the page says so,
  the words are where they were, and it is started again at the next change. It is restarted when it has grown too large.
- **A letter shows at once.** Until the new page comes, WrOS draws what you typed itself, in the page's own letters, at the cursor.
- Typst never fails on half-typed text, because the writer's words go in as letters and not as code.
- What the page can't edit (a table, a formula, code) is a locked block with a dotted edge. `Enter` on it opens Source there.
- Citations and footnotes show as they print. A footnote that is missing or named twice shows `*`. Page numbers are guessed, at 270
  words a page, because only this chapter is laid out.

**What the page doesn't do yet:** the paperback's look; spelling underlines; a selection past the end of its scene. Notes to yourself
are grey on it, and an empty line shows only where the cursor is. While a box is up over the page, the text shows behind it.

`Ctrl-P` changes between clean text and page (*proposal*). *View › Writing view ›* has the three, and *Page beside*, which is the
same page at the side of the text and follows the cursor (`Ctrl-Alt-P`, *proposal*). The toolbar of the mock-up is a proposal and isn't
built: the same things are in *Edit › Format ›*.

## Headings while typing

*Settings › Writing › Editor › Headings while typing: bold / big letters / the book's font.* Bold is the default and is ordinary text.
The other two take two rows for a large heading, drawn as a picture: the screen font doubled, or a book font from `wros-page`. Small
headings stay bold. On the console, and while the signs show, they are all bold.

## Pictures

A picture is a line of its own, `![words](pictures/map.png)`, as RC36 and other Markdown programs know it. The file is a JPEG or a PNG in
the project. RC36 prints the line as it stands.

- *Edit › Format › Insert picture…* copies the file into `pictures/` and puts the line in after the paragraph, as one Undo. Nothing there is
  overwritten, and the same file twice is one copy. Taking the line out leaves the copy.
- In clean text on the desk the picture lies under its words, over empty rows that belong to the line: at most 14 rows and the width of
  the page. The cursor steps over them. The app hands the file's bytes to `wros-page`, which decodes them, so a broken
  picture can't hurt the app and the helper opens no files of the project.
- Every export with pages prints it at 150 dots to the inch, never wider than the text or higher than 70% of the page, turned as the
  camera says. An EPUB leaves its size to the reader, up to the screen, and Markdown only names the file.
  In an MLA paper it is *Fig. 1* and on. A picture that is gone or unreadable stops the export, and the preflight names it first.
- On the page and in the text, one that is gone, or has over 24 million dots, shows as its words.
- The plain Typst copies show the words only.

## PDFs

The paperback and the manuscript are written as Typst from the same model as the Word file, so both have the same words, order, notes
and measures. LibreOffice is only a fallback where Typst is missing. WrOS ships with Typst.

## Writing in Brain

*Settings › Writing › Editor › Outline while writing: beside the page / only when you go to it.* Default: beside. This is the project's
outline in Write. The project isn't a page of the Brain's own outline, as the mock-ups draw it: that is a proposal.

## The details beside the outline

The owner's pick of 2026-12-11: a side pane, and the outline never shifts. In Outline, `i` opens it. It has the note's source, fields,
tags, links, backlinks and other places, and follows the chosen row. A section with nothing in it isn't there.

| Mock-up (`b2-inspector`) | Built | Why |
|---|---|---|
| `Tab` goes into the details | A number before each thing that opens, and the mouse | `Tab` sets a note in, and has to go on doing so with the pane open |
| A scene with status, POV and word target | Notes, sources, pages and cards | A project isn't in the Brain's outline. A scene has its own box, *Scene details…* |
| Values changed in the pane | `f`, `#`, `@` and *Types and fields*, as before | One way to change each thing |

The pane needs a window 104 columns wide (the HP Stream has 170). Below that, and beside Write, `i` shows the details in place of the
list, as in RC36. Whether it was open isn't remembered when WrOS closes. The peek drawer and the import table stay out of RC37.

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
