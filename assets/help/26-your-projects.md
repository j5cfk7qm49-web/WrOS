# Your projects

Every project lives in a folder of its own, and you can have as many as you like. Starting one, or hopping between them, is a couple of keys.

## Where your project is kept

A project is a folder of plain text files. Each scene and note is its own file, so you can read it in another editor and keep its history. Projects you start by name go in `~/Documents`, beside the first project, `Grimoire`.

The writing journal keeps saved checkpoints and their footnote counts in `.grimoire/writingdeck/journal/` inside the project. See *Writing journal*.

*Project › This project › Where this project is kept…* shows the folder, the number and size of its files, and whether the project is synced or local. If another program changes the project settings while you save them, WrOS asks you to reopen the project. It shows the last backup when WrOS has that information, otherwise it shows when you last saved a ZIP copy.

- `o` opens the project folder in your file manager.
- `s` saves a copy as a ZIP file.
- `c` opens `~/Documents/Copies` when it exists.
- `m` moves a project from elsewhere into `~/Documents`, adding a number if the folder name is taken, and you carry on writing there. You can still see when you last saved a ZIP copy. If the project is on another disk, save and open a copy instead.
- `n` moves a project from before RC37 to the new format. See below.
- `p` shows the plain copies that were changed outside WrOS, when there are any. See below.

From a terminal, `grimoire where [folder]` shows the project folder, file count and newest ZIP copy. Leave out the folder to use the current project or the project you last opened.

## The book file and the plain copies

Behind the folder, WrOS keeps one book file. It takes in what you save every few seconds, and also the scenes you add, move or delete and what a Google Drive sync brings down. It knows each chapter and paragraph, so it can tell a line that moved from a line that's new. You never need to open it. If it's damaged, WrOS goes back to the one before it, or makes a new one from your folder, and tells you. It keeps the damaged one. If only its newest history is damaged, your words are still all there, and WrOS keeps the damaged part too. If WrOS can't read the file or its saved history, it leaves them in place and reports the problem.

If a newer WrOS saved the book file, an older one leaves it alone and asks you to update. Until then you can go on writing: your words are saved in the project's folder, and the book file takes them in after the update. That goes for RC37 and later. RC36 doesn't know the book file, so it says nothing and works with the folder.

`typst/` in the project's folder has a plain copy of each chapter and note, in Typst. Typst is a way of writing pages as plain text, a bit like Markdown. Any editor can read the copies, and the free Typst program can make a PDF from them. WrOS writes them again when your words change. They stay on this laptop: Google Drive sync takes your scenes and notes, and leaves the copies out.

If you change one of these copies in another program, WrOS never takes the change in by itself, and never writes over it. It tells you, and *Project › This project › Where this project is kept…* gets a row for it: press `p`. `Enter` takes the change in, and what the scene said before goes to its history. `n` leaves it out and keeps your version beside the new copy, with *changed* in its name. If either version changes while the list is open, WrOS asks you to review it again. If your answer can't be carried out, for example because another WrOS window has the project's book file, WrOS says so and asks again.

WrOS keeps blank lines at the start of a note when you take in a changed copy. If a chapter folder changed while you were choosing, WrOS stops so you can check the project.

If emphasis is nested too deeply, WrOS keeps the paragraph as written in `#md`. The plain copy prints the signs too.

A Typst comment can mention `#scene(` without starting a scene. Keep the scene lines in their original order. To move scenes, use the outline. Words added after the opening commands on the first line come in with the rest. Keep the plain copies in the project folder. WrOS stops if a link leads elsewhere.

The last scene keeps its final line breaks. If you rename a chapter or note, its edited copy still waits for your choice. If you delete one, the edited copy stays in `typst/`, and WrOS asks about it once the chapter or note is back from the Trash. Add or move scenes in the outline first if their order would change when WrOS takes in a copy. If you save a scene while WrOS is taking in a plain copy, the new save stays. Check both versions before you try again.

A scene you copy into another chapter's copy gets its own file. If the name is taken, WrOS adds a number. If the new name would put the scene in the wrong place, WrOS keeps the copy for you to check. One scene can't be in the same copy twice: WrOS says so and leaves everything as it is, until you take one of the two out. If another program saves in a copy at the very moment WrOS writes it, your version stays and WrOS asks about it. Its own is beside yours, with your laptop's name and the date.

## Moving an older project to the new format

A project from RC36 or earlier has no book file. You can go on writing in it as before. To move it, open *Project › This project › Where this project is kept…* and press `n`.

WrOS makes a new project beside the old one, with *(new)* after its name. Every scene, note and setting comes with it, and so do the dated copies in each scene's history. The timeline stays with the old project, so keep that one if you want it. Before it opens, WrOS checks the words and attachments against the old project. Wait for the move to finish before saving or syncing in another window. If anything differs, it stops and changes nothing. If recovered words turn up during the move, settle them and try again. Press `Esc` to ask WrOS to stop. If the move has already finished, the new project opens. If an unfinished copy can't be cleared, WrOS names the folder and waits to try again.

A few things to know first:

- **Settle what's open.** Recovered words, conflict copies and files WrOS can't read have to be dealt with first. The box names each one.
- **Move it once, on one laptop.** WrOS won't move the same project twice. Two moved copies would be two projects.
- **The old project stays where it is.** It stops syncing with Google Drive, and what you write in it later doesn't reach the new one. WrOS reminds you when you open it or save there after the move. If needed, copy your saved words from the old project into the new one. If WrOS says the old project may still sync, turn off sync there. The message tells you where the new project is.
- **The new project starts out on this laptop.** If the old one was on Google Drive, turn sync on again in the new one.
- **A `typst` folder of your own needs another place.** WrOS keeps its copies in `typst/` at the top of the project, and that folder doesn't sync. If you made one with that name, WrOS asks you to rename it first, or to move your files to another folder, like `research/`.
- **Linked folders and files stay behind.** WrOS doesn't follow a link to somewhere else, so it asks you to replace it with the real folder or file. The same goes later: what's behind a link stays out of the book file.

## A copy of the project as one file

*Project › This project › Save a copy (one file)* makes a ZIP of the project. You can also choose *Save a copy of this project* in `Ctrl-K` or run `grimoire copy [folder]`. The copy goes in `~/Documents/Copies` and is named for the project and the date, like `The Long Night 2026-11-16.zip`. More copies from the same day get numbers. If an edit is waiting to be saved, WrOS keeps the words for recovery and asks you to wait before making the copy. WrOS refuses to save a copy while a linked file or folder that would go into the copy is inside the project, regardless of file extension (it may still appear in the outline until you remove the link or replace it with a real file), or when the unpacked project is over 4 GiB. WrOS also refuses to save a copy into the project's own folder or a folder inside it. Only move the project outside `~/Documents/Copies` if saving there would land inside it; a project at `~/Documents/Copies/Novel` can save to its parent folder without moving.

A copy can hold up to 100,000 files and folders. Past that, WrOS won't save it or open it.

To open one, choose *File › Open another project…*, then *Open a copy…* and enter the ZIP's path. From a terminal, run `grimoire "The Long Night 2026-11-16.zip"`. WrOS unpacks the archive into the projects folder and opens it as a project of its own. The ZIP stays intact and WrOS adds a number if the folder name is taken. The opened project starts local, with its own Google Drive setup. You can also unpack it by hand and open the resulting folder.

If a move stops just before the new project appears, try the move again on this laptop. The old folder stops syncing at that stage. If the new project is already there, open it instead.

## Starting a project

*File › New project…* (or type *new project* in `Ctrl-K`).

Type a name and press `Enter`, and you have a novel to start on. If you don't have a name yet, leave it empty and it's *Untitled* until you know. To start something else, go to **Shape** with `↓` before you press `Enter`. There `←` `→` change what it starts as:

- **Novel**: three parts of nine chapters, three scenes in each, aiming for 80,000 words.
- **Short story**: three chapters (a beginning, a middle and an end), three scenes in each, aiming for 5,000 words.
- **Poetry**: three parts of ten poems, aiming for 6,000 words. Give each poem its name in the outline: when you export, it starts a page of its own under that name. `c` in the outline adds a poem. Start each line with `>` to keep your line breaks.
- **Memoir**: three parts of eight chapters, three scenes in each, aiming for 70,000 words.
- **Non-fiction**: an introduction, three parts of three chapters and an afterword, three sections in each, aiming for 60,000 words.
- **Article**: an opening, a body and an ending with no chapters, aiming for 1,500 words. Press `n` in the outline to add a section.
- **Essay**: an introduction, a body and a conclusion for a class, set as an MLA 9 paper and aiming for 3,000 words. Press `n` in the outline to add a section.
- **Blank**: an empty manuscript, to build your own way.

In a window with room for it, the outline you'll start with is drawn beside the rows. **Split into** picks what the big pieces are called: parts, acts or books. It's there for shapes that have them.

You can add, rename and delete all of it later. WrOS saves the open project before switching. Every shape but Blank includes a **Project Format** guide. Choose a folder outside any other project.

A plain name goes in your projects folder. *The Long Night* becomes `~/Documents/The Long Night`. The box shows exactly where before you press `Enter`, and a path (like `~/Writing/The Long Night`) puts it anywhere you like. If a folder in the path doesn't exist yet, WrOS makes it, but `..` can't come after one that doesn't.

If there's already a project by that name, `Enter` opens it instead of making a second one. A folder that already has other things in it is left alone, so try another name.

From a terminal, `grimoire new [folder]` starts a novel. Without a folder, it makes *New Project* in `~/Documents`. Use `--short-story`, `--poetry`, `--memoir`, `--non-fiction`, `--article`, `--essay` or `--blank` to choose another shape.

Got a draft already? See *Bringing in a draft*, just below.

## Bringing in a draft

Already have a draft somewhere else? Bring it in and it becomes a WrOS project, split up and ready to work on. WrOS reads a **Word file** (`.docx`), **Markdown** (`.md`) or **plain text** (`.txt`). From Google Docs, *File › Download › Microsoft Word* first.

Choose *File › Open another project…*, then *Import a project…* and *A draft (Word, Markdown, text)*. Browse from your home folder with the arrow keys and `Enter`. Folders open; pick a draft file to make it a project. *Up one folder* takes you back. From a terminal, `grimoire import <file>` makes a project beside the draft.

Here's how it's split up:

- If part of a Word file needs Word to read it, WrOS stops. Save the file again in Word and try the new copy. If WrOS cannot move imported files back after a problem, it tells you where to find them.
- WrOS reads Word heading levels 1 to 9. When checking for a contents list, it tells Chapter One apart from Chapter One Hundred.
- Word chapter numbers can carry on across parts. WrOS keeps Unicode symbols. A known ornament alone in a heading separates scenes. A border you removed does not.
- **Chapters** start at headings. In Word that's the *Heading 1* (or *Heading 2*) style; in Markdown it's `#` or `##`. With no headings at all, a line on its own like *Chapter Three* or *Prologue* counts, and so do plain numbers: *1*, *2*, *3*. A name on the line right under the number joins it, so *Chapter Three* with *The Door* under it becomes *Chapter Three: The Door*.
- **Parts** are headings that start with *Part*, *Book*, *Act* or *Volume* and a number, like *Part Two* or *Book the Third*. Headings one step above the chapters are parts too, whatever you called them. The new project keeps your word for them.
- **Scenes** start at a scene break: `***`, `* * *`, `#`, `~` or an ornament on a line of its own, or a line drawn across the page. A heading one level below the chapters starts a titled scene.
- *Italics* and **bold** come across. Underlined words come in as italics, which is what an underline means to an editor.
- A letter or a poem in one of Word's quote styles comes in with `>` in front of each line, so it's still set in from both sides when you export.
- **Comments** in a Word file turn into notes in the text, `%% like this %%`, right after the words they're about. You see them, your readers don't.
- An empty numbered heading in Word takes its number from its list, including its starting number, letters and Roman numerals. A comment in a verse stays with its line. A backslash at the end of a line stays in the text, and so does one before a footnote. An unfinished footnote mark stays text.
- **Suggested edits** in Word come in as if you'd said yes to all of them. Footnotes and endnotes come in as footnotes. Text that only looks like a footnote mark stays text. Pictures stay behind in the draft.
- Word bullets come across as bullets, including items in nested lists. WrOS shows them at one level.
- A block of code in a Markdown draft keeps its lines and backslashes. A heading inside it stays with the code. Outside code, a backslash at the end of a paragraph stays in the text.
- Anything before the first chapter, like a title page or a list of the chapters, is kept in **Notes**, so it doesn't turn into a chapter. So is what a Markdown draft says at its very top besides its title, like a synopsis.
- Footnotes in a Markdown draft go with the scene that has their mark, even if the draft keeps them all at its end. A note two scenes share is in both. One without a mark stays where it is.
- An *END* on its own at the very end is left off, since WrOS's export adds its own.
- A draft with more than 64 MB of text, or more than 10,000 parts, chapters or scenes, is left alone. So is a text file larger than 64 MB, or a Word file with a part that large inside. Split it and bring the parts in one at a time. A Word file can also be too tangled inside: far too many pieces, or pieces nested more than 128 deep. Then copy its text into a new document and bring that in. Either way WrOS says so and makes nothing.

If an import stops partway and a file may already be in place, WrOS tells you where to find it and the rest of the draft. The draft itself is never changed. When you import from the shelf, the new project goes in *~/Documents*, named after the draft file, and opens straight away. If that folder name is taken, WrOS adds a number. It tells you how many chapters, scenes and words came across, and every word lands somewhere.

## Switching projects

Use the **read** tile or Super+2 to find the editions and EPUB or PDF attachments
kept in Commonplace. Use **File › Add an EPUB…** to bring in a book. If you
have an open editor in another view, finish that edit first. See
*Read an EPUB* for filing, edition details and the copy from Google Drive.
Use **File › Review drops…** for PDFs, audio and EPUBs in Library Drop.
See *Read a PDF* for filing a copy, taking notes and citing a page.
Use View to open up to four views on the graphical desk. Each project
remembers its arrangement on this laptop for each screen setup. If you close
down to one view, that view opens the next time you return to the project on
that setup. If WrOS can't apply the close, it tries to bring back the views
you had open. Switching to a view on its own keeps your saved arrangement.
See *The graphical desk*.

If you switch views while an **Open beside** or **Open below** command is
checking your screens, the switch takes precedence. Clicking or typing in
another view also cancels the waiting split. View shows the split directions
that fit the layout. If you close several
views while they are opening, WrOS closes each one that finishes opening.
If the screens change while WrOS checks, it opens the connected setup's
arrangement. To close a view, ask again there. **Open beside** and
**Open below** carry across when the source view is still open. Otherwise,
choose a view in the connected arrangement and open the split again.
If a box opens while a layout edit waits, finish the box and try again.

*File › Open another project…* opens *Your projects*, which lists projects in *~/Documents*, with the ones opened lately first, then by title. It also keeps projects you've opened elsewhere. The project you're in says *open now*. Pick another and press `Enter`: this project is saved and closed, and the other opens right where you left off. If an open EPUB or PDF reading place can't be saved, WrOS refuses to switch projects or open a copy and keeps your current project open until the save works.

- *Import a project…* brings a copy into *~/Documents* from Google Drive, a USB stick or a folder on this laptop. Pick folders with the arrow keys and `Enter`, then pick a project. The copy is checked before it opens; the source stays as it was. Drafts come in here too. *A complete copy on Google Drive* brings back the project and its dated scene copies. It does not restore the timeline. See *Sync & conflicts*.
  *Keep both* makes an independent project. It works even if the Drive sync marker can't be read: the copy then opens in the old format and you can move it later. Without *Keep both* the import stops there, so you can try again.
- *Open a copy…* opens a project from a ZIP archive.
- *New project…* starts a project of your own.
- In `Ctrl-K`, type part of a project's name. Every project on the list is there as *Open the project …*.

Your music keeps playing, the Pomodoro keeps counting, and the theme stays just as it is.

## Deleting a project

In *Open another project…*, move to a project and press `x`. A box names the project and its folder. Choose *Delete it* with the arrow keys and press `Enter`; `Esc` or *Keep it* leaves it alone. For a project of your own you also type its folder's name, so it can't happen by accident. A tutorial demo project needs only *Delete it*.

If another project is inside the folder, WrOS leaves both alone. Move the inner project out first.

Deleting removes the project's folder and everything in it from this laptop, and it can't be undone here. Backups of it, and any copy on Google Drive, are kept. The project you have open can't be deleted: open another one first. If a project is still syncing after you switched away, WrOS asks you to wait for that.

## Which project opens when WrOS starts

`grimoire` on its own opens the project in the folder you're in, if you're in one. Otherwise it opens the last project you had open, so after a switch that's the one you switched to. If there is no recent project or manuscript in the current folder, it opens `~/Documents/Grimoire`, creating a manuscript there when needed.
