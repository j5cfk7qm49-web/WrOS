# RC37: Grimoire's boxes, the new project form and the welcome page

Draft: not yet approved by the owner.

The owner chose the boxes from pictures: take Grimoire 0.10.1's redesigned boxes in WrOS's look, one commit per box, so each
can be dropped alone. This document says how they are built and lists each choice the pictures didn't settle.

## What comes over

| Box | From Grimoire | What WrOS keeps or changes |
|---|---|---|
| Corkboard | whole screen, three lines a card, target bar, light one person's scenes, the whole project on one board | opens when a part has no scenes yet |
| Goals, progress | a day to be done by, words a day worked out from it, this week and each chapter | `finish_by` in `project.toml`; RC36 ignores it and keeps it |
| Writing sessions | a scene brought back as it was then or before | an installed WrOS keeps one timeline, so it says "entries" and never asks to turn sessions on |
| Scene details | what each row is for, mouse, a box for title pages | |
| Export, manuscript look, paperback look, ebook details, author details | the same rows and words | *Paper details…* (MLA 9) and the `p` preflight stay; a paper's PDF is made by Typst |
| New project | name, shape, what the big pieces are called, the outline drawn beside them | WrOS's shapes and four new ones |
| Welcome page | the picture and the ways in | see below |

Not taken: the example book, a Quit row, and the redesigned boxes that weren't in the pictures (conflicts, recovered words,
kept copies, names, taught words, scene history). Those stay WrOS's own.

## How they are built

- `overlays/kit.rs` draws every new box: a sheet, a form, a row, a field. A box says what can be clicked while it draws, and a
  click is nearly always a key. Boxes that aren't new keep their own drawing.
- All of them open over the whole desk (`Overlay::over_the_desk`), in the shared layer the menus use. On the console and in a
  plain terminal they open over the window, as before.
- Settings are changed one value at a time (`novel_toml::save`). Unrelated comments and keys keep their order.
  Removing a setting also removes its inline comment. Replacing a multiline value can remove comments inside it. A file with a mistake in it is left alone, and the box says which line it is.
- Hints in the new boxes say "Enter" and "Esc". Older boxes say "↵" and "esc".

## New shapes

| Shape | Starts with | In `project.toml` |
|---|---|---|
| Poetry | three parts of ten poems; a poem is a chapter, so it starts a page and is headed by its name | `template = "poetry"`, `[manuscript] chapter_heading = "title"`, `first_paragraph = "flush"` |
| Memoir | three parts of eight chapters, three scenes each, 70,000 words | `template = "memoir"` |
| Non-fiction | an introduction, three parts of three chapters, an afterword, three sections each, 60,000 words | `template = "non-fiction"` |
| Article | opening, body and ending with no chapters, 1,500 words | `template = "essay"` without the MLA layout, so RC36 treats it right |

RC36 opens all four. It calls a new poem a chapter.

## The welcome page

The first start still makes a project and opens it, as it does now. The page lies over that desk. It owns `↑`, `↓`, `Enter` and
`F1`. Every other key closes it and does what it does on the desk, so nobody has to answer it and nothing typed is lost.
*Welcome page* in `Ctrl-K` shows it again. It isn't in the menu, because the menu was to stay as it is.

## Choices for the owner

1. The page shows on the first start only. Leaving out one line in `src/main.rs` makes it a `Ctrl-K` page alone.
2. `Tab` no longer changes the shape in the new project form. It goes to the next row, as in every new box.
3. An empty name starts *Untitled*. Before, `Enter` did nothing.
4. The word counts and the number of chapters in the four new shapes are proposals.
5. Poetry, memoir and non-fiction get the same notes, front matter and back matter folders as a novel, Characters and Places
   included, because WrOS adds missing ones when a project opens.
6. *Paperback look…* and *Ebook details…* are also in *Settings › Writing › Manuscript* and `Ctrl-K`, beside the two that were.
