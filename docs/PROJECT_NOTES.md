# How project notes are stored

Pins, the journal, goals and the other tools beside the text each keep a small file in the
project. This page says what each file holds and what WrOS does when one is damaged. The
help covers how to use them.

A project's words are never in these files. They hold places in the project, choices and
counts. Notes that a writer types are ordinary Markdown files of their own.

## Rules for every file

- They are in `.grimoire/writingdeck/`, except the notes themselves. The folder has the
  project's former name, so that older versions still find it.
- Each has a version number. A file that WrOS can't read, or that a newer version wrote,
  is left exactly as it is, and the tool says that it isn't available. WrOS never starts
  an empty one over it.
- A save checks that the file is still the one it read, writes a new copy beside it and
  swaps the two. If another program changed the file meanwhile, both are kept and WrOS
  asks for a reload.
- A link that leads out of the project is refused.
- Drawing the screen never reads or writes them.
- `grimoire wros check-config FOLDER` checks them and changes nothing.
- This isn't a lock against other programs, and not a backup. Two files are never saved
  as one step.

RC37 and RC36 allow up to 64 MiB for pins, the Scratchpad, productivity settings, Story
Spark and scene versions. The other files stop at 1 MiB. RC35 can't open one of the five
once it is over 1 MiB.

## What is where

| Tool | File in `.grimoire/writingdeck/` | Help |
|---|---|---|
| Workspaces | `layout.json` | 28 |
| Pins | `pins.json` | 29 |
| Journal | `journal/YYYY-MM-DD.json` | 30 |
| Scratchpad and handoff | `workflow.json` | 31 and 32 |
| Goals, calendar, sprints and collection | `productivity.json` | 33 |
| Words and time recorded | `ledger/YYYY-MM-DD/`, older parts in `ledger-archive/` | 33 |
| Daily challenges | `challenges/YYYY-MM-DD.json` | 33 |
| Story Spark | `spark/state.json`, `spark/daily/`, `spark/assignments/` | 34 |
| Revision notes | `annotations.json`, `review-notes.json` | 38 |
| Named versions and scene versions | `milestones.json`, `variants.json` | 39 |
| Continuity and who knows what | `continuity.json`, `knowledge.json` | 39 |
| Writing checks | `checks.json`, `review.json`, `prose-settings.json` | 35 and 37 |
| Tutorial | `tutorial.json` | 28 |

Shortcuts belong to the laptop, not the project. See
[KEYBOARD_SHORTCUTS](KEYBOARD_SHORTCUTS.md).

## Workspaces

`layout.json` has five slots: Drafting, Planning, Research, Revision and Focus, and any
that the writer adds. Each keeps the two open documents, where the cursor, selection and
scrolling were in each, the sizes, whether the outline and focus mode were on, and which
pins it shows. It doesn't keep the undo history.

- When WrOS starts, the place where the writer last wrote wins over an older place in the
  workspace. Choosing a workspace by hand restores the workspace's places.
- `pin_ids` with no value means every pin, an empty list means none, and a list means
  those.
- A starter (`b` in Workspaces) makes one empty note, such as
  `notes/workspaces/planning.md` or `research/workspace.md`, and never replaces one that
  is there.
- The file still holds the list of widgets of the old dashboard, so that older versions
  can read it. Nothing shows them.

Two panes never edit one file. Opening a document that is already open moves to its pane,
also when it is reached through a link. If a rename outside WrOS makes two open
documents one file, WrOS stops saving both, keeps the words and says so.

## Pins

A card holds the path of a note, where to look in it, how it looks and where it shows. It
never holds a copy, so an edit in the note shows on every card.

- A place in the note is a heading or a quotation of at most 512 characters. If it is gone
  or there twice, the card says so and doesn't guess.
- Putting a card away or in the Trash never touches the note.
- Moving the selection or scrolling is saved with the next real change.
- WrOS still reads the old **Dashboard** place for a card. It can't be chosen any more.

## Journal

The day's facts and the writer's own words are apart:

- **Facts** are in `journal/YYYY-MM-DD.json`: the project's word count at a moment when
  everything was saved, the time with its offset, and the change since the project was
  opened, if that is known. WrOS only adds facts. A day holds up to 1,024.
- **Reflections** are `notes/journal/YYYY-MM-DD.md`, ordinary Markdown that starts empty.

A fact is noted at the first saved change to the text, then at most every ten minutes
while the text changes, and when the project closes. Opening the journal or saving a note
makes none. A count that isn't known is left out, never written as zero. If a fact can't
be saved, WrOS says so before it closes.

## Scratchpad and handoff

- Each scratch note is `notes/scratchpad/000001.md` and so on. The handoff is
  `notes/handoff.md`.
- `workflow.json` has the list, the linked scenes and what became of each note.
- Making a scene from a note writes down first what is about to happen, then makes a new
  scene, `manuscript/90-Scratchpad-000001.md`, then marks it done. If WrOS stops in
  between, asking again finishes the same scene and never makes a second one. The note
  stays as it was.
- If the scene that is there differs from the note, WrOS changes nothing and says so.

## Words, time and goals

Counts come from the edits themselves, not from comparing files. Each edit is noted as
typed, pasted, replaced, undone or brought back.

- A word is anything between spaces with a letter or a digit in it. This differs a little
  from the count in the status bar.
- Time is the gap between two edits in the same document, if it is at most the idle limit
  (60 seconds unless changed). It is not proof of typing.
- An edit over 256 KiB keeps its size, but its words are unknown. A total that depends on
  it says so.
- Parts are small files of at most 1 MiB. From 1,024 files or 8 MiB on, days before today
  are folded together, and the originals go to `ledger-archive/`.
- A crash can lose the last edits' counts. It doesn't lose the words.
- If counts can't be saved, WrOS asks before it closes.

A day's challenges are fixed when they are first shown, with the date and time zone they
were made in. Changing the filters changes later days only. A task that WrOS can't measure
is done when the writer says so, and is marked that way.

## Story Spark

The plots and exercises are part of the program. [CHALLENGE_LIBRARY](CHALLENGE_LIBRARY.md)
says where they come from. The state file holds only their numbers, the filters, the last
128 results, 64 favourites and 128 dismissed pairs.

- A day's result is fixed in `spark/daily/YYYY-MM-DD.json` with its time zone. A new draw
  doesn't replace it.
- Saving a result makes `notes/sparks/….md`. A new scene from it starts empty and stays out
  of exports. As with the Scratchpad, WrOS writes down what it is about to make first, so
  that asking again finishes it.
- A newer collection of plots never changes the words of an older result. If one is gone,
  WrOS says so.

## Revision notes, versions and continuity

These find their scene by a number of its own, not by its path, so they follow a move
inside WrOS. [STORY_IDENTITIES](STORY_IDENTITIES.md) describes the numbers and
[PASSAGE_RESTORE](PASSAGE_RESTORE.md) how one passage is restored. Both pages will join
the history page once RC37's work on history lands.

## Earlier pages

The archive has the full pages this one was made from, with their test lists:
[workspaces](archive/WORKSPACES.md), [pins](archive/PINS.md),
[journal](archive/JOURNAL.md), [Scratchpad and handoff](archive/WORKFLOW.md),
[goals and challenges](archive/DAILY_CHALLENGES.md) and
[Story Spark](archive/STORY_SPARK.md).
