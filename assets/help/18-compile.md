# Compile: the manuscript

When the project is ready to send, *Export…* in the menu (*Export for readers* in `Ctrl-K`) compiles it into a manuscript in **William Shunn's modern standard manuscript format**, the one agents and editors expect.

## What you get

- **A title page**: your contact block top left, "about 82,000 words" top right (rounded the way publishers expect), the title halfway down, and your byline under it.
- **Every page after it**: Times New Roman 12, double-spaced, one-inch margins, half-inch indents, and `Surname / KEYWORD / page` in the top right corner.
- **Chapters** start a third of the way down a new page; a part shares its first chapter's page. A Prologue or Epilogue keeps its own heading.
- **Scene breaks** are a centred `#`, and the manuscript ends with END. A break you typed inside a scene counts too: `***`, `* * *`, `---`, `#`, `~` or `⁂`, alone on its line.
- **Letters and verses**, the lines that start with `>`, are set in from both sides, here and in every other export. Lines that follow each other stay together, so a poem keeps its lines, and an empty `>` line between them is the gap between two verses.
- **Links** to your notebook come out as their words: `[[Vess]]` is Vess in the book.
- **Stars inside a word** that you'd rather not spell out (`d**n`) stay stars.
- **Typography**: curly quotes and apostrophes, real dashes and ellipses. Your own files stay exactly as you typed them.
- **Nothing half-finished goes out quietly**: empty scenes and chapters are left out, `%% notes %%` are removed, and every TK is listed before anything is written.

## Essay papers and sources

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

## The export dialog

- `↑` `↓` move between rows. `Space` or `Enter` ticks a format or a part.
- **Formats**: Word manuscript, PDF, Paperback, EPUB and Markdown.
- **Include**: which parts go in.
- **How much**: `←` `→` choose the whole project, the first chapters, chapters X–Y, or the first N words (the samples agents ask for) and type the number or range. While the suggested number is untouched, the first character you type replaces it. Once you've changed it, even with `Backspace`, what you type goes on the end. The title page still gives the whole project's word count.
- **Look…** and **Author details…** (below).
- If the text still has TKs, a warning row says how many. It stays at the bottom of the box, however many parts you have. Press `x` again to export anyway. To find them, press `Esc` to close the box, then `Ctrl-T` on the writing desk.
- `p` reviews the loaded source selected by these formats, parts and sample.
  It checks footnotes, public TK/TODO/FIXME markers, links, local assets, covers,
  unclosed %% notes, continuity and revision notes. It does not write export
  files, render pages or fetch external resources. Up/Down, Page Up/Down and
  Home/End scroll; Esc returns to the export settings. Reopen the review after
  changing the source. It inspects at most 512 scenes,
  16 MiB total, 2 MiB and 8,192 footnote markers per scene, and 512 findings; an exceeded limit
  refuses the review instead of displaying a partial report.
- `x` (or `Enter` on the Export button) exports into the project's `exports/` folder. Files are named the way agents ask: `Surname_Title_Manuscript.docx`.
- After exporting, `o` opens the exports folder in the file manager.
- Each export makes its files new. If you or an editor wrote in the last one (comments in the Word file, say), that one stays too: it gets the day it was changed in its name, and the new one goes beside it.
- A sample, or a choice of parts, gets a file name of its own in every format, so it never takes the place of the whole project's file.
- Export stops if a scene can't be read, and names it. If a scene is in an older text encoding, convert it to UTF-8 first.

## Look…

The manuscript's format, also in *Settings › Writing › Manuscript › Manuscript look…*: **Modern** (Times) or **Classic** (Courier, underlined italics, straight quotes), US Letter or A4, double or 1.5 spacing, the chapter heading style (Chapter One, CHAPTER ONE, Chapter 1, 1, or the chapter's title), first paragraphs indented or flush, END / THE END / nothing, how a spaced hyphen is set, and the header keyword. `↑` `↓` choose, `←` `→` change, `Esc` saves.

## Author details…

Your byline (pen name), legal name, address, phone, email and an agent's details if you have one, for the title page. Saved in the project's `project.toml`. Until they're filled in, the export dialog says so. If saving would alter unrelated settings or hits an ambiguous header-like line inside a multiline string, WrOS refuses and leaves the file unchanged.

## PDF

A PDF is made with **LibreOffice** (free, from libreoffice.org). Without it, export makes the Word file and says how to get LibreOffice; Word can also save the file as a PDF.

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
