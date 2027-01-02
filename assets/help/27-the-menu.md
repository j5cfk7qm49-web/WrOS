# The menu bar, menu by menu

The top bar starts with **W r O S**, the tiles for Write, read, Outline and Study. Then come **File, Edit, View, Project, Tools, Settings, Help** and **Power** at the right. On the graphical screen, the view letters and ⏻ appear in square tiles. In the text layout, look for plain W r O S and Power.

`Esc` lights the bar on the menu you used last; `←` `→` move along it, and `↓` or `Enter` opens the lit one. `←` from File reaches the view tiles; choose one and press `Enter` to switch. A menu's underlined letter opens it straight away, so *Esc, then P* opens Project and *Esc, then W* opens Power. In the graphical session, press `Alt-P` for Project or `Alt` with another menu's letter. `F10` opens the bar too. Press `Ctrl-K` for **Find anything**.

Menus drop down in the header's colour. Inside a menu, `↑` `↓` (or `j` `k`) move, a letter jumps to the next row starting with it, and `Enter` runs the row. Rows with a › open beside it. The highlighted row says what it does on the lower bottom bar, and `?` opens the help on it. A row that can't run right now is dim and says why. `Esc` closes the menu.

The mouse works everywhere on the bar: click a view tile to switch views, click a menu to open it, move across the titles to switch, click a row to run it, use the wheel to move through a menu, and click anywhere else to close it.

## Power

- **Install WrOS to disk…**: only on a live USB stick.
- **Lock** saves and locks right away. Unlock to get back to where you were writing. If saving fails, the status line tells you what happened and WrOS stays unlocked.
- **Sleep**, **Restart…** and **Shut down…** ask first, as in Settings › System › Battery and power.
  Once you say yes to Sleep, WrOS locks, sleeps and wakes back on your writing. If a backup or a
  system task has to finish first, WrOS locks after a few seconds and sleeps when it's done. `Esc`
  cancels that until WrOS starts to lock, a moment before the lock screen shows. From then on,
  unlocking does. The plain-text console
  waits unlocked instead, for ten minutes at most: see *WrOS*. If sleep isn't possible, you stay in
  Settings and it says why. A laptop that won't sleep once it's locked stays locked, and
  WrOS says so after you unlock it.
- **Quit** (`Ctrl-Q`): where WrOS offers it; everything is saved first.

## File

- **Add an EPUB…** opens the laptop, USB and Google Drive picker while in read (close an open PDF by returning to Library first). See *Read an EPUB*.
- **Review drops…** checks `~/Documents/Library Drop`, and `WrOS/Library Drop` on Google Drive when Google Drive is connected, from the Library in read (close an open PDF or EPUB first). See *Read a PDF*.
- **Export Commonplace…** (when Outline, read or Study is showing, or the Commonplace side pane is open): opens a two-choice box for **Markdown files** (readable Markdown files in a folder you choose, defaulting to `~/Documents/Copies/Commonplace-markdown-YYYY-MM-DD`) or **WrOS library bundle** (a self-contained portable copy of Commonplace in a new folder, defaulting to `~/Documents/Copies/Commonplace-bundle-YYYY-MM-DD`). Both exports are also in `Ctrl-K` as **Export Markdown…** and **Export WrOS library…**. See *Outline notes and their places* and *On disk*.
- **Settle conflicts…**: only there when a sync service has left two copies of a scene that disagree. See *Sync & conflicts*.
- **New project…** and **Open another project…**: see *Your projects*. On the shelf, *Import a project…* brings in a project from Google Drive, a USB stick or this laptop. Choose *A draft (Word, Markdown, text)* there for a draft file, or *Open a copy…* on the shelf for a project ZIP.
- **MLA 9 paper details…** (left out of File while in read; use `Ctrl-K` or switch views): set up the details for an MLA paper before export.
- **Export…**: the manuscript as a Word file, a PDF, an EPUB or a paperback. See *Compile*.
- **Compile to Markdown** (left out of File while in read; in `Ctrl-K` it's **Compile manuscript (Markdown)**, or switch views) and **Update the project map**: see *On disk*.
- **Back up now**: the open project, to the places Settings › Backups and accounts names.
- **Writing sessions…** and **Save this session now**: your sittings, like a diary. See *Writing sessions*.
- **Move writing history out…**: only for an older project in a synced folder. See *Writing sessions*.

## Edit

- **Undo** (`Ctrl-Z`), **Redo** (`Ctrl-Y`), **Cut** (`Ctrl-X`), **Copy** (`Ctrl-C`), **Paste** (`Ctrl-V`) and **Select all** (`Ctrl-A`): in the page you're writing. With no scene open, **Undo** and **Redo** work on the project's list of scenes: that's how a scene you just deleted comes back. In Outline, **Undo** takes back the last change to the list or to a note's connections.
- **Find and replace…** (`Ctrl-F`): in this scene; press it again for the whole project.
- **Search the whole project…** (`/`): a word or phrase in every scene and note, with replace. See *Find & replace*.
- **Italic** (`Ctrl-I`) and **Bold** (`Ctrl-B`): on the selection or the word at the cursor, and off again.
- **Format ›** makes the paragraph at the cursor, or the selected ones, something else: **Large heading**, **Heading**, **Small heading**, **Ordinary text**, **Quotation or poem**, **List**, **Numbered list**, **In the middle** or **On the right**. **New line in the paragraph** goes on in a new line. **Insert picture…** puts in a JPEG or a PNG, with words under it. See *Writing*.
- **Insert footnote here**.
- In Outline, the menu adds **Place existing item…**, **New child…**, **Make card…** (`Shift-C`), **Item locations** (`I`), **Remove this placement** (`Delete`), **Delete item everywhere…** (`Shift-Delete`) and **Unfiled**. A note can sit in more than one place and stays one note. See *Outline notes and their places*.
- While placing an item in Outline, `Ctrl-K` hides **Item locations**, **Remove this placement**, and **Delete item everywhere…**, while **Edit** still lists them and rejects them until you press `Enter` or `Esc`. Outline actions also wait while a Connections panel or source editor is open.
- In Outline, the menu also adds **Connections** (`c`). **Add relationship…** (`A` in Connections), **Add type…**, **Types and fields**, **Incomplete items**, **Conflicts**, **Edit query…** and **Show placements** are in `Ctrl-K`. See *Connections, types and queries*.

## View

- **Open a view ›** (on the graphical desk, while fewer than four views are open): **Open Write beside**, **Open read beside**, **Open Outline beside**, **Open Study beside**, **Open Write below**, **Open read below**, **Open Outline below**, and **Open Study below** open views that are not open yet. So do **Open the second editor beside**, **Open Help beside**, **Open the tutorial beside**, **Open Music beside** and **Open the pins beside**. `Ctrl-K` can open those below as well.
- **Arrange views ›** (on the graphical desk, with two or more views open): **Focus next view** (`Ctrl-Alt-Tab`), **Swap with next view** (`Ctrl-Alt-S`), **Equalise views** (`Ctrl-Alt-E`), **Show as tabs**, **Show as a stack** or **Show side by side** (`Ctrl-Alt-T` goes from one to the next), **Split left-right**, **Split top-bottom**, **Set split to 50:50**, **Set split to 60:40**, **Set split to 70:30** (when the focused split can take a preset), and **Close this view**.
- **Desks ›** (on the graphical desk): **Go to desk 1** to **Go to desk 4** for the ones with views on them, and **Take this view to desk 1**, **Take this view to desk 2**, **Take this view to desk 3** and **Take this view to desk 4**. With a second screen connected, **Take this view to the next screen** too. See *Four desks* in *The graphical desk*.
- **Toggle focus mode** (`Ctrl-D`, when two or more views are open) gives the active view the screen or restores the layout. The four directional focus moves (`Ctrl-Alt-Arrows`: **Focus view left/right/up/down**) and four divider moves (`Ctrl-Alt-Shift-Arrows`: **Move divider left/right/up/down**) stay on their keys and in **Find anything** (`Ctrl-K`).
  On the text console, the menu leaves out these commands. Switch views with the tiles or Ctrl-K. See *The graphical desk*.
- The W r O S tiles switch views: **Write** (`Super+1`) returns to the manuscript, **read** (`Super+2`) shows works and editions, **Outline** (`Super+3`) opens your personal outline, and **Study** (`Super+4`) opens cards. You can also use **Find anything**.
- In read, press `F` to edit the active filter. An empty filter shows all works. Use `Page Up` and `Page Down` when the list spans several pages.
- **Quote into draft…** (`q`): while reading an EPUB or PDF with text selected, preview the quote and citation before inserting into Write. See *Read an EPUB* and *Read a PDF*.
- **Study** opens cards made in Outline notes. Press Enter to reveal an answer, then choose a grade from 0 to 5. Press F for a tag or saved search. The S tile takes its theme colour when cards are due, and the upper bottom bar shows how many are left today.
- Outline opens to **Today**. Press `N` to add a note, `Enter` to edit or save, and `Esc` to cancel an edit. Use `↑` and `↓` to choose a note, `→` to open its children, and `←` to go back. `P` shows named pages, where `N` adds a page. `T` returns to Today.
- **Outline beside Write** opens the notes tagged for this project. A note created in that list receives the project tag. Press `Esc` outside an edit to return to the manuscript, or select the W tile. You can also click either pane.
- Press `I` for a note's details, including its tags, fields and links. `@` adds a link by title, `O` opens linked notes, and `B` opens backlinks. Press `#` to tag a note. Use a built-in name like `book` or the title of a named page.
- Press `/` to search, `S` to save a search on the selected note, and `R` to run that saved search. Use a phrase, `#tag`, `@title` for backlinks, or `field=value` when the selected note has that field.
- In **Settings › Backups and accounts › Backups**, create an encrypted Commonplace backup and restore earlier Commonplace snapshots to a separate folder.
- The same page can keep a complete copy of projects in the new format and all of Commonplace on Google Drive. *Bring back from Google Drive* gets them back on another laptop. Move an older project to the new format to include it. See *Sync & conflicts*.
- **Focus mode** (`Ctrl-D`): the page fills the screen. Urgent warnings appear on the bottom line when needed. `Ctrl-D` again brings back the bars and panes.
- **Show the outline** / **Hide the outline**: the outline column, without entering focus mode. It has no key of its own unless you give it one in Settings › Look and keyboard › Keyboard.
- **Show the pins sidebar** / **Hide the pins sidebar**. See *Pins*.
- **Hide Outline beside Write** closes the project notes pane.
- **Show the second pane** / **Hide the second pane** (`F11`): a second document you can edit beside the first.
- **Writing view ›** opens beside the menu:
  - **Page** (`Ctrl-P`): the chapter as it will print, to write on. See *Writing*.
  - **Page beside** (`Ctrl-Alt-P`): the same page next to the text. It follows you.
  - **Source of this scene**: the scene as Typst, the language that makes the printed page. See *Writing*.
  - **Open a scene beside…** (`v`).
  - **Choose second document…**: which document the second pane shows.
- **Themes…** (`F9`) and **Workspaces…**.

## Project

- **New scene…** (`n`), **New chapter…** (`c`), **New part…** (`p`) and **New folder…** (`N`). If your project calls its parts acts, the row says so.
- **Rename…** (`r`) and **Delete…** (`d`): the file is renamed to match; deleting moves it to the Trash and asks first.
- **Empty the Trash…** replaces Delete when the Trash itself is selected. It permanently removes the items counted when the question appeared.
- **Restore from the Trash** (`u`): with something in the Trash selected.
- **Move up** (`K`) and **Move down** (`J`): you can also drag rows with the mouse.
- Switch to Write to move, rename, restore or delete a selected project item.
- **Scene details…**: how far along the scene is, its point of view, what happens in it, its word goal, and whether it goes in when you export. See *The outline*.
- **Scene history…** (`H`): the scene's versions from the timeline and saved copies. See *History & recovery*.
- **This project ›** opens these rows:
  - **Where this project is kept…** shows the folder, sync and backup status, and lets you open the folder or move the project into `~/Documents`.
  - **Save a copy (one file)** saves a ZIP with the project name and date in `~/Documents/Copies`.
  - **Goals…** sets the word targets for the project and for each day, and a day to be done by if you have one.
  - **Forget history…** clears what the project said before. To clear its history on Google Drive, keep project sync on until Drive confirms. See *History & recovery*.

## Tools

- **Start a sprint…** / **Stop the sprint**: see *Sprints & targets*.
- **Start the timer** / **Pause the timer** (`F2`) and **Reset the timer** (`F3`): the Pomodoro.
- **Read aloud**, **Read chapter aloud** and **Read manuscript aloud**. See *Revision*.
- **Music player…** (`F7`): while music is on.
- **Dictionary and thesaurus…** and **Writing checks…**.
- **Revision ›**: Notes and TKs (`Ctrl-T`), Next TK or note, Next scene still in draft, Turn echo words on or off, Check names, Corkboard, Footnote navigator, Read footnote at caret, Continuity tracker, Draft milestones, Revision notes and Prose and revision dashboard.
- **Notes ›**: read (`Super+2`), Look up the name here (`Ctrl-O`), Pinboard, Pin this document, Writing journal, Scratchpad, Session handoff, Project sources, Add a source, Import sources, Project sources timeline and Resolve source conflict.
- **Progress ›** holds Progress (the project's word count and pace), Goals, Calendar, Sprints, Edits, Collection, Challenges and Story Spark. In Edits, `f` toggles footnotes for the Progress page and the lower bar's project and daily counts.

## Settings

**Writing**, **Look and keyboard**, **System**, **Backups and accounts**, **Updates and recovery** and **Music**: each opens Settings on that group, in a box over the page. See *Settings*.

Under **Updates and recovery › Updates**, choose **Firmware for a new device** to look for matching firmware for a device you've plugged in. When offline, plug in a WrOS USB stick before you choose the row. See *WrOS*.

## Help

- **Help…** (`?`, or `F1` from anywhere): this.
- **Interactive tutorial…**: lessons you do, not read.
- **License…**: free to use, even for work you sell. Credit is all it asks.
- **Donate…**: GrimoireTUI, which WrOS is built on, is free, and a tip on Ko-fi is always appreciated, never required.
- **About WrOS**: what it's built on and who made it, and the license.
