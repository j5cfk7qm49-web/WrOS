# On disk

A project is an ordinary folder you can open, copy and back up without WrOS. *Project › This project › Where this project is kept…* shows its location, sync and backup information. From there you can save a ZIP copy in `~/Documents/Copies` or move a project into `~/Documents`. See *Your projects*.

Keep projects side by side. WrOS also lists older projects nested within its usual search depth and projects you opened recently. It checks even hidden and deeper folders for other projects before deleting one.

## The folder

| Path | What it is |
|---|---|
| `project.toml` | the title, author, word targets, and export details |
| `Project-Format.md` | the guide to how the project is laid out |
| `manuscript/` | the story: parts, chapters and scenes |
| `characters/`, `places/` | the notebook |
| `notes/`, `research/` | more of the notebook |
| `front-matter/`, `back-matter/` | pages before and after the story, by edition |
| `template-sheets/` | Character and Setting sketches to copy (`f` on one in the outline) |
| `pictures/` | the pictures you put in scenes |
| `dictionary.txt` | words spellcheck accepts in this project |
| `cover.jpg` | the EPUB's cover, if you add one |
| `exports/` | what Export writes |
| `project.md` | a map of the project, if you ask for one |
| `.grimoire/` | history, recovery, the Trash, and where you left off |
| `.grimoire/book/` | the book file WrOS keeps behind the folder |
| `typst/` | a plain copy of each chapter and note, for reading in other programs. Google Drive sync leaves out the generated copies |
| `.grimoire/project-id` | the ID used to find the project's writing history |

A project from RC36 or earlier gets `.grimoire/book/` when you move it to the new format. If you made a `typst/` folder there yourself, move that folder out first. See *Your projects*.

Folders are containers, at any depth, and `.md` files are scenes or notes. A leading number like `01-` sets the order and is hidden in the outline.

Names without a number come after the ones that have one, in the order you'd expect: *Chapter 2* before *Chapter 10*, *apple* before *Zebra*. So a folder of scenes from another app reads in the right order as it is. The first time you move one of them, WrOS puts numbers in front of the names in that folder.

A date or a year at the start of a name isn't a place in the order. `2024-12-24 Diary.md` keeps its date in the outline, and when you move it.

The writing journal keeps its saved facts and companion footnote counts in `.grimoire/writingdeck/journal/`.

Before rc22, `.grimoire/project-id` was `.grimoire/book-id`, and `Project-Format.md` was `Novel-Format.md`. WrOS still reads the old names and renames the files when it opens the project. The guide is titled *Project Format* in new projects.

Words you write while a project's folder is away (a stick pulled out, a network drive that dropped), and a note you leave open when the laptop locks or sleeps, wait in a `recovery` folder in WrOS's data folder: `~/.local/share/grimoire` on Linux (or `grimoire` in the folder `XDG_DATA_HOME` names, if you've set that), `~/Library/Application Support/grimoire` on a Mac, `%APPDATA%\grimoire` on Windows. They're plain files too, and they go once they're back in the project.

If WrOS can't check a recovery copy, it can wait to give a project a new ID. Check that the recovery folder can be read and try again.

If a link to a scene changes while you save, check both versions. Keeping both gives the copy its own title. Check for a second message if its revision notes need reconnecting.

If the project folder is away, try the rename, move or delete again once it returns.
If a scene is a relative link, WrOS leaves it in place when a move would change where it points.

## Two files made on request

Both are in `Ctrl-K`:

- *Update project map* writes `project.md`: every part, chapter and scene, with word counts and a link to each file, in a marked block WrOS rewrites each time. Anything you write above or below the block is left alone. From a terminal, run `grimoire index`.
- *Compile manuscript (Markdown)* writes the whole project as one Markdown file, `title-manuscript.md` beside `project.toml`, through the same compile as Export. If you wrote in the last one, it stays beside the new one, with the day in its name. From a terminal, run `grimoire compile`.

## A scene's frontmatter

The lines between `---` at the top of a scene:

- `title`: its name in the outline.
- `pov`, `status`, `synopsis`: shown on the corkboard. Statuses are idea, outline, draft, revised and done.
- `target`: the scene's word target.
- `compile: false`: keep it in the outline but out of exports.

A note can have `aliases` too. WrOS only changes the one field it means to, so Obsidian and anything else can keep fields of their own there. Aliases like `24` stay text. A synopsis that runs over several lines is fine, and so is a remark of yours after a `#`. Remarks between aliases stay when you change the list. If a scene opens with a line of `---` and ordinary words follow, they are part of the scene, not fields.

## project.toml

`title`, `author`, `target_words`, `daily_target`, `finish_by` (the day you'd like to be done, if you gave one), and `part_label` (what the project calls its parts: Part, Act, Book). Below them, tables WrOS writes for you: `[contact]` (author details), `[manuscript]` (the manuscript's look), and optionally `[ebook]` and `[paperback]`.

Before rc22, this file was `novel.toml`. WrOS still reads that name and renames the file to `project.toml` when it opens the project.

## Commonplace EPUBs

EPUB editions live in Commonplace, usually at `~/Documents/Commonplace`. Look
in `Books/<Author>/<Title>.epub` for the readable copy. WrOS keeps a second
name for the same bytes in `files/` so Commonplace's encrypted backup and
older versions can still use the attachment. If a rename or automatic refiling while
opening an EPUB was interrupted, make sure the Library opens successfully
before going back to a WrOS from before rc36. Otherwise that one may remove a
restored readable name even when it opens the Library successfully.
Readable filenames can be
restored from those verified bytes. Opening a book does this by itself
when its readable file is simply gone, for example after restoring a
backup without `Books/`. If the book also lost its record of that name,
WrOS files it again and picks a free name beside a taken one. If saving
that name fails, you can still read the saved book and WrOS tries again
the next time you open it. If several names survive or the search fails,
WrOS warns you and keeps the existing names. If a
different file sits at the recorded name, opening says so and leaves that
file alone. **Find the EPUB again…** then puts the book back under a free
name. An EPUB added before readable filenames existed stays
under its `files/` name when you open it. Add it again to give it a
readable name. If that second name holds damaged bytes,
choosing the original EPUB again repairs it, and the damaged copy is kept in
`.wros-damaged-epub/` beside `files/`, so nothing is thrown away.
If renaming a book was cut short just as another file took its old name,
check the old name first. If WrOS had to put the book back there or
found the other file under a temporary name, look in `.wros-damaged-epub/`.
If both readable names point to the same EPUB after an interrupted rename,
WrOS keeps both when it cannot tell who made the second link. This also
applies if a restore links a new readable name to an existing backup while
WrOS is trying to file it.
If both names are missing, choosing the original restores them when they
are free. If the two names point to separate copies, move the readable
copy aside and try the repair again.

Reading places and bookmarks live separately in `~/.local/share/grimoire/reader/`
by default. They stay on this laptop through a filename correction. Restoring
the Commonplace backup brings back the book and its edition.

PDF attachments open from the `files/` directory by the fingerprint of
their exact bytes. PDF page numbers and bookmarks stay in the same local
`reader/` directory as EPUB reading places, in separate `.pdf.json` files.

New PDF attachments are filed at `Books/<Author>/<Title>.pdf`, and new audio
attachments at `Audio/<Author>/<Title>.<extension>`, while keeping the matching
hard link in `files/` for snapshots and older versions. Editing an edition's
author, title, year, or label previews the updated filenames before saving.
Earlier hash-only PDF and audio attachments still open as before and can be
filed readably when you edit the edition or add the file again. Any damaged
backup copy moved aside during repair is kept in `.wros-damaged-media/`.
After an interrupted PDF or audio rename, make sure the Library opens
successfully before going back to a WrOS from before rc36. If another file took the old
name, check that name and then `.wros-damaged-media/` for the other file.
As with EPUBs, recovery keeps both names if it cannot tell who made the
second link.

If a PDF's `files/` backup link goes missing while its filed copy in
`Books/<Author>/<Title>.pdf` is still intact, opening the source recreates
the backup link from that filed copy. If write permissions prevent this,
WrOS can read the verified copy and tells you the link needs repair.

The complete copy of your projects and of Commonplace is in `WrOS-Copy` on Google Drive, if you
turned it on. Projects in the old format aren't in it. Its files have long names made of letters and numbers, and only WrOS puts them
together again. See *Sync & conflicts*.

Library drop inboxes live at `~/Documents/Library Drop` on this laptop and `WrOS/Library Drop` on Google Drive.
WrOS leaves the originals there. Commonplace keeps a receipt for each
confirmed drop so you can see which copies you already have. Choosing
**Open existing copy in Library** also shows a warning if the readable
PDF or audio copy has a different size from the saved file. If the edition
opens but WrOS can't save a receipt, it tells you the drop may appear again.
If WrOS can't restore a missing Library link, it leaves the drop unconfirmed.
Check Library write access and try again.

Graphical desk layouts stay on this laptop. WrOS saves them per project and
screen setup under `~/.local/share/grimoire/desk-layouts/` by default.
If a project's layout file fills up, WrOS makes room for the current setup by
dropping layouts it saved least recently.

## Commonplace Markdown exports

Choosing **File › Export Commonplace… › Markdown files** (or **Export Markdown…** in `Ctrl-K`) writes a self-contained folder of readable Markdown files (`INDEX.md`, one file per top-level page, and `unfiled.md` for Unfiled notes). The files go in a numbered folder inside the folder you choose, such as `export-0001`, and `LATEST.txt` beside it names the newest complete one. Each new export adds the next number and then removes the older numbered folders that WrOS made, so a stopped export never leaves you without a complete copy. A file or folder you save beside the numbered export folders is left alone, even one named like `export-0042`, and so are the pages an older WrOS exported straight into that folder. Anything you save inside an older numbered export folder is removed with it when a later export cleans up. Now and then an older folder stays. If something was still reading it, a later export removes it. If WrOS had to put another program's `LATEST.txt` in there to save it, WrOS leaves it for you. If the folder holds a `LATEST.txt` that WrOS did not write, WrOS refuses the folder and leaves it untouched. The default destination is `~/Documents/Copies/Commonplace-markdown-YYYY-MM-DD`. WrOS refuses any path equal to, inside, or above `~/Documents/Commonplace` (including `store/` and `files/`) or the open project folder, so an export can never overwrite live data. The background readable copy at `~/Documents/Commonplace/readable` stays separate from this manual export. It keeps the text below each top-level heading as well as nested notes, and repairs incomplete copies when you reopen. `~/Documents/Commonplace/readable` must be a real folder, not a symlink. If it is a symlink, replace it with a real folder and reopen the library to resume updates. See *Outline notes and their places*.

## WrOS library bundles

**File › Export Commonplace… › WrOS library bundle** (also **Export WrOS library…** in `Ctrl-K`) writes a versioned, self-contained copy of Commonplace to a new folder. It defaults to `~/Documents/Copies/Commonplace-bundle-YYYY-MM-DD`, adding `-2`, `-3` and so on if that folder already exists.

Every change to a note is saved in a small file of its own. When about five thousand have built up, WrOS waits until no note has been saved for ten minutes and nothing has been typed for a minute, then gathers them into one checkpoint. It keeps the checkpoint before that one too. If a checkpoint can't be saved, your notes stay as they are and WrOS tries again an hour later. If Commonplace couldn't open again after that, WrOS tries every hour, once nothing has been typed for a minute, and says *Could not open Commonplace* until it works. Opening it yourself tries at once.

If checkpoint information is missing or a save needed for recovery cannot be verified, WrOS stops the export. Keep the original library folder intact, including its journal and checkpoints.

Each bundle holds the checked authority checkpoint, streamed versioned records, available source files in `blobs/`, a verified manifest and a `COMPLETE` marker. Derived caches, local reader places, settings and the separate `device-id` file stay out of the bundle. The manifest includes the exporting device ID as `exported_from_device` when available. A restored copy gets a fresh ID. Missing source files never stop the export; the summary lists how many are missing and their hashes.

Before it reads a bundle, WrOS checks its size, since it may come from someone else. The list of what's in it can be up to 64 MiB, and WrOS won't export a bundle with a longer one. If checking its notes looks likely to need more memory than the laptop has free, WrOS says about how much. That can change, so close other programs and try again.

If WrOS reports that a restored library was activated but could not be verified or synced, keep the bundle and the new folder. Check the restored folder with `grimoire wros outline list NEW_DIR` before trying another restore.

From a terminal, inspect or restore a bundle into a brand-new folder without touching your live Commonplace:

- `grimoire wros outline export-bundle DEST` writes a bundle from the terminal.
- `grimoire wros outline inspect-bundle BUNDLE` checks checksums, conflicts, unresolved references, missing blobs and blockers without writing anything.
- `grimoire wros outline restore-bundle BUNDLE NEW_DIR` restores into a new empty folder outside Commonplace with a fresh device ID, then proves the restored store opens against a temporary cache. Add `--require-blobs` to refuse bundles with missing source files. Use `grimoire wros outline list NEW_DIR` to read it.

## Your settings

Kept in `~/.config/grimoire/`: `settings.toml`, `theme.toml`, `music.toml`, and `dictionary.txt`, your spelling list for all projects.
