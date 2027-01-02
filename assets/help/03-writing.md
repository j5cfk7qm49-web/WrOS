# Writing

Open a scene from the outline and press `Tab` (or click the page) to write in it.

## Moving

- The arrow keys move the cursor. `Up` and `Down` move one **line on the screen**, not one paragraph, so they behave the way you'd expect inside a long wrapped paragraph.
- `Home` and `End` go to the start and end of the line; `PgUp` and `PgDn` move a screenful.
- `Ctrl-←` and `Ctrl-→` move a **word** at a time (`Alt` works too, and `Option` on a Mac). `Ctrl-↑` and `Ctrl-↓` move a paragraph.
- `Ctrl-Home` and `Ctrl-End` go to the top and the end of the scene.
- `Backspace` takes an accented Latin letter out in one go.
- `Ctrl-Backspace` deletes the word before the cursor, and `Ctrl-Delete` the word after it.
- Click anywhere in the prose to put the cursor there.

## Selecting, cutting and pasting

- **Drag** with the mouse to select. **Double-click** picks the whole word you see, even if only part of it is italic or bold. A third click picks the paragraph.
- In Write and Second, click a large heading to put the cursor there.
- In page view, a click places the cursor at the nearest letter. A raised letter stays on the same row when you click or move up and down.
- In page view, if a word wraps, End stops before the last letter on the row so you stay on that row.
- Hold `Shift` with the arrows, `Home`, `End`, `PgUp` or `PgDn` to select as you go.
- Typing over a selection replaces it. `Backspace` or `Delete` removes it.
- `Esc` lets go of a selection. With nothing selected, `Esc` opens the menu.
- `Ctrl-C` copies the selection and `Ctrl-X` cuts it. `Ctrl-V` pastes (so does your terminal's own paste, `Ctrl-Shift-V` or `Cmd-V`); a paste is one step to undo. A space pasted after words in italics leaves them in italics. With formatting shown, cutting the words of a heading, list item or quotation keeps its formatting, even if you cut all the words.
- With formatting shown, a line pasted on an empty line can become a heading, a list item or a quotation. Cutting a whole formatted line lets you paste it with its formatting. Copying just the words leaves the paragraph sign behind. Text you type or paste beside existing words stays as text. If you paste several lines there, the last one can still become a heading, a list item or a quotation, along with the words after it.
- `Ctrl-A` selects the whole scene (*Select the whole scene* in `Ctrl-K`).

## Italics and bold

- `Ctrl-I` puts **italics** on the selected words, or on the word the cursor is in. `Ctrl-I` again takes them off. If you select from the middle of a word into the next one, the whole word gets them. Where only half a word has them already, WrOS may ask you to select whole words.
- `Ctrl-B` does the same with **bold**.
- In a note or a link, the look changes for the selected words. A link still opens the same place.
- Both are on the *Edit* menu too, and in `Ctrl-K` (*Italic*, *Bold*). Some terminals send `Ctrl-I` as `Tab`; the menu always works.

With nothing selected and no word at the cursor, they're for what you type next. (In a note or a link, type the words first and then select them.) At the end of words in italics, what you type goes on in italics until you press `Ctrl-I`.

You can type the signs instead: `*stars*` turn into italics at the second star, and `**double stars**` into bold. That's how the file keeps them, the way Markdown writes them, and every export turns them into real italics and bold. Stars inside a word (`d**n`) stay as you typed them.

## Headings, lists and lines

*Edit › Format ›* changes the paragraph the cursor is in, or all the selected ones. If you stop just before the first letter of the next heading, that heading stays as it was. Choosing the same again makes it ordinary text.

- **Large heading**, **Heading** and **Small heading** (`Ctrl-Alt-1`, `2` and `3`), and **Ordinary text** (`Ctrl-Alt-0`).
- **Quotation or poem** sets the lines in from the edge and keeps each line a line. It's for letters and songs too.
- **List** puts a dot before each item. **Numbered list** continues the item just above, or starts at 1.
  `Enter` starts the next item, even after `Shift-Enter`. `Enter` on an empty one leaves the list.
  Styling a selection leaves its blank paragraphs alone.
- A numbered list begins with `1. `. Only the next number continues it, even after a paragraph,
  picture or quotation. A heading or scene break starts the count afresh. A date such as
  `24. December` stays as written unless 24 is the next item. To keep it as text there too, type
  `24\. December` with the signs showing. You can take out or add an item and WrOS counts the others again.
- **In the middle** and **On the right** set where the lines stand.
- **New line in the paragraph** (`Shift-Enter`) goes on in a new line without starting a new paragraph. You can add an empty line between lines of the same paragraph. The text console can't tell `Shift-Enter` from `Enter`, so use the menu there.

## Pictures

*Edit › Format › Insert picture…* puts one after the paragraph the cursor is in, including any lines joined by `Shift-Enter`. Type or paste where the JPEG or PNG is, and write what goes under it if you like. The project keeps a copy in its `pictures/` folder, so yours can move. A picture that is in the project already stays where it is, so leave it there. On the desk you see the picture under its words while you write, and it prints in the Word file, the PDF, the paperback and the EPUB. A picture with more than 24 million dots, like a photo from a good camera, shows only its words while you write. It still prints. WrOS doesn't take one with more than 60 million dots: save a smaller copy of it first. The text console shows its words only. To take a picture out, delete its line. The copy stays in `pictures/`. If WrOS finds damaged picture data in a PNG, it asks for another copy.

If the file goes missing, the words stay and an export tells you which picture it needs. A picture whose file was cut short, say by a copy that stopped halfway, isn't taken: copy it again first. WrOS also checks that the file has picture data.

A citation, a footnote number and a picture each count as one thing. `Backspace` after one selects it, and a second `Backspace` removes it.

## Seeing the signs

The page shows how your words look and hides the signs that make them so. To see the signs, set *Settings › Writing › Editor › Formatting while typing* to *signs*. In `Ctrl-K` that's **Show the signs for formatting**, and **Show formatting while typing** goes back. Your text is the same either way.

## Headings while you type

A heading is bold while you type. *Settings › Writing › Editor › Headings while typing* can make large headings twice the size, in *big letters* or in *the book's font*. Press it again for the next one. Small headings stay as they are. **Change how headings look while typing** in `Ctrl-K` does the same. The text console keeps headings bold and on one row, even when you switch projects.
If the desk can't draw big letters, it spaces the heading out. Accents and joined emoji stay together.

## The outline, or the chapter alone

The outline stands beside the page. If you'd rather have the chapter alone, set *Settings › Writing › Editor › Outline while writing* to *only when you go to it*. A line above the page then says where you are, and `Tab` brings the outline. Open a scene and it leaves again. Click the line for the outline, or the name at its right end for the next chapter.

In `Ctrl-K` these are **Give the chapter the whole screen** and **Keep the outline beside the page**. Focus mode (`Ctrl-D`) is quieter still, and puts the bars away too.

## The page

*View › Writing view › Page* (`Ctrl-P`) shows the chapter as it will print, and you write on it. Typing, selecting, clicking, `Ctrl-Z` and *Edit › Format* all work as they do in the text, because it's the same text. `Ctrl-P` again goes back. The page looks like your manuscript's PDF, or like an MLA paper if your project is an essay. *Settings › Writing › Manuscript* has the choices.

- *View › Writing view › Page beside* (`Ctrl-Alt-P` in the editor) puts the page next to the text instead. It follows you, with a mark in the margin at the line you're on. In `Ctrl-K` it's **Page beside the text**.
- Notes to yourself show in grey on the page. They don't print.
- A table or a formula has a dashed edge. The page can't change it: press `Enter` there to open it in the source.
- The numbers at the top of each page are a guess until you export, since WrOS lays out one chapter at a time.
- The page needs the desk. The text console has text only.

While the page catches up, some letters or the cursor may wait for the next drawing. Tables and formulas still open in Source. If the page helper stops, WrOS tries again after your next edit. If WrOS can't lay out a change, it labels the last good page and keeps it in view. Press `Ctrl-P` to see your current text when writing on the page. If no page is ready yet, you can still write in the text. *Page beside* says so when a page can't be laid out.

You can select text across a locked block, but cut, paste and typing leave that selection in place. Clear the selection and press `Enter` on the block to edit it in Source.

Clicks and drags wait for the current page. If an inline spelling box shows the text instead, select in the text as usual.

## The source

*View › Writing view › Source of this scene* shows the scene as Typst, the language that makes the printed page. `_italics_`, `*bold*` and `= A heading` look different there, but it is the same text: what you change in it changes on the page, and `Ctrl-Z` takes it back. Italics, headings, notes and the names of commands have colours of their own. Pasting replaces the selected words.

Spaces and tabs at the start or end of the scene stay in the source. You may see a block of Typst on the page to keep them there.
An explicit number in Typst stays in a source block if the page's list rules can't keep it.

You can't edit a read-only scene in Source. If the scene changes while your edits are waiting, WrOS leaves the page alone. Copy your edits with `Ctrl-A`, then `Ctrl-C`, before closing Source. If the window closes while those edits are still in Source, WrOS tries to keep a separate copy for recovery.

If Typst can't read something, its line number is marked and the last row says what's wrong. That part stays on the page as it's written until you put it right, and the rest of the scene isn't touched. You can also use the source for what the page has no button for, such as a table. `Esc` goes back to the page.

## Undo

`Ctrl-Z` takes back typing in Source separately from the typing you did on the page. You can also click `^Z undo` or `^S save` at the bottom.

`Ctrl-Z` undoes, a word at a time, and `Ctrl-Y` (or `Ctrl-Shift-Z`) redoes. Each scene keeps its own undo, even after you switch to another scene and back. If WrOS sees that a scene has gone, a new scene with the same name starts with its own undo.

If a change to scene details cannot be saved, try undo or redo again when the file is back. Citation names also return when the sources can be read again.

## Saving

A scene is saved two seconds after you stop typing. The status bar shows `○ saving` while a change waits and a brief `✓ saved` once it's written. If a save ever fails, the words go to recovery and WrOS keeps trying.

Before restoring an earlier version or replacing across the project, WrOS saves a history copy first. If it can't save that copy, it cancels the change and leaves your scenes untouched.

## Useful while writing

- `Ctrl-D` focus mode: just the prose.
- `Ctrl-T` every note and TK in the project.
- `F8` spelling suggestions, or click an underlined word.
- `Ctrl-O` on a name opens its note from the notebook.
- `Ctrl-F` finds in the scene.
- The page's title shows where you are, like `Chapter One / Scene Two`, and the scene's progress when it has a word target.
