# Read a PDF

Open **read** from the view tiles or Ctrl-K. On the graphical desk, you
can also press Super+2. In Library, press Enter on a work and then on its
edition. If the edition holds more than one attachment, choose by format
and filename and press Enter. The chooser marks audio files as unavailable.
To attach a local PDF, choose an edition, press M and enter the full path.

## Move through a PDF

The reader shows one file page at a time in **Fitted text**. Press Left
or Right, or [ and ], to turn pages. Up and Down scroll within the page.
Page Up and Page Down scroll a screen. Home and End go to the first and
last lines of the page.

Press g for **Go to page…**. Enter a number to go to that file page,
counting from 1. You can also enter a PDF page label such as `iv`. For a
numeric PDF label, type `label:` before it, as in `label:12`. Use the
capitalization shown in the reader. If several file pages share a label,
choose one with the arrows and press Enter. Esc cancels the lookup or
closes the list.

The file page counts from the first page in the PDF. The **PDF page
label**, when supplied by the file, can differ from the number printed
on the page.

## Find in a PDF

Press Ctrl-F for **Find in book…**. Type a phrase and press Enter to
search the PDF, starting on the current page and continuing through the
rest in order. Partial results appear as pages finish, showing the file
page, any PDF page label and a short snippet. Use the arrows and Enter
to jump to a match. Outside the box, press n and Shift-N to step through
matches. Esc cancels a running search or closes the box.

Search matches words broken by a line-end hyphen whether you type the
hyphen or leave it out. Ordinary hyphens inside a line stay literal.
When pages have no usable text, search reports how many it skipped.

## Select and copy text

Press v to place the reading caret on the current page. Use the arrows,
Home and End to move it, and hold Shift with an arrow to select text.
Selections stay on one page. Press Ctrl-C to copy the selected words.
Copy keeps visible line-end hyphens and joins the broken word. Press Esc
to clear the selection.

## Pages without usable text

Fitted text shows the available words. Columns, tables, vertical text
and figures can lose their layout, and the status line tells you when
reading order is uncertain. A page can be blank, appear to be a scan, or
contain content the reader cannot turn into text. You can still turn
pages and bookmark those pages. Password-protected PDFs show an
encrypted-file message. Press Esc to go back to the edition.

## Keep your place

The PDF reopens on the last file page you read on this laptop. Press
Shift-B to add a named bookmark. Press b for **Bookmarks**, then select
a bookmark and press Enter to jump to its page, e to rename it or Delete
to remove it. Enter confirms removal. Esc backs out of a box or leaves
the PDF. F1 opens this help from the reader and its boxes.

Your place and bookmarks follow the same PDF bytes, even if the
attachment has a different name. See *On disk* for where WrOS keeps
them.

When you attach a PDF in Library, WrOS files a readable copy under
`Books/<Author>/<Title>.pdf` alongside the backup link in `files/`. If you
edit the edition details later, Library shows the new filename before saving
so you can confirm or cancel.
## Original page on the graphical desk

On the graphical desk, a PDF opens in **Original page**, fitted to the pane.
In Foot and on the text console, it opens in **Fitted text**. Press o to switch
between **Original page** and **Fitted text**. WrOS remembers your graphical
choice per PDF on this laptop, and a terminal visit leaves it alone.

In **Original page**, press + or = to zoom in, - to zoom out, and 0 to fit the
page back to the pane. When zoomed in, the arrow keys, Page Up, Page Down, Home,
End and the scroll wheel pan across the page. Press [ and ] to turn file pages
at any zoom level.

Drag with the pointer on **Original page** to select text, or press v and hold
Shift with an arrow key to select by keyboard in either view. Press y or Ctrl-C
to copy the selection. Switching views keeps your page and selection, and Esc
clears a selection before leaving the PDF.
## Review details before saving

When you attach or import a PDF or audio file, WrOS stages a copy and
opens a review screen before saving it to Library. Nothing is saved until
you press **S** to save. Press **Esc** to cancel without keeping the file.

For a PDF, WrOS reads local PDF Info and XMP tags offline first. Each
field shows where its value came from, such as PDF Info, XMP or the
filename. If PDF Info and XMP disagree on a field, select it and press
**Tab** to switch between them. Press **Enter** on any field to edit it.
The PDF creation date is shown for reference and is not treated as the
publication date.

If a PDF is password-protected, damaged or appears to be image-only,
review warns you before saving. Password-protected and damaged PDFs need
**K** (**Keep file**) before **S** will save them.

To fill missing details from online catalogues, press **L** for
**Look up details…**. WrOS shows the provider (Crossref for DOIs, Open
Library for ISBNs or title searches) and the exact query before making
any network request. It never sends the file, its path or its hash.
Press **Enter** to run the lookup, and **C** to pick from matching
candidates or editions. Your typed fields are never overwritten.
## Save highlights and notes to Brain

Press v to place the reading caret on the current page. Use the arrows to
move it and Shift with an arrow to select words within the page. Press Esc
to clear the selection.

With text selected, press h for **Save highlight to Brain**. Press n for
**Add note to Brain…** with a selection or on the current page without one.
Review the note, quote, title, author and PDF page label, then press Tab to
move between fields and Enter or Ctrl-S to save. If a word broke across a
line with a discretionary hyphen, press Ctrl-H to remove or keep it.

Saved notes keep a normal Brain link to the work and show as marks on the
page. In Outline, press Shift-O for **Open source** to jump back to the page
and selection, or Shift-E to edit the displayed details without moving the
link. If the file is missing or its bytes changed, your note and quote stay
readable. When bytes changed, press Shift-R in Outline to choose a new page
and confirm reattach.

## Quote and cite a page

With text selected, press q for **Quote into draft…**. On any page, press c
for **Cite this page…** to insert a citation alone. The preview shows your
draft target, edition and file page. When the PDF has a page label, the
preview suggests it as **PDF page label**. On an unlabelled PDF, the locator
starts blank so you can type a printed page or leave it empty. Press H
in a quote preview to remove or keep line-end discretionary hyphens. Saving
the preview is one undoable edit in Write.
## Review drops

Drop a PDF, EPUB or supported audio file directly into `~/Documents/Library Drop`
on this laptop or `WrOS/Library Drop` on Google Drive. While in read, choose
**File › Review drops…** (or search for **Review drops…** in `Ctrl-K`) to scan
both inboxes.

Only files directly inside each drop folder are listed. Press `r` to refresh the
list, or `n` and `p` to move between pages. Rows that are missing, unreadable,
too large or share a duplicate Drive name stay visible with a reason. Files you
already confirmed show as **Already in Library** while their source version
matches.

Select a row and press Enter to stage and review that one file. Confirm to add
it as a new work or attach it to the selected edition, or press Esc to cancel.
The source file stays untouched in the drop folder, and your confirmed copy in
Commonplace stays available even if the drop file is later removed or Drive is
offline.
