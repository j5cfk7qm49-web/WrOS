# RC37: one file for the whole project

**Draft: not yet approved by the owner.** The layout (one book file, one Typst text per chapter, a hidden
ID per paragraph, plain `.typ` copies, ask when in doubt) was accepted on 2026-12-24. How it is built into
the app, described here, is new.

## What a writer gets

- A checked snapshot holds chapters, scenes, characters, places, notes, research and front and back matter.
  Newer edits can still be in the change log. Pictures, exports and dated copies live separately.
  Copy the whole project folder for a backup. A snapshot alone can miss recent writing.
- Each chapter is ordinary Typst text, and a plain copy of it lies beside the book for any other program.
- When two devices changed the same chapter in a risky way, WrOS keeps both and asks.
- An old project is converted once, into a new folder. Nothing the writer made in the old folder is touched. WrOS adds one small
  note in its `.grimoire` that says where the project went.

## The choice that shapes the rest: working files

Every part of the app reads and writes a folder of small text files: the outline, moving, Trash, export, checks,
footnotes, citations, pins, sprints, history, import, Story Spark. There are about 1,200 places. Rewriting all of
them at once is the most dangerous way to change where words are kept.

So the folder stays, as the **working files**, and the book file stands behind it:

```
the page  →  working files (as today, guarded saves)  →  book file (Typst, paragraph IDs, history)
                                                          →  typst/ copies, Drive
```

- Normal saves append the changes to `changes.wros`. From time to time WrOS folds the log into a new
  `book.wros` snapshot. Opening the project reads the snapshot and any later changes.
- When the book file changes from outside (another device, a restored backup, an earlier version), it writes the
  working files that differ, with today's guarded saves and history.
- Words are therefore on the disk twice, each able to restore the other. A crash between the two steps loses nothing:
  the next opening sees which files differ from the last record and takes them in. A crash while the book was writing the
  working files left a note of what was to be written. That is settled first, from the saved book, so half of it is never
  taken in as the writer's own change.
- That always comes first. Another device's book file is judged only once the book has taken in the folder, so an edit that
  was saved just before a crash counts as this laptop's own, and a different one from there is asked about.

Costs: about twice the text on disk (a 100,000-word project is about 0.6 MB of text), and one conversion step
between what is typed and what is stored. That step must be exact, so it is built to be checked: see *Exact both ways*.

Weighed against: (a) the app reading Typst everywhere, which means rewriting eight parsers, three exporters and
about 1,200 file accesses before the first book can be saved; (b) a store with no working files, which also ends
search by other programs and today's crash recovery. Either can still be done later, one part at a time, because the
book file does not depend on the working files.

**Differs from the groundwork:** it suggested a new folder *without* `manuscript/`, so that rc36 would not show an
empty project. With working files, rc36 shows the complete project instead, and what is written there is taken in when
this version opens it again. So `manuscript/` stays.

## On disk

```
My Novel/
  project.toml, manuscript/, characters/ …   working files, as today
  typst/manuscript/01-Part/02-Storm.typ      plain copy of each chapter and note
  .grimoire/book/
    id                 which project this is, and its number (Forget history adds one)
    book.wros          checked snapshot
    changes.wros       changes since the snapshot
    book.before.wros   the one before it
    seen.json          fingerprints of the working files and copies at the last save
    waiting/<device>   the newest file from each other device, while a question is open
```

`book.wros` starts with a line naming the format, its version and a checksum; the rest is Loro's own snapshot.
A file with an unknown version is refused, never guessed at. One program at a time may write (a lock in the folder). A drive without file locks, such as some network
drives, can't hold a second program off, only a second window of the same one.

## In the book file

| Part | Holds |
|---|---|
| `book` | format version, project ID, book number, title |
| `texts` | one entry per chapter, note or page: its text box, kind, folder, whether it is deleted |
| `scenes` | one entry per scene: its chapter's part, file name, the lines above the text (title, status, point of view, target, left out of export, anything unknown) |
| `files` | small project files that aren't prose: `project.toml`, sources, pins, story facts, dictionaries |
| `carried` | the list of moves between texts |

A chapter's text holds its scenes, each beginning with a line `#scene("id")`. Scene lines are ordinary Typst; the
template decides whether a break shows. A scene's details never appear in the prose.

An entry is never removed, only marked deleted. Trash and restore work on the mark.

## Exact both ways

`grimoire_core::typst_text` turns working text into Typst and back.

- **One line is one paragraph** in the working files; a blank line separates paragraphs in Typst. *n* line ends
  become *n+1*, so blank lines come back as they were.
- Italics, bold, headings, quotations, lists, links, pictures, footnotes, citations, private notes and scene breaks
  each have one Typst form. Every other sign that Typst would act on is escaped.
- **Checked, not hoped.** Each paragraph is turned back at once. If it isn't letter for letter what it was, it is stored
  as `#md("…")` instead, which prints its words and comes back exactly.
- Typst that has no working form (a table, a formula, a `#let`) is kept as a block of source, unchanged. So nothing
  another program or the Typst view writes can be lost by going through the working files.
- For source Typst can read, going to working text and back gives the same source, letter for letter. Only a backslash
  that did nothing (`Lamp \- eggs`) can go.
- **Source Typst can't read** (a bracket or a comment that never ends) can't come back the same: it is only ever stored
  inside `#md("…")`. No letter of it is lost, and it turns into the same working text again. Only the paragraphs that
  can't be read become a block. The others stay what they are, unless one of them leans on the broken one. Then all of
  that text is shown as source.

## Paragraph IDs

As accepted: a paragraph is a run of non-blank lines of the Typst text. Each line of the working files is one, because the
converter puts a blank line between them. Its ID is a mark on the break before it, and the ID follows the
words. The book file works out which letters survived from the old and the new text (common words first, then letters),
and gives each paragraph the ID most of its surviving letters had.

A paragraph that disappears is remembered for the session. If its words come back, by Undo or by pasting them in another
chapter, they get their ID back, and a move between texts is written in the list. A copy gets a new ID.

## Two devices

The 15 corrected rules in full, as one function with no screen and no network: `judge(mine, theirs) → take, keep, or
ask about these units`. Details of scenes, folder names and the small files are judged like text: changed on one side
is taken, changed the same is kept, changed differently is asked about. Each opening of the book uses a new random Loro ID.

Built and tested with simulated devices. The screens stay simple, as decided.

## Converting an old project

1. Refuse while anything is unsettled: unsaved words, recovery copies, conflict copies, files that can't be read as text,
   half-finished moves. Say which.
2. Refuse if this project was converted on this laptop before, and offer to open the new one. A mark in the data folder
   and one in the old project say so.
3. Copy into a hidden folder beside the old one, make the book, write it, open it again, and compare every word of every
   scene in order. Stop on any difference.
4. Record the destination in the list and write a sync guard in the old folder before publishing the new one.
   A stop before publication leaves the old folder intact. Retrying on the same laptop clears its unfinished copy
   and guard. A stop right after publication leaves the guard in place and the list leads to the new project.
   The old project cannot sync during that gap. The list and each source conversion are serialized on Linux.
5. The new project has a new identity, so it gets a new Drive folder. The old one stops syncing and stays until the
   writer deletes it.

## What it does not do

- Two devices online at the same time, and conversion on more than one laptop.
- Reading the book file from the phone prototype. It keeps reading working files.

## Order of work

1. The converter, with its report. 2. The book file: safe writing, IDs, copies. 3. Taking in and writing out working
files. 4. The judge with simulated devices. 5. Conversion. 6. The app: opening, saving, status, help. History, Forget and
Drive are in the history slice.

## Open questions for the owner

1. Working files beside the book file (above): fine for RC37?
2. May the plain copies sit in a visible `typst/` folder?
