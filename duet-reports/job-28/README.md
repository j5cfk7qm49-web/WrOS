DUET REPORT 28

**7 real faults, each with a test that fails on `b3c5de9b`. None of them loses words.** Start with 1: a pasted list with dots in front is enough, and then a project from RC36 has no milestones and no editing notes in the draft, and nothing in it can be renamed, moved or deleted. 2 of the 7 are in RC36 too. The tests are on `duet/from-rc36` (7 tests), and nothing but tests and one small project for them is added there.

# From RC36 to RC37 and back

240 projects made with RC36's own app went through the draft and back. Every word of every scene and note came along, once, with its history, Trash, pins and notes. The old projects open in RC36 as they were.

| | Test | What the writer sees | RC36 |
|---|---|---|---|
| 1 | `from_rc36::a_milestone_from_rc36_with_a_list_in_it_opens` | They once pasted a list with `•` in front of each line, and kept a milestone of the book in RC36. In the draft, Milestones is empty and says "milestone word count disagrees with saved snapshots". All editing notes are gone from view. Renaming, moving, deleting or bringing back any scene is refused. If a conflict copy is waiting, it can't be settled, so the project can't move to the new format either. The files are whole, and RC36 still shows everything. | no |
| 2 | `from_rc36::a_project_from_rc36_keeps_its_title_when_it_moves` | They started with an empty project, which has no title of its own but its folder's. After the move the book is called "The Lamp (new)": at the top of the outline, on the title page of every export, and in the exported file's name. | can't move |
| 3 | `from_rc36::a_copy_whose_scene_was_deleted_can_be_kept` | A scene has a copy from Drive or the other laptop beside it, and they deleted the scene. The box for the copy offers "Keep both". It answers "couldn't settle it: it isn't in its folder any more". "Take the parked copy" works. | no, it keeps it |
| 4 | `from_rc36::the_plain_copy_of_a_chapter_has_the_order_of_the_outline` | They have `Scene 1`, `Scene 2` and `Scene 10`, without numbers in front, as after bringing a book in from another app. In the plain Typst copy the chapter goes 1, 10, 2. The same happens from the 100th scene of a chapter on. The app and its exports have the right order. | has no copies |
| 5 | `from_rc36::a_project_with_many_scene_variants_can_move` | They kept many other versions of scenes, more than a megabyte together. The project can't move: ".grimoire/writingdeck/variants.json too big for the book". Nothing they can do to settle it is named, and waiting doesn't help. | can't move |
| 6 | `from_rc36::a_novel_can_have_a_third_milestone` | Their novel has 84,000 words. Two milestones are kept, and the third is refused: "metadata exceeds 1 MiB; original preserved". | yes |
| 7 | `from_rc36::recovered_words_restored_from_the_trash_can_be_seen` | After a crash they choose "Keep the saved versions", and the recovered words go to the Trash. Later they press `u` on them there. WrOS says "restored Scene One", and the words are nowhere to be seen. They are back only when the project is opened the next time, in the box that asks about recovered words. | yes |

"Yes" means that the same test ran on `v0.1.0-rc36` and fails there. 1 and 3 ran there too, and pass.

## Where each one is

Line numbers are those of `b3c5de9b`.

1. `crates/grimoire-core/src/milestones.rs:212`. `validate` counts the words of every saved scene again and refuses the whole file when the sum differs. `count_words` changed since RC36: a lone `•` is no word any more (`is_sign` in `notes.rs:379`), nor is `{.center}`, and `%%` in a block of source is counted now. Everything that renames or moves goes through that file, and so do the editing notes. Of the 240 projects, 112 had milestones, and 59 of those were shut this way. My projects are full of signs, so a real book meets it less often. **It goes the other way too:** a milestone that the draft keeps of such a text is refused by RC36, with the same words.
2. `crates/grimoire-core/src/project.rs:2273`. Without a `project.toml` the title is the folder's name, and the move gives the folder a new one.
3. `crates/grimoire-core/src/moving.rs:557`, from `project.rs:4248`. `place_after` looks for the scene that the copy should stand behind.
4. `crates/grimoire-book/src/working.rs:280`, `:448` and `:456`. They sort names letter by letter. The outline uses `moving::order_names`.
5. `crates/grimoire-book/src/working.rs:74`. `SMALL` is 1 MB for everything in `.grimoire/writingdeck`. The app lets `variants.json`, `pins.json` and the Spark file there grow to 64 MB.
6. `crates/grimoire-core/src/milestones.rs:46`. Scene variants were given 64 MB at some point (`VARIANT_MAX_BYTES`), and milestones, which hold the whole book each time, stayed at 1 MB. If milestones may grow, 5 has to allow them too.
7. `src/app/overlays/recover.rs:168`. The copy goes to the Trash from `.grimoire/recovery/`, so that's where "restore" puts it. Nothing is lost: when the scene is saved again, the words are set aside, and they are offered at the next start.

## Suspicions, not counted

None of these has a failing test.

- **Order of two things with the same number.** `01-Tide.md` and `01-bang.md` change places between RC36 and the draft, because names are compared without regard to capitals now. 15 of the 240 projects had such a pair. The new order makes more sense, but it's the order of the book, and nothing says that it changed.
- **A half-made folder after 1.** When bringing a scene back from the Trash is refused because of 1, the chapter it was in has been made already and stays, empty.
- **A picture that isn't there stops every export.** In RC36 a line like `![map](map.webp)` was printed as typed. In the draft no export is made until the line is taken out, Markdown included. It says which picture, and the changelog says that pictures are new, so it may be meant so.
- **What the box doesn't say.** "With every word and its history" is in the box. That the timeline stays with the old project is only in Help.
- **A folder name of more than about 240 bytes**, which is 80 letters in Chinese. The move isn't made, and the writer is told about an unfinished copy that couldn't be cleared. There is none.

## What ran, and what found nothing

- **Made with RC36's own app.** 240 projects, by pressing keys in the app built from the tag, in two to five sittings each, on different days. Together: 8,125 scenes, 5,819 parts, chapters and other folders, 3,353 notes, characters, places and research, 6,246 versions in the history, 1,117 things in the Trash, 730 editing notes, 723 pins, 634 footnotes, 66 projects with conflict copies, 40 with words waiting in recovery, 60 MLA papers, and poems, memoirs, stories and empty projects. Titles and texts had accents, emoji, Chinese, Hebrew, Cyrillic, reserved names, very long names and every sign that Markdown or Typst knows.
- **Opened and moved.** 222 moved with the keys of the box. 60 had conflict copies to settle first: 42 of those moved after that, and 18 couldn't, all because of 1. The draft then showed the same words, order, titles, Trash, versions, pins, notes, goals and settings as RC36, apart from 1. Two kinds of title are better than before: `04 3 14` is `3 14` again.
- **Written on.** In each moved project 26 random steps: writing, renaming, moving, deleting, bringing back, pins and milestones. Then closed, opened and exported to Markdown. No word was lost and none was there twice. Apart from 1 and 7, nothing came up. The Markdown has the words that RC36's has. `%%` in a block of source is printed now, as the changelog says.
- **Back to RC36.** It opens every old project with every word as before. Apart from what the writer settled and small notes about the move and the last visit, the files in it are the same bytes. It also opens the new projects, shows every word and writes in them. It leaves the book file and the plain copies alone, and the draft takes in what RC36 wrote.
- **Stopped in the middle.** Six of the projects, 2,514 stops during the move: at every change to the disk, halfway through a write, and with what hadn't reached the disk gone. Two of them again on a drive that can't swap two files, 814 stops. Each time the draft then found every word, and finished the move or did it again.
- **Outline and Study.** 80 libraries made in RC36 with 3,213 notes and 1,172 cards, 967 of them graded. Both versions read the same notes, places, tags, cards and due dates from them, also after the draft wrote in them, and after RC36 wrote in them again.

**What didn't run:** how the panes stand after the move, the Library of books and PDFs, two laptops with Google Drive, a real power cut, and opening the old project with RC36 after a stop in the middle. There the draft looked at it. Scenes with links to files outside the project and files that aren't UTF-8 are refused by name, as Help says, and I tried each of those once.

The tests need nothing special: `cargo test --locked -p grimoire-tui --bin grimoire from_rc36`. Number 1 uses a project that RC36 wrote, 11 small files in `tests/fixtures/from-rc36`. The random projects are on no branch.
