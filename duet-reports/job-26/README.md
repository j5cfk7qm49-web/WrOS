DUET REPORT 26

**17 real faults, each with a test that fails on `55c17f56`.** None of them loses words in an ordinary situation. 10 of them are in RC36 too. The tests are on `duet/same-mistakes` (18 tests), one commit for each fault, and nothing but tests is changed there.

# The same mistakes, somewhere else

Start with 1, 2 and 3: a writer meets those without anything breaking first.

| | Kind | Test | What the writer sees | RC36 |
|---|---|---|---|---|
| 1 | 4 | `ui_tests::keeping::ctrl_s_doesnt_say_saved_when_the_words_went_beside_the_scene` | Another program saved the scene while they typed. They press `Ctrl-S`. The page changes to the other version, and the bottom bar says only "saved". Their own words are in a conflict copy beside the scene, and the message that says so is written over in the same moment. | yes |
| 2 | 1 | `same_mistakes_tests::a_footnote_at_the_end_of_a_markdown_draft_goes_with_its_scene` | They import a Markdown draft with its footnotes at the end, as most programs write them. All the notes land in the last scene. Every other scene has a number without a note, and the Word export refuses. A Word draft is done right. | yes |
| 3 | 1, 4 | `forget::tests::a_word_that_was_deleted_is_in_no_editing_note_any_more` | They choose *Forget history*. The deleted words are still in `.grimoire/writingdeck/review-notes.json`, in the book file, and so in the next complete copy on Drive. An editing note keeps the passage it was about before. Neither the box nor the help says so. | has no Forget |
| 4 | 2, 3 | `same_mistakes_tests::a_scene_is_in_its_chapter_once_the_stick_is_plugged_in_again`, `…::a_scene_is_whole_once_its_stick_is_plugged_in_again` | A FAT or exFAT stick is pulled out during a save. Plugged in again, the scene isn't in its chapter. Its old and its new words are both in the Trash. On a drive that can't rename with care or link, the scene is there but cut short, and the whole text is only in its history. | no |
| 5 | 2, 3 | `same_mistakes_tests::a_scene_is_whole_when_the_project_is_somewhere_else_by_then` | The same cut-short scene, when the project's folder was moved or renamed before WrOS opens it again. | no |
| 6 | 2, 3 | `store::tests::a_copy_wros_wrote_before_a_power_cut_isnt_somebodys_work` | After a power cut, WrOS says that a plain copy "was changed outside WrOS". WrOS wrote it. `Enter` puts those older words over newer ones in the scene. What the scene said goes to its history. | no |
| 7 | 1 | `tests::a_laptop_doesnt_delete_what_another_one_is_just_sending` (`grimoire-copy`) | Two laptops make complete copies of one project at the same time. One tidies up and deletes files the other has just sent. The second says *Complete*, and bringing its copy back misses those files. WrOS looks again when something changes, or after a day. | no |
| 8 | 4 | `copies::tests::a_project_with_words_to_send_doesnt_become_complete_when_its_stick_goes` | A project on a stick has words that couldn't be sent yet. They pull out the stick, and the Backups page goes from *Not complete* to *Complete*. | no |
| 9 | 1 | `same_mistakes_tests::a_drive_that_cant_keep_history_isnt_filled_with_hidden_copies` | On a drive with neither links nor a careful rename, no dated copy can be made. Each save leaves one more hidden copy of the whole scene, which nobody is shown: 20 saves, 20 files, and an empty history. RC36 clears its own up. | no |
| 10 | 1 | `same_mistakes_tests::moving_a_section_keeps_settings_that_came_just_now` | They move a section in the outline just as a sync changes `project.toml`. The author, goals or title that just came are gone. Every other change to that file looks once more before it saves. | yes, by reading |
| 11 | 1 | `same_mistakes_tests::a_new_scene_never_takes_the_place_of_one_that_came_just_now` | They make a scene just as a sync puts one with the same number and name there. The new, empty one takes its place, and the other laptop's words are gone here. The gap is very short. | yes, by reading |
| 12 | 3 | `same_mistakes_tests::a_renamed_scene_keeps_its_dated_copies_when_the_power_goes` | The power goes right after a rename or a move. The scene is there, and its list of dated copies is empty. They are still on the disk under the old name. | yes, by reading |
| 13 | 1, 2 | `same_mistakes_tests::a_scene_named_for_a_letter_from_ada_in_june_is_the_writers_own` | A file from another program is called `Letter (from Ada, June 1944).md`. WrOS takes it for a conflict copy, so it isn't counted, exported or put in the book file. Sync and the timeline already ask for a real date. | yes |
| 14 | 1 | `same_mistakes_tests::a_note_comes_back_from_the_trash_beside_no_name_that_clashes` | `Wren.md` comes back from the Trash beside `wren.md`. The help says there are never two names that differ only by capitals. A Mac, Windows and some sync programs have room for one of them. | yes |
| 15 | 4 | `same_mistakes_tests::the_synopsis_of_a_markdown_draft_lands_somewhere` | The help says "every word lands somewhere". The synopsis, author and anything else at the top of a Markdown draft, except the title, is dropped without a word. The draft itself stays. | yes |
| 16 | 1 | `books::tests::a_project_whose_folder_ends_in_a_quote_mark_is_opened_again` | A project in a folder called `The "Lamp"` isn't opened at the next start, and it's missing from the recent ones. | yes, by reading |
| 17 | 1 | `books::tests::a_title_with_quote_marks_is_shown_as_it_was_typed` | The title `The "Lamp"` is shown as `'The "Lamp"'` on the page about where the project is kept, in `grimoire where` and on the copies on Drive. The list of projects shows it right. | yes, by reading |

The kinds: 1 one path was forgotten, 2 known by the wrong thing, 3 stopped halfway, 4 says more than is true.

"By reading" means that RC36 has the same lines of code, and the test itself needs something only RC37 has. The others ran on `de81cfac`, or their code doesn't exist there.

## Where each one is

Line numbers are those of `55c17f56`.

1. `src/app.rs:1783`, in `save()`. `commit_saves()` gives `true` for a scene that was parked, and the message from `take_disk_change` is replaced. `open_scene` (`src/app.rs:1680`) clears that message too.
2. `crates/grimoire-core/src/import.rs:188`. Markdown comes back with `Notes::new()`, so `DraftText::take` has no notes to put with their scenes.
3. `crates/grimoire-book/src/forget.rs:35`. Neither `PAST` nor `DRAFTS` has the file. `previous` in `review_notes.rs` keeps up to 64 older passages for each note. `annotations.json` from older projects has passages as well, and `knowledge.json` has earlier versions of its own notes.
4. `crates/grimoire-core/src/atomic.rs:1617` and `:1238`. A receipt knows its file by device and inode. FAT and exFAT have no inode numbers: Linux makes them up each time the stick is plugged in. Round 7's tests stay on one mount, where the numbers hold. Each test does the same without the unplugging first, and that part passes.
5. `crates/grimoire-core/src/atomic.rs:1224`. `PendingPour.from` is a whole path. `Displacement.destination` is one too.
6. `crates/grimoire-book/src/store.rs:889`. The copy is written before `seen.json`. After a stop between the two, its mark is neither the old one nor the new one.
7. `crates/grimoire-copy/src/send.rs:463`. What isn't in a finished list counts as not needed, but a list is sent last.
8. `src/copies.rs:565`. `behind` is cleared for a folder that isn't there, and `Kept::line()` then says: `"Complete"`.
9. `crates/grimoire-core/src/history.rs:287`. `publish_no_clobber` leaves its staged file when `publish_complete` can't work. `keep_from_before` tries again at every save.
10. `crates/grimoire-core/src/project.rs:3908`, `write_atomic` after a read.
11. `crates/grimoire-core/src/project.rs:2728`, `path.exists()` and then `write_atomic`. Sparks and promoted scenes already use `atomic::write_new`.
12. `src/app.rs:5570`. `history::follow_all` runs after the move, and nothing makes up for it at the next start. A stop inside it leaves a folder called `.moving-0` in the history, which nothing looks for.
13. `crates/grimoire-core/src/sync.rs:1075`. It asks for a comma, and not for a date. It needs a file named in another program: WrOS itself takes brackets out of file names.
14. `crates/grimoire-core/src/project.rs:3353`. `names::clash` is asked when something is made, renamed, moved or brought back from Drive, but not here. The outline does mark both names afterwards.
15. `crates/grimoire-core/src/import.rs:188`, only the title of the front matter is read. The sentence is in `assets/help/26-your-projects.md:119`: "It tells you how many chapters, scenes and words came across, and every word lands somewhere."
16. `src/books.rs:48`, `trim_matches('"')` takes the folder's own mark too.
17. `src/books.rs:185`, the same. `projects_shelf::title_of` reads it as TOML.

## Suspicions, not counted

None of these has a failing test.

- **An old project's characters and places** (`crates/grimoire-core/src/project.rs:2524`, in RC36 too). Open a project that has `notes/Characters/`. `upgrade` moves the folder with a plain rename. Dated copies, editing notes, pins and words waiting for recovery stay under the old path.
- **Words of a cut-off save on a drive like the one in 9** (`crates/grimoire-core/src/recovery.rs:1125`). The save is cut off, and the next start tries to put those words in the history. That can't work there, so they stay in a hidden file and nobody is told.
- **Words another program replaced** (`crates/grimoire-core/src/project.rs:1518`). `let _ = history::snapshot(…)`: if the history can't be written at that moment, the older words are dropped without a message.
- **A merge that is stopped** (`crates/grimoire-core/src/book_copy.rs:544`). Bring a project together with one from elsewhere, save in a scene it has just added, and stop the merge. Its clean-up removes the files it added by name, without a look at what they say now.
- **A ZIP of an old project that has moved** (`crates/grimoire-core/src/shelf.rs:299`). The ZIP has `.grimoire/moved-to-new-format.json` in it. Opened again it's "a project of its own", but it can't sync, can't move to the new format and isn't copied to Drive. That may be what you want.
- **Folders known by device and inode after a restart** (`src/books.rs:69`, `src/bring_back.rs:926`, `crates/grimoire-core/src/recovery/away.rs`, for a project without an ID). The same habit as in 4. On WrOS's own ext4 disk the numbers hold, on a stick or a network drive they don't. Job 27 reads `bring_back.rs` again.
- **A variants file from before RC36** (`crates/grimoire-core/src/milestones.rs:138`). Forget neither clears `.grimoire/variants.json` nor mentions it.

## What ran, and what didn't

- Read: most of what changed in `grimoire-core`, `grimoire-book` and `grimoire-copy`, and in `src/` the parts that save, move, import, forget, copy and bring back.
- **Private notes in exports:** 29 ways to put a `%% note %%` in a scene or in front and back matter, in Word, EPUB, Markdown, the paperback and its Typst, and in an MLA paper. Not one came out, and no other words went missing. That was a throwaway test.
- Every new test ran on its own on `55c17f56` and fails at the line that says what's wrong. Clippy is clean for the three crates. The whole suite didn't run again, as no app code changed.
- **Left out:** the phone app, as you asked. Of "only the keyboard" and "a small screen" I looked only at the boxes I came by. The music player, the PDF and EPUB readers, the installer and the sync helper's Python got no close look.
- Nothing here repeats reports 16, 20, 21 or 22. Number 4 is the other half of the second fault in report 21: that one is put right, as long as the stick isn't unplugged.
