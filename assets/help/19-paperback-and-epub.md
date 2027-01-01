# Paperback & EPUB

The same book compiles for readers as well as agents. Both come from *Export…*, and both go through the same compile as the manuscript: no empty chapters, curly quotes and real dashes, TKs listed first.

## Paperback

Tick **Paperback** in the export box; `←` `→` on its row choose the page size: 5×8, 5.25×8, 5.5×8.5 or 6×9 inches.

- Mirrored margins, with the inside margin KDP asks for at the book's page count.
- The author's name on left-hand pages and the title on right-hand ones, none on chapter openings.
- Every chapter opens on a right-hand page, a third of the way down, with a small-caps lead-in (or a drop cap).
- Justified, hyphenated text; an ornament between scenes; a title page and a copyright page.

You get a Word file and a print-ready PDF. If the font you chose isn't on this laptop, WrOS chooses a substitute for the PDF. If checking fonts takes too long, WrOS uses its built-in font. The export box tells you which font it used. The Word file still asks for yours.

WrOS includes Typst. On other installations, LibreOffice can make the paperback PDF if Typst is missing. It picks its own substitute for a font that isn't there, and WrOS can't tell you which.

*Paperback look…* (in the export box, in *Settings › Writing › Manuscript* and in `Ctrl-K`) sets the page size, the font, the size of the text, what stands between scenes, and whether a chapter opens with small capitals or one big first letter. `Esc` saves. If saving fails, press `Esc` again to discard the changes. Export keeps the size you picked there.

## EPUB

For phones, tablets and e-readers. It gets a contents page, as Kindle and others ask for.

*Ebook details…* (in the export box, in *Settings › Writing › Manuscript* and in `Ctrl-K`) holds what a shop asks about the ebook. Any row can stay empty, and `Esc` saves.

Publication and author settings go into the project timeline if it is on. If Drive sync is on, it picks up the saved settings after a pause.

- **Cover**: type where the picture is. If the picture is outside the project, WrOS copies it in. An existing file keeps its name and its contents. If WrOS cannot check the cover's new name, it shows an error. You can also put a `cover.jpg` or a `cover.png` there yourself.
- **Description**: the words for the back of the book. Paste them from anywhere.
- **Subjects**, with commas between them, the **series** and the book's number in it. Enter a number or clear the field. If the number is invalid, the form stays open.
- **Publisher**, **ISBN** (if there's a slip in the digits, the box says so), and the day it's **published**. A year alone is fine.
- **Rights** and **language**.

If WrOS makes a copyright page, it takes the rights, ISBN and publisher from here. If you supply your own paperback front matter, add these details to your copyright page yourself.

## Front and back matter

The **Front Matter** section holds pages that go before the story (a title page, copyright, dedication) in folders for each edition: *Manuscript Format*, *Paperback* and *Ebook*. **Back Matter** holds pages after it (Acknowledgements, About the Author, Also By) in *Paperback* and *Ebook* folders. A page loose in the section goes into every edition, and a page marked `compile: false` stays out until you're ready.
