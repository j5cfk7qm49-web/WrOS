# Read a PDF

Open **read** from the view tiles or Ctrl-K. On the graphical desk, you
can also press Super+2. In Library, press Enter on a work and then on its
edition. If the edition holds more than one attachment, choose by format
and filename and press Enter. The chooser marks audio files as unavailable.
To attach a local PDF, choose an edition, press M and enter the full path.

## Bring in a file

Put a PDF, EPUB or audio file in `~/Documents/Library Drop` or in
`WrOS/Library Drop` on Google Drive. In Library, choose **File › Review drops…**.
Press r to refresh, n and p (or Page Up and Page Down when another page
exists) to change pages, or click a visible file or review action to select it
before pressing Enter. WrOS checks the top level
of each folder. If two Drive files share a name, rename one and refresh.
If another PDF or audio file is still being added, WrOS waits a moment and then says
*A file is already being added*. For two EPUBs it says *An EPUB is already being
added*. Let the other one finish, then try again. An EPUB and a PDF don't hold each
other up.

Press Enter on a file to check a copy. For a PDF or audio file, choose
**Review details…**. Choose a new work or an existing edition. An existing
edition keeps its credits. For a new work, check the suggestions from the
filename or PDF. WrOS skips XMP details if it can’t read the latest copy.
Press Tab to switch between conflicting PDF Info and XMP
values. Press e to edit a field and Enter to finish editing. The date
someone made the file may differ from the publication date.

For PDFs, WrOS checks the first few pages for text right away and scans
the rest in the background. While the scan runs, it says **Image-only so
far · checking the rest…**. It says **Image-only PDF** only after every
page is checked with no text. If later pages have selectable text, the
status switches to **PDF ready**. If the background check cannot finish,
WrOS says the text check did not finish. Audio files are
checked against their format header and rejected if the header does not
match. An .m4a or .m4b file that only names a general MP4 type must hold
a sound track and no video track, so a renamed video stays out.

With online catalogues on, press l for **Look up details…**. Check the
query and providers before you press Enter to send it. The file stays
here. Press c to see candidates. Your own edits take priority, and
automatic prefill keeps your current Type until you apply a candidate
or edit Type yourself.

Press Enter or s to save. Esc backs out. For a damaged or password-protected PDF, press k for **Keep file** first.
You can keep it even if it won't open. If the PDF helper can't open the
file at all (it's busy, missing, stopped or too slow), WrOS can't check
it, so press k for **Keep file** before you save. If the helper opened
the file but stopped while reading its details, the details stay empty
and you can fill them in and save without **Keep file**.
If another edition already has the file, you can open that edition or
attach a reference to the same copy. If that edition's stored copy is gone,
opening it tells you the stored file is missing. The original stays in the drop folder. Your copy stays in Commonplace,
even offline. WrOS checks near the end of the PDF too. It leaves out details it cannot read safely. If you change an edition's title or author, you can check
the new filename before saving. See *On disk* and *Read an EPUB*.

WrOS skips details it finds in PDF comments. A note that repeats the length of a PDF stream
doesn't hide the details. If a newer copy of the details crosses the edge of the area WrOS
checks, it looks a little further back for the start of that copy. If it can't tell which details belong to the latest
version of the PDF, or the latest details can't be read, it leaves those details out. A PDF over 4 MB with a damaged list of contents
is only looked through at its beginning and its end, so WrOS can offer details from an older version or a comment. Check them before you save.

## Choose a view

On the graphical desk you start with **Original page**. Press o to switch
to **Fitted text** and back. WrOS remembers your choice for this PDF on
this laptop. The text console always shows Fitted text.

Press + or = to zoom in, - to zoom out and 0 to fit the original page
to the pane, even on very large pages. Changing zoom redraws the page
at the new size. Use the arrows or scroll wheel to look around. While
new tiles render during a pan, WrOS keeps cached page pixels on screen
instead of flashing blank. Page Up, Page Down, Home and End move
through a zoomed page.

## Move through a PDF

Press [ and ] to turn pages at any zoom. In Fitted text you can also
use Left and Right. Up and Down scroll a line. Page Up and Page Down
scroll a screen. Home and End go to the first and last lines.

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
to jump to a match. In Original page view, jumping pans the pane so
the match is in view. Outside the box, press n and Shift-N to step through
matches after clearing any selection. Esc cancels a running search or closes the box.

Search matches words broken by a line-end hyphen whether you type the
hyphen or leave it out. Ordinary hyphens inside a line stay literal.
When pages have no usable text, search reports how many it skipped.
Search runs within an active-work time limit and can stop partway
through a slow page when time runs out. When it times out, WrOS shows
a timeout status and keeps every match from the pages it finished.

## Select and copy text

Press v to place the reading caret on the current page. Use the arrows,
Home and End to move it, and hold Shift with an arrow to select text.
End puts the caret just after the last letter of its row, so Home then
takes you back to the start of that same row. Moving right past the last
letter goes to the start of the next row instead, and Home works from
there.
Selections stay on one page. You can also drag across words on the
original page. Press Ctrl-C or y to copy.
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
attachment has a different name. If WrOS can't save your reading place,
it refuses to switch projects or open a copy until the save works. If
the saved record file is unreadable, WrOS tells you so. See *On disk*
for where WrOS keeps them.

## Save highlights and notes to Brain

With text selected, press h for **Save highlight to Brain**. Press a for
**Add note to Brain…** with a selection or on the current page without one.
Review the note, quote, title, author and PDF page label, then press Tab to
move between fields and Enter or Ctrl-S to save. If a word broke across a line with a discretionary hyphen, press Ctrl-H
to remove or keep it. Once you edit Quote yourself, Ctrl-H does nothing
so your edits stay intact. If a very long selection exceeds the note
record budget, WrOS trims highlight context and shortens the quote so
it still saves. These notes never make study cards, even if the quote
or your note looks like card syntax. WrOS asks you to finish or cancel an
open note before it quits, shuts down or opens another project. If the window
closes anyway, your words wait for you in the project. See *History & recovery*.

Saved notes keep a normal Brain link to the work and show as marks on the
page. In Outline, press Shift-O for **Open source** to jump back to the page
and selection. The saved highlight comes back selected and scrolled into
view, even far down a long page. Or press Shift-E to edit the displayed details without moving the
link. If the file is missing or its bytes changed, your note and quote stay
readable. When bytes changed, press Shift-R in Outline to choose a new page
and confirm reattach.

If a PDF review or note box is open in Read, finish or cancel it first.
Until then, **Open source** and reattach say so and leave your draft as
it is. If WrOS can't save your current PDF place or bookmarks, it keeps
the open PDF until the save works.

In an open Library, an unfinished EPUB repair still lets you read a PDF
from either intact copy. WrOS can restore a missing PDF link independently.
If the Library is read-only, Read and Open source can still use the verified
copy and tell you which link needs repair. This fallback needs temporary
space for one copy of the PDF so later edits cannot change the open pages.

If the backup link in `files/` is missing while the filed copy under
`Books/<Author>/<Title>.pdf` is still intact, **Open source** (`Shift-O`)
recovers the missing link from that filed copy and opens the PDF.

If the filed copy under `Books/` has changed but the copy in `files/` is
fine, the PDF still opens from `files/`. WrOS leaves the readable copy
alone and tells you if its size differs. For copies of the same size,
**Read** in Library compares them in the background, so a notice can
arrive after the PDF opens. **Open source** skips that comparison.

If both copies are gone, Read says the PDF's stored file is missing and
opens nothing. In Outline, **Open source** says the source is unresolved
and leaves your note and quote as they are. Bring the PDF back from your
Commonplace backup, then try again.

If a selection crosses too many separate text pieces, WrOS shows the
highlight limit and asks for a shorter passage.

While you reattach, wait for the destination page to finish loading.
Select text with v to link the note to that passage, or select nothing
to link it to the page alone. Press Enter to confirm. If the page could
not be opened, WrOS says so and keeps the old source. If the
selection can't be saved as a highlight, WrOS says so and keeps the old
source. Select a shorter passage, or press Esc to clear the selection and
press Enter again to reattach to the page only. Esc with nothing selected
cancels and keeps the old source.

In the `Shift-E` PDF source editor, pasting and `Ctrl-Z` or `Ctrl-Y` edit
the active field. An open editor stays open across day changes and pair
switches until you save or press Esc.

## Quote and cite a page

With text selected, press q for **Quote into draft…**. On any page, press c
for **Cite this page…** to insert a citation alone. The preview shows your
draft target, edition and file page. When the PDF has a page label, the
preview suggests it as **PDF page label**. On an unlabelled PDF, the locator
starts blank so you can type a printed page or leave it empty. Press H
in a quote preview to remove or keep line-end discretionary hyphens. Saving
the preview is one undoable edit in Write.
