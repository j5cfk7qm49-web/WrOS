DUET REPORT 27

**8 real faults, each with a test that fails on `55c17f56`.** Start with 1 and 2. Nothing has to break first for those: a writer presses Enter in a private note, or moves a few words inside one, and the printed book is no longer what they wrote. The words are still in the scene's file. 2 of the 8 are in RC36 too. The tests are on `duet/careful-read` (8 tests), and nothing but tests is changed there.

# A careful read

| | Test | What the writer sees | RC36 |
|---|---|---|---|
| 1 | `editor::shown::tests::enter_in_a_note_over_two_lines_changes_nothing_in_the_book` | They have a private note over two lines, `%% ask Bo` and then `about the year %%`. In the middle of its first line they press `Enter` or `Shift+Enter`. The note's words are now in the book. What comes after the note is left out of the book, up to the next note, however many pages that is. Nothing says so. | no, it shows the signs |
| 2 | `editor::shown::tests::words_cut_and_pasted_inside_a_note_stay_out_of_the_book` | They put a private note's words in another order, with cut and paste. The words they moved are now in the book. Words cut from one note and pasted into another go the same way. | no, it shows the signs |
| 3 | `editor::shown::tests::words_cut_and_pasted_inside_a_link_leave_it_a_link` | They do the same inside the words of a link. The link breaks, and its brackets and address stand in the text and in the book. | no, it shows the signs |
| 4 | `bring_back::tests::books_still_come_after_the_drive_with_documents_was_out` | They bring Commonplace back from Drive, and its books are still on their way. The drive that Documents is on is out for a moment. WrOS stops asking for the books and says nothing. They stay on Drive, and the notes have no books. | no |
| 5 | `bring_back::tests::books_still_come_after_a_restart_gave_the_disk_another_number` | The same, without touching anything: after a restart the disk has another number. WrOS says "The folder for these downloads has changed." and never asks again. | no |
| 6 | `recovery::tests::new_words_that_were_moved_aside_twice_go_into_the_history_too` | On a drive that can't swap two files, the power goes during a save. The old version is back at the next start. The new words are in a hidden file that nobody looks for, and nothing says so. | no, by reading |
| 7 | `project::r2_tests::notes_that_become_a_section_keep_their_earlier_versions` | They made a folder `Research`, `Characters` or `Places` in Notes. The next time the project opens, WrOS makes it a section of its own. Every note in it has an empty History. | yes |
| 8 | `history::tests::a_note_and_the_folder_of_the_same_name_each_keep_their_own_history` | They have `Ada.md` and beside it a folder `Ada`, as people do in Obsidian. They rename or delete the note `Ada`. The History of everything in the folder is empty from then on. | yes |

"Yes" means that the same test ran on `de81cfac` and fails there. RC36 has neither the clean page nor bringing back from Drive. In 7 and 8 the earlier versions are still on the disk, under a name that WrOS no longer looks at.

## Where each one is

Line numbers are those of `55c17f56`.

1. `crates/grimoire-core/src/editor/shown.rs:401` and `:490`, through `split` in `clean.rs:1023`. The page reads a line at a time, so a `%%` whose partner is in a later line counts as one with no partner. Parting the line there gives `%\% ask` and `Bo`, and the partner, now alone, opens a note. Pasting two paragraphs into the first line goes wrong the same way. In the test the next note is two paragraphs further on, and everything up to it is gone from the book.
2. `crates/grimoire-core/src/clean.rs:1182`. Cut gives the words their own signs, `%%about %%`, and that's right for pasting them into the story. `insert_pasted` puts them inside the note with the signs still on, and the first of these ends the note.
3. The same place: `[old ](address)` goes into the middle of `[the lighthouse](address)`. `line.wrap_at(x).is_some()` is where both go to `simply`.
4. `src/bring_back.rs:936`. A folder that isn't there counts as deleted, and `retire_media` clears the list. When the folder above it is missing too, it was the drive that went.
5. `src/bring_back.rs:926`. `Coming.folder` keeps the device and inode over a restart. Report 26 had this as a suspicion. `ReadingPlace.parent` keeps them too. A folder there that looks changed is tried again for ever, so its reading places never arrive.
6. `crates/grimoire-core/src/atomic.rs:92`. `publish_waiting` can move a hidden file to a hidden name made from its own, `.~lock..~lock.01-Lamp.md.….tmp.….tmp`. `staged_scene` doesn't know that name. The test makes the file by hand. I first saw it when I stopped a real save at that step.
7. `crates/grimoire-core/src/project.rs:2524` and `:2531`, plain renames. Nothing calls `history::follow_all`, and the editing notes and pins aren't told either. Report 26 had this as a suspicion too.
8. `crates/grimoire-core/src/history.rs:34`. The scene `Ada.md` and the folder `Ada` have the same folder in the history. In the Trash it also happens without Obsidian, when a chapter and a scene of one name are deleted in the same second. I saw that three times in 15,000 made-up projects.

## Suspicions, not counted

None of these has a failing test.

- **Links in a scene that was in the Trash** (`crates/grimoire-core/src/project.rs:4550`). Delete a scene that links to `[[manuscript/02-Ch/02-Birch]]`. Move the two scenes in that chapter, so that they trade places. Bring the first one back. If both scenes have the same title, its link now opens the other one, and otherwise it opens nothing. Links in the Trash don't follow a move. It may be meant so.
- **A last project that moved before a restart** (`src/books.rs:69`). The same habit as in 5: move the project, lose the power, and start with another disk number. WrOS then doesn't know where the last project went. It's still on the shelf.
- **A lone `\` at the end of a line from another program** (`crates/grimoire-core/src/editor/shown.rs`, `join_next`). Press `Delete` at its end, with a private note or a footnote next. The `\` takes the note's first sign, and the note's words are in the book.
- **An extra copy in the Trash** (`crates/grimoire-core/src/recovery.rs:1065`). On a network drive that can link but can't rename with care, the power goes while a scene is renamed or deleted. The scene is where it should be, and a second copy of it is in the Trash. Nothing is lost.

## What ran, and what found nothing

All of this was throwaway and is on no branch.

- **Stopped at every step.** 16 kinds of change: save, rename, move, move to another chapter, delete, restore, settle a conflict, bring a version back, make a new one, for scenes and for folders. On 4 kinds of drive: one that can do everything, and three that can't swap, can't rename with care or can't link. Each was stopped at every single change to the disk, 2,095 stops, and then started again the way WrOS starts. Apart from 6, **no word was lost** and no scene came out empty or cut short.
- **One step fails.** The same 2,095 steps, each failing once instead of stopping. No word was lost.
- **Another program writes at that moment.** At every step another program saved the same scene, or put a file under the new name: 3,089 runs. WrOS never wrote over the other program's words.
- **Random changes to whole projects.** 15,000 made-up projects, up to 8 changes each. Every scene was there exactly once after every change, with its links right and its own History, except for 8 and the first suspicion.
- **Random writing on the clean page.** About 1.7 million short sessions of typing, Enter, Backspace, Delete, cut, paste, italics, lists, headings and undo. Apart from 1, 2, 3 and the lone `\`, no letter went missing and none moved between a note and the book, unless one of the signs itself was cut in two.
- **Read:** all eight files. In `atomic.rs`, `project.rs`, `clean.rs`, `shown.rs`, `numbering.rs`, `copies.rs` and `books.rs` that was first of all what changed after `9ac7738c`. `moving.rs`, `numbering.rs`, `atomic.rs` and `bring_back.rs` I read whole.
- `moving.rs`, `numbering.rs` and `copies.rs` gave nothing new. What `copies.rs` and `books.rs` did give is in report 26.
- **Left out:** a real exFAT stick and a real network drive, which this machine can't mount. What they can't do was imitated. The whole suite didn't run again, as no app code changed. Clippy is clean for `grimoire-core`.
- Nothing here repeats reports 16, 20, 21, 22 or 26, apart from the two suspicions in 26 that now have a test.
