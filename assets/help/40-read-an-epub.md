# Read an EPUB

Open **read** with the r tile or Ctrl-K. On the graphical desk, Super+2
opens it too. Press F1 for this topic from the works or editions list.
Choose a work and press Enter to see its editions. Press Enter on an
edition to open its EPUB or to choose among its attachments. If it has
no EPUB or PDF, Enter opens the EPUB import picker. See *Read a PDF*
for page navigation in a PDF attachment.

On the graphical desk, each screen setup remembers its own open EPUB,
even when read is the only view left in the arrangement. Opening another
book keeps that view in place.
If a desk's EPUB is missing when you go there, WrOS says so.
If saving the open EPUB fails, WrOS retries after checking the screens.
You can keep reading while it retries.
If read is part of the saved arrangement on screen, close the book with Esc
or close the read view to take the book out of that arrangement. Your place
in the book stays on this laptop.
If the screens change while a reader box is open, such as **Add
bookmark…**, **Find in book…** or **Quote into draft…**, WrOS waits for you to
finish or cancel.
It also waits during **Choose an EPUB**, **Find the EPUB again…**, an EPUB
import review or **Correct EPUB**. It then checks which screens are connected
and restores their arrangement. If you unplugged the extra screen before
closing the box, WrOS saves any divider
changes it applied to the original arrangement. If WrOS still can't check
the screens after retrying, open or close a view from View to try again.

## The Library

The list you see when no book is open is your Library. It belongs to Commonplace, so it's the same in
every project. A **work** is the book, article or recording itself. Under it are its **editions**, with
the files you've added, and those are what you cite and open.

- **n** adds a work by its title. **i** takes in a whole bibliography from a `.bib` or CSL-JSON file.
- Turn on online catalogue search in *Settings › Writing › Manuscript*. Then **@** looks a work up in Open Library and Crossref, by title, author, ISBN or DOI. **d** starts with a
  DOI and **l** with an ISBN. Nothing is added until you pick it.
- **f** (or **/**) filters by title, author, status, DOI, ISBN or a `#tag`. **s** changes the order, and
  **t** shows one kind at a time, such as books or articles.
- **Enter** opens a work. There, **b** adds an edition, **e** changes one detail of it, such as
  `year = 1912`, and **m** adds a file by its path. **Esc** goes back.

## Read a book

Use Up and Down to scroll a line, and Page Up and Page Down to move a screen.
Press End to go to the last screen of the section. If you resize read during
the jump, End uses the new pane size. Long sections open and scroll the same
way as short ones.
Press [ or ] for the previous or next section. Press **t** for **Contents**.
Choose an entry with the arrows and press Enter to jump. If the view is
still resizing, Contents stays open so you can try again.

Some books include group headings in Contents that do not link to a section.
Pressing Enter on a group heading leaves Contents open so you can pick a
linked chapter below it.

Books use your WrOS type and colours. Headings, lists, emphasis, verse and
simple tables keep their structure. A table too complex to draw shows the notice
**Table shown as text** and gives its text in reading order, not the original
grid. The graphical desk shows JPEG, PNG, WebP and the first frame of a GIF as you scroll. A fixed page made of one picture
fits the reading pane. Captions are live text. Very large GIF and WebP
pictures, and any picture over the safety limits, show their text
description instead. On the text console, and when a picture cannot be
shown, look for the caption or description.
If neither is available, the reader shows **[Image]**. Drawings supplied
as SVG use their text alternative.

Other fixed pages show the text in reading order with the notice **This
page's original layout is not kept.** If a page has no readable text,
the reader tells you. If a section cannot be read, try the next section
or choose another in Contents.
Long list numbers can wrap onto their own lines. Later paragraphs line up
with the first word when there is room. A note in a list has its own paragraphs.
Text above and below a picture in a preformatted passage keeps its spacing.

Ctrl-Z and Ctrl-Y undo and redo typing in the search and bookmark boxes.

Tab and Shift-Tab choose a visible link. Enter follows it or opens its **Note**.
Use Up, Down or the page keys to read a long note. Backspace goes back to where
you followed the link. Esc closes the current box, clears a selection, returns
from a note or goes back to the edition.

Press **v** to put a caret at the first visible text. Use the arrows to move it.
Hold Shift with an arrow to select. Esc clears the caret and selection.
At the end of a section, Shift with an arrow can select the last character
on its own. The highlight shows which characters will go into the quote.
Resizing read keeps your selection. If you scroll while the text reflows, read
applies the keys in order when the new lines are ready. If you open **Find in
book…** first, the scroll waits until you close Find. Jumping to a result uses
the result's place.
While **Choose an EPUB**, an import review or the form for a highlight or
note is open, the mouse wheel leaves the book where it is. The wheel scrolls
the book again once you close it.

## Quote into a draft

Leave the writing cursor in an editable Write document first. Select up to 4 KiB
of text within one section of the book, then press **q** (or choose **Quote into
draft…** in **View**). Without a valid Write cursor, WrOS asks you to put the
cursor in Write first and keeps your selection. If read is still extending
the selection, the preview opens when those arrow presses have been applied.
Chapter suggestions keep the chapter number as you read its subsections.

The **Quote into draft…** preview shows the exact passage in logical order, the
edition's source record, and the target project and document. Block quotes keep
line breaks. Inline quotes use slashes in their place and leave out blank lines,
so a stanza break disappears there. Quotes keep spaces between
words in verse and preformatted passages, but leave out their indentation. If you
select a period or comma on its own, it stays inside the quotation marks. Use **Tab** and
**Shift-Tab** to move between fields. Press **Left**, **Right** or **Space** to
switch between an inline quotation and a block quote or to choose **Printed
page**, **Chapter** or **No locator**, and press **Space** to tick or untick
**Author named in my sentence**. Type in the **Value** field to edit the
locator, press **Backspace** to remove the last character, or press **Delete**
to clear the whole value. You can paste up to 64 bytes into this field.
WrOS tells you if the whole value won't fit. Use Up and Down to scroll a
long passage.

Press **Enter** to save the source record to project sources and insert the
quote and citation into your draft as one Undo step. When read and Write are
open together on the graphical desk, focus moves to your draft for the edit.
If you expanded read with
Ctrl-D, your draft is expanded instead. WrOS adds a space if an
inline quote touches a word. Undo removes the quote and
citation while keeping the source record in your project.
If the draft changes on disk while the source is saving, read keeps your
selection and tells you the source was saved. Reopen the draft before quoting.

If the Write cursor is inside a `%%` private note, press Esc to close the
preview and move the cursor outside the note. An unmatched `%%` can also stop
WrOS from inserting a chapter locator. Add the closing `%%` or remove the
stray `%%` in Write. Then return to read and open **Quote into draft…** again.

## Save highlights and notes to Brain

Select up to 2 KiB of text within one section, open Ctrl-K and choose
**Save highlight to Brain**. Without a selection, choose **Add note to
Brain…** to save the place you are reading. With a selection, it saves the passage too.
Review the note, quote, title, author and section, then press Tab and
Shift-Tab to move between fields. Enter or Ctrl-S saves, and Esc cancels.
Each save makes one Brain note under today with a normal link to the work.
These notes never make study cards, even if the quote or your note looks
like card syntax. If a save fails, the box stays open, and saving again
doesn't make a second note. While the box is open, WrOS doesn't open
another note or source until you save it or press Esc. It also asks you to
finish or cancel the note before it quits, shuts down or opens another
project. If the window closes anyway, your words wait for you in the project.
See *History & recovery*.

The note remembers the passage itself, not the screen, so it still finds
the words after you resize read or change your type. In Outline, the note
shows its section. Press Shift-O for **Open source** to go back to the
passage with the words selected, or to the saved place.

In Outline, Shift-E opens **Edit Brain note** to change the note, quote,
title, author or section. `Ctrl-Z` and `Ctrl-Y` undo and redo in the active
field. The saved passage stays where it is. Shift-R
opens the book at the saved passage so you can **Choose a new target**.
Nothing changes until you press Enter, and Esc keeps the old one. Edits
you make to the note meanwhile stay. If the note text, section or quote
changed somewhere else while your Shift-E form was open, WrOS keeps the
form open so you do not lose your draft. If the note's target changed some
other way while you chose, WrOS keeps that one and asks you to start
again. A highlight cannot cross from an image description into its caption
or another block. If the selection can't be saved as a highlight, WrOS
says so and keeps the old target. Select words inside one block, or press
Esc to clear the selection and save the place only.

## See your Brain marks

Saved highlights are underlined in the book, and a bar in the margin marks
their lines, so you can spot them on the text console too. A note about a
place marks its first letter. The status line counts the marks in this
section. Delete a note in Outline and its mark goes away. Restore it and
the mark comes back. Moving a note somewhere else in Outline keeps it.

Press **m** for **Brain marks**, every note saved on this book in reading
order. Choose one with the arrows and press Enter to go to its passage, or
**o** to **Open note in Outline**. With the caret or a selection on a mark,
**o** opens its note too.
If its section is still loading and you choose another mark, WrOS goes to
the one you chose last. The earlier one doesn't open **Open source** for it.

If the saved words no longer fit exactly one place in the section, WrOS
leaves them unmarked rather than mark the wrong words. The status line
says how many marks it couldn't find here, and **Brain marks** shows their
saved quote. Enter on one opens **Open source**, where you can choose a
new target.

WrOS never moves a saved passage on its own. **Open source** asks you
first when:

- The edition's EPUB is a different file now.
- The saved words could fit more than one place in the section.
- The saved section is no longer in the book.

The **Open source** box shows the saved quote. Press **t** for **Contents**,
or **n** to **Choose a new target** where you are. Select the passage, or
put the caret at the place, then press Enter to save the new target. Esc
keeps the old one, and the note stays as it was. While you choose, **m** and
**o** wait until you press Enter or Esc.

A note you type stays editable even if it matches the source line WrOS
would add to an empty note. If a source record is damaged, WrOS shows
the full text so you can recover it.

If the stored EPUB is missing, your note, quote and Library link stay
readable in Outline, and the message names the file it needs. Bring the
EPUB back with **Find the EPUB again…**, then press Shift-O again. WrOS
never picks a book by its title.

## Find a passage

Press Ctrl-F for **Find in book…**. Type a phrase and press Enter to search this
book. Upper and lower case match each other. Accents matter. Use the arrows or
page keys to choose a match, then Enter to jump. Press **n** or Shift-N while
reading to go to the next or previous match. Press Ctrl-F again to keep reading
while the search continues. Esc cancels a search in progress.
If the list reaches 200 matches, try a narrower phrase. Partial results mean
the search could only cover part of the book.
Find matches whole characters, even when a letter folds to more than one
character. For example, Greek final sigma matches uppercase sigma.

## Keep a place

WrOS remembers where you stopped, even if you close the book while read is
loading more lines. Press Shift-B to **Add bookmark…**, then
enter a name or keep the suggested one. Press **b** for **Bookmarks**. Choose
one with the arrows or page keys and press Enter to go there. Press **e** to
**Rename bookmark…**. Delete opens **Remove bookmark?**. Enter confirms and Esc
cancels. If a bookmark's passage cannot be found, you can still keep the
bookmark and return to the chapter from Contents.
If WrOS can't save a reading place, it shows a message and tries again.
If Esc can't save it, the book stays open so you can try again. While a reading place can't be saved, WrOS also refuses to switch projects or open a copy. If the saved record file is unreadable, WrOS tells you so.

Last place and bookmarks stay on this laptop. They follow the EPUB's bytes
when you correct its Commonplace filename. On the graphical desk, use
Super+1 for Write and Super+2 to return to your book. On the text console,
use the view tiles or Ctrl-K.

## Add a book

Choose **File › Add an EPUB…** while in read, or search for **Add an EPUB…**
in **Find anything**. In the works or editions list, lowercase **a** opens
the same picker. On an edition, **m** accepts a full file path. Close any open PDF by returning to Library first. Finish any
open Outline or Study edit before opening the picker from a pair.

If WrOS can't open Commonplace while you add a book, what you've filled in stays until it can. Esc still goes back.

Choose **This laptop**, a **USB stick**, or **Google Drive**. Use the arrows and Enter to browse. On Drive, put the book in the **WrOS** folder or a folder inside it. A Drive import brings down one book for offline use. If Drive is unavailable, go back and try the laptop or USB. Press Esc while copying to cancel and remove the unfinished copy.

From the works list, choose an existing edition or **New work and edition**. Type to filter the existing editions. Review the title, authors and publication details before adding a new edition. Press **e** and enter a correction such as `title = Along the Estuary`, then press Enter to apply it. Press Enter again to file the EPUB.
If the save fails, the review stays open so you can correct the details
or try again.
If another EPUB is still being added, WrOS waits a moment and then says *An EPUB is already being added*. Let the other one finish, then try again.

If Commonplace already has the same bytes, open the existing edition or **Attach a reference to the same file**. A renamed download of the same book still counts as the same EPUB.
Adding it again to its own edition opens the EPUB.

WrOS accepts DRM-free EPUBs up to 128 MiB. If you have a DRM download ticket, get the actual EPUB first. Damaged books and books over a safety limit get separate messages.
An EPUB needs a section WrOS can show. A fixed-layout book can still have
blank pages.
Older books that spell out characters by name, such as a no-break space or
an accented e, open too. A chapter with a name WrOS doesn't know counts as
damaged.

## Find the copy on disk

Commonplace files the EPUB under `Books/<Author>/<Title>.epub`, for example `Books/Rao_Mira/Along_the_Estuary.epub`. Your edition keeps the full title, credits and original filename.

If a book's readable file is gone, opening it puts the file back from an intact saved copy under `files/`. If that copy is missing or damaged too, choose **Find the EPUB again…** and locate the original. If the book also lost its record of the name, WrOS tries a free name beside a taken one. If it can't file the book there, you can still read the saved copy. If a different file sits at the recorded name, opening says so and leaves that file alone. **Find the EPUB again…** then restores the book under a free name. An EPUB added before readable filenames existed stays under `files/` until you add it again. *On disk* has the details.

On an edition, press **e** to correct its details. If the correction changes where the EPUB is filed, review the proposed file path and press Enter to save the edition and move the file, or press Esc to cancel. If several editions share the EPUB, its first filing edition controls its name. Correcting one of the other editions leaves the shared file where it is. If that edition files no EPUB of its own, no path is shown and Enter saves its details. If it also files a different EPUB, the proposed path is for that one.

If a stored copy has changed, **Find the EPUB again…** lets you use the Commonplace backup link or locate the original EPUB. A different file can be added as a separate attachment.
When the old name is free, WrOS restores the EPUB to that name. If the
readable EPUB and its backup have become separate copies, move the
readable copy aside and try the repair again.
