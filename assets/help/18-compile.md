# Compile: the manuscript

If another program changes an export before WrOS can save over it, WrOS keeps those changes. For a changed PDF, look beside the new export for a copy marked with the date it changed. If WrOS can't save an export, it says so.

When the project is ready to send, *Export…* in the menu (*Export for readers* in `Ctrl-K`) compiles it into a manuscript in **William Shunn's modern standard manuscript format**, the one agents and editors expect.

## What you get

- **A title page**: your contact block top left, "about 82,000 words" top right (rounded the way publishers expect), the title halfway down, and your byline under it.
- **Every page after it**: Times New Roman 12, double-spaced, one-inch margins, half-inch indents, and `Surname / KEYWORD / page` in the top right corner.
- **Chapters** start a third of the way down a new page; a part shares its first chapter's page. A Prologue or Epilogue keeps its own heading.
- **Scene breaks** are a centred `#`, and the manuscript ends with END. A break you typed inside a scene counts too: `***`, `* * *`, `---`, `#`, `~` or `⁂`, alone on its line. An empty heading adds no break.
- **Letters and verses**, the lines that start with `>`, are set in from both sides, here and in every other export. Lines that follow each other stay together, so a poem keeps its lines, and an empty `>` line between them is the gap between two verses.
- **Links** to your notebook come out as their words: `[[Vess]]` is Vess in the book.
- **Stars inside a word** that you'd rather not spell out (`d**n`) stay stars.
- **Typography**: curly quotes and apostrophes, real dashes and ellipses. Your own files stay exactly as you typed them.
- **Nothing half-finished goes out quietly**: empty scenes and chapters are left out, `%% notes %%` are removed, and every TK is listed before anything is written.

- WrOS needs to read all the chapters to count words and number chapters, even if you export just one part.
- In an MLA paper, a picture can stand on its own line in a quotation. Code in a footnote keeps its signs. Markdown keeps code in quotations as you wrote it.
- On the editable MLA page, the paper details and title appear at the start of the paper.
- A picture written as an example inside a closed Markdown code fence stays text. You can use the same picture more than once outside the fence, including in Word.
- An unfinished code fence stays as text in the Markdown copy. Pictures after it still show.
- In a scene with footnotes, code keeps its backslashes and signs such as `{.right}`. In Word and MLA papers, a list item keeps its hyphen before the first word, code, link or note number.
- A picture from another app written as `(![[map.png]])` keeps its brackets.

## Essay papers and sources

In an MLA paper, a picture can stand alone in a quotation or after an alignment sign. The Markdown copy points back to the picture in the project. A list inside a quotation keeps its indentation in Markdown.

The page shows pictures in footnotes without a figure number. Figure numbers also skip examples in blocks of source.

Essay projects start with the **MLA 9 paper** layout. In Export, open
**Paper details…** to enter your name, running surname, instructor, course and
date. The project title appears above the body. A novel or other project can
also choose this layout in the same form. **File › MLA 9 paper details…**
opens it from the desk.

Use **Tools › Notes › Add a source…** or **Import sources…** to add references.
Import accepts BibTeX and CSL-JSON and shows a preview before saving. **Project
sources…** opens the list for editing. Source metadata lives in `sources.json`
beside the manuscript and travels with the project.

**Tools › Notes › Project sources timeline…** previews a saved source list
and shows any citation keys it would leave without a source.
**Tools › Notes › Resolve source conflict…** lets you choose which record to
keep when both this desk and Google Drive changed the same source.

Type `@` at the start of a word to pick a source. Type `@@` for a literal at
sign. Project and Commonplace matches appear first, followed by **Catalogue** rows.
On the graphical desk the list opens over all your views, so it has room.
Search by title, author, ISBN or DOI. To look up a web page, paste its HTTPS
address or type it and press Enter. If the address has a user name or
password before the @ (`https://name:secret@…`), take that part out first.
WrOS won't send it, and says so. That check only covers the part before the
@. A user name or password later in the address, such as
`?username=…&password=…`, is sent as typed, so take those out too. Use `↑`
and `↓` to select a row, or press `→` on a catalogue book to see its
editions. Press Enter to pick the source. You can also search from the top
of **Add a source** to fill in the form.

The page step shows the source's Works Cited entry under its key. Press `e`
to edit the source details. Saving takes you back to the page step, where you
can enter a page if needed: one page (194), a range (12–14), or pages that
aren't next to each other with a comma between them (54, 56), which MLA writes as
(Freud 54, 56). Tab moves to **Author named in my sentence**
and **Add another source**. If a source has no author, its title stays in the
citation even when you select **Author named in my sentence**. Enter inserts the
citation and Esc cancels. One Undo removes the inserted citation.

For a book you cite by chapter, or a printed page label that isn't a plain page number, type a private note right after the citation, with nothing between them: `[@rao2023]%%wros-locator v1 ch. 3%%` cites chapter 3, `[@rao2023]%%wros-locator v1 ch. "Part *One*"%%` cites a chapter by name, and `[@rao2023]%%wros-locator v1 page "xii"%%` cites a page label exactly as printed. Put a name or label in double quotes, and write `\u0025` for a percent sign. Keep labels on one line, up to 64 bytes. Word and PDF show the locator in the citation. If you go back to rc35, the ordinary citation and Works Cited still appear. The chapter or literal page label appears again when you export on rc36. The note works only straight after a citation that has no page of its own, and only in plain prose, not inside code, a link or an image. A note anywhere else is left out like any other `%% note %%`. Markdown export removes these notes like all private notes.

Word and PDF check the citation in the prose that's left after private
notes are removed. Keep the whole citation together in your draft.

The **Catalogue** header shows whether online search is on. To turn it off,
open **Settings › Writing › Manuscript** and toggle **Search catalogues online
from @ and Add a source**. Project and Commonplace sources remain available offline.

Press `p` in Export to check citation keys and paper details before writing Word
or PDF. MLA export formats the citations and adds Works Cited when the paper
cites sources. When two entries in a row have the same author, the second uses
three hyphens (`---.`) in place of the name, as MLA 9 does. Word uses Times New Roman. Typst embeds
Liberation Serif in the PDF. The Markdown export preserves written markers
such as `[@baron, p. 194]`.

## The export box

`↑` `↓` move, a click picks, and `Space` ticks. The box reads from top to bottom:

- **What to make**: a Word document, a PDF, a paperback, an ebook (EPUB) or Markdown. Tick as many as you like. An MLA paper goes out as Word, PDF or Markdown, so leave the other two unticked for one. `←` `→` on the paperback's row choose its page size.
- **What goes in**: each part can stay in or out. On **How much**, `←` `→` choose the whole project, the first chapters, chapters 1-3 or the first 10,000 words (the samples agents ask for). Type a number to change it. The first character you type takes the place of the suggested number. Press `Backspace` first to add to it instead. The title page still gives the whole project's word count.
- **How it looks**: five boxes, and what you pick in them is kept with the project. *Manuscript look…* and *Author details…* are below, *Paperback look…* and *Ebook details…* are in *Paperback & EPUB*, and *Paper details…* is above.
- `x` exports from any row. So does `Enter` on the **Export** button, which says what it's about to make.

If there's still a TK in the text, you see it before anything is written: `x` exports anyway, and `t` takes you to the list of them.

`p` is a preflight: it looks through what you've picked before you make anything. It checks footnotes, public TK/TODO/FIXME markers, links, pictures and covers in the project, unclosed `%% notes`, continuity and revision notes. It doesn't write files, lay out pages or go online. `↑` `↓`, `Page Up`, `Page Down`, `Home` and `End` scroll, and `Esc` goes back to the box. Open it again after you change the text. It looks at up to 512 scenes and 16 MiB in all, with 2 MiB and 8,192 footnote markers a scene, and lists up to 512 things. Past any of those it says so instead of showing you half.

The files go in the project's `exports/` folder, named the way agents ask: `Surname_Title_Manuscript.docx`. When it's done, use the arrow keys to read all the results. Press `o` to open that folder. Clicking a file opens the folder too.

Each export makes its files new. If you or an editor wrote in the last one (comments in the Word file, say), that one stays too: it gets the day it was changed in its name, and the new one goes beside it.

A manuscript sample or choice of parts gets a file name of its own. An MLA sample uses the same name as the full paper. To keep both, copy the first export out of the project's exports folder before making the second. Export stops if a scene can't be read, and names it. If a scene is in an older text encoding, convert it to UTF-8 first.

## Manuscript look…

Also in *Settings › Writing › Manuscript* and `Ctrl-K`. **Modern** (Times) or **Classic** (Courier, underlined italics, straight quotes), US Letter or A4, double or 1.5 spacing, the chapter headings (Chapter One, CHAPTER ONE, Chapter 1, 1, or the chapter's title), first paragraphs indented or flush, END / THE END / nothing, what a spaced hyphen turns into, and the word at the top of each page. The editable page follows the spaced hyphen setting in Modern and shows straight quotes and typewriter dashes in Classic. `↑` `↓` go from row to row, `←` `→` change one, and each row says what it's for. `Esc` saves.

The header keyword is typed or pasted. Leave it empty and it's the title's first real word.

## Author details…

Also in *Settings › Writing › Manuscript* and `Ctrl-K`: your byline (a pen name is fine), your legal name, address, phone, email, and your agent if you have one. They go on the title page. `Enter` goes to the next row, and `Esc` saves. Rows you leave alone keep their spacing. Until there's a name, and an email or a phone number, the export box says so.

These boxes write to the project's `project.toml` and change only the lines they need to. If that file has a mistake in it, WrOS says which line, leaves the file alone and keeps your box open. A second `Esc` closes it without saving. If a save fails, finish with the settings box before leaving the project.

## PDF

Wait for a PDF to finish before starting another export. Its result stays with the export that made it.

Tick **PDF** for a copy ready to print or send. Page breaks can differ from Word. WrOS includes Typst, so there's nothing to install.

On other installations, a manuscript PDF needs Typst and its fonts or LibreOffice. An MLA paper needs Typst and Liberation Serif. For Typst, set `WROS_MLA_FONT_DIR` to the folder with `LiberationSerif-Regular.ttf` in it. Without the tools for a PDF you can still make a Word file.

A long project can take a minute on a small laptop, and you can go on writing meanwhile. The classic format is set in Liberation Mono and the modern one in Liberation Serif, which are as wide as Courier New and Times New Roman. If some of your words can't be put on its pages, WrOS makes no PDF and says so. The Word file still has them all.

A picture takes its own paragraph. If you type a picture example in the middle of a paragraph, it stays as text. Put footnotes about a picture in the text below it.

From the command line: `grimoire export --docx --pdf --chapters 1-3` (or `--words 10000`, `--parts 1,3`, `--epub`, `--md`).

## EPUB footnotes

EPUB exports public scene footnotes as numbered links with a return link in
each note. Definitions stay local to their scene, including front/back matter;
repeated references repeat the definition. Note paragraphs, emphasis and code
are retained. Link targets appear as exact readable text. No resource is fetched.
Missing, duplicate, uncited, empty or nested notes and unsupported lists, images,
tables or raw HTML refuse export before any companion files are written.
Your original Markdown/YAML and Undo are preserved. The limits match the
manuscript notes documented in **Notes and TKs**. The paperback sets them at the
foot of each page.
EPUB-only output does not complete the Word/PDF exercise in lesson 34.
