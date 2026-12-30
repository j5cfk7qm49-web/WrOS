DUET REPORT 21

# Stopping WrOS at every step

Played on `claude/rc37-draft` at `74b45979`. The tool and the tests are on `duet/stop-anywhere` at `a2c7b97e`. Only test files changed there. I didn't change the code.

## In short

- **On an ordinary Linux disk no words were lost**, in any piece of work, at any call. That includes power cuts on a real ext4 disk, where only what had reached the disk was there afterwards.
- **One loss, on drives that can do less.** Where a drive has no careful rename and no second names for a file, WrOS copies a scene to its place. If that is cut short, the scene opens empty. Its words are only in its History.
- **Six smaller faults** with no words lost. The two you'd most likely meet: a project that was moved to the projects folder may not open again, and a scene on a USB stick with exFAT can end up in the Trash.
- Eight tests that fail today are on the branch, one commit for each fault. They aren't marked `ignored`, so that branch is red.
- The app uses all of this code today.

## What was stopped

Each piece of work is done by the real app in a process of its own, with keys where there are keys for it. A small program of mine (`watch.c`) counts the calls that write, rename, link, delete, cut short or flush, and stops WrOS right before call 1, then before call 2, and so on. `strace` can do that too, but it counts for each thread by itself, and WrOS saves with more than one, so its stops came in the wrong places.

After each stop WrOS starts again without the watcher. Every invented word must be there, in the old place or in the new one, and once. What WrOS had called saved must be saved. The book file and the folder must say the same. Then the same work is done again, and nothing may stand there twice.

| Work | Calls in it | Stops | Faults |
|---|---|---|---|
| Saving scenes, one of them new | 164 | 3,005 | nothing on ext4. exFAT: **2**. Drives that can do less: **the loss** |
| Converting an RC36 project to the book file | 210 to 214 | 2,636 | nothing |
| Moving a project folder | 36 | 400 | **1** |
| Moving scenes and chapters | 71 | 1,473 | nothing on ext4 and exFAT. NFS: **2**. Drives that can do less: **the loss** |
| Renaming them | 52 | 638 | the same as saving |
| Deleting them, and putting one back | 67 and 35 | 1,042 | nothing |
| Forget history | 76 | 766 | nothing |
| Restoring a version | 61 | 1,036 | nothing on ext4. exFAT: **2** |
| Bringing a project back from Drive | 155 to 158 | 1,153 | nothing |
| Bringing notes back from Drive | 175 | 1,260 | **6** |
| Making the copy for Drive | 165 | 879 | nothing |
| Importing a draft (Markdown) | 303 to 312 | 1,409 | nothing |
| Importing a project as a new one | 108 | 508 | nothing |
| Importing a project with *Replace* | 142 to 151 | 1,277 | **4** |
| Importing a project with *Merge* | 67 | 281 | **5** |
| Exporting over an older file | 127 | 2,029 | nothing on ext4. exFAT: **3** |
| Restoring notes in Brain, and copying one back | 308 and 795 | 6,321 | nothing |

The numbers in the last column are those of the faults below.

*Stops* counts every run:

- **ended** right before the call, and in the middle of each write, with half of it on the disk
- **power cut:** the project is on an ext4 disk in a file, and WrOS starts again on what had reached that file. And a second kind, where everything that was written without a flush is emptied
- **disk full** from this call on, or at this call alone, and **this call fails** (`EIO`)
- **exFAT, NFS and plain drives,** see below

Together 26,113 stops. Not every one is a new state: the threads don't always run in the same order, so the same call can come up twice and another one not at all.

## The loss: a scene opens empty

**What a writer sees.** The project is on some network drives or cloud folders. The power goes while a scene is moved or saved. Afterwards the scene stands in its chapter with no words in it. The words are only in its History. After a save WrOS says "1 version kept in the scene's history". After a move it only says "brought back 1 left hidden by a move that didn't finish: Tide", and nothing about the words. A full disk at the same call does the same.

**Where.** `publish_new` in `crates/grimoire-core/src/atomic.rs`. If the drive can't rename without replacing, and can't give a file a second name, `claim_by_hand` moves the scene to a hidden name, makes a new file under the right name and copies the words into it. Stopped before the words are in, the new file is empty and the hidden one has them. The next start takes the empty one for the scene, and puts the hidden one in History.

**Which drives.** Both have to be missing. I imitated that: the two calls answer as such a drive does. I haven't tried a real one. As far as I know, folders mounted with `rclone` are like that. ext4, btrfs, exFAT, FAT, NTFS and NFS aren't.

**Tests.** `a_scene_whose_move_stops_on_a_network_drive_keeps_its_words` and `a_scene_whose_save_stops_on_a_network_drive_keeps_its_words`, commit `d2f11445`.

**How I'd fix it.** At the start, when a scene is empty or shorter and a hidden file for it has words, put the hidden one in its place, not in History. Or write a mark into the hidden name that says that the copy isn't done.

## The smaller faults

### 1. A moved project doesn't open again

**What a writer sees.** They choose *Move this project to your projects folder*, and the power goes. At the next start WrOS opens a new, empty project called *Grimoire*. Their own one is safe in the projects folder and in *Open another project*, but nothing says so.

**Where.** `move_book_home` moves the folder first and writes `state.toml` later. 14 of the 36 stops are in between. A full disk does it too: then WrOS says "moved" and can't write the note, because `books::remember` doesn't look whether it could.

**Test.** `a_project_that_moved_right_before_the_power_went_opens_again`, `763a8cd0`.

### 2. A scene on a USB stick ends up in the Trash

**What a writer sees.** The project is on a stick with exFAT. It's pulled out while a scene is saved. At the next start the scene isn't in its chapter. Both versions, the old and the new one, are in the Trash. WrOS says "a save was cut off · 2 versions kept in the scene's history, or the Trash if it's gone".

**Where.** exFAT can't swap two files. `swap_by_hand` in `atomic.rs` puts the old one aside and then gives the new one its name. Between the two there is no scene, and `adopt_interrupted_saves` takes it for a deleted one. On a drive like NFS, which can't rename carefully either, moving a scene does the same.

**Test.** `a_save_that_stops_on_a_usb_stick_leaves_the_scene_in_its_chapter`, `24f36823`.

### 3. An export on a USB stick is gone

**What a writer sees.** They export over last week's file on such a stick and it's pulled out. There is neither the old file nor the new one. The old one is there under a hidden name, and nothing looks for it.

**Where.** `swap_by_hand` again. **Test.** `an_older_export_is_there_until_the_new_one_is`, `6cb31c80`.

### 4. *Replace* leaves no project of that name

**What a writer sees.** They import a project and choose *Replace*, and the power goes at one certain call. *The Lamp* is gone. There is only *The Lamp (replaced 30 Dec)*, which is the old one, whole. The new one is there under a hidden name. The source on the stick is untouched, so they can import it again.

**Where.** `replace_with_copy_inner` in `crates/grimoire-core/src/book_copy.rs`, between its last two renames. **Test.** `a_replaced_project_is_there_whenever_the_power_goes`, `ab7023e9`.

### 5. *Merge* twice gives a scene twice

**What a writer sees.** They merge a project from a stick, and the power goes before WrOS says that it's done. They merge again. Each scene that differs now has two copies beside it with the same words, `02-Lamp (from this laptop, …).md` and `… 2.md`. The same happens without a power cut if somebody merges twice.

**Where.** `merge_into` in `book_copy.rs` looks for a free name, and not whether a copy with these words is there already. **Test.** `a_merge_that_is_done_again_adds_the_same_scene_once`, `630352f4`.

### 6. Notes come back from Drive without the places in the books

**What a writer sees.** They bring their notes back on a new laptop and the power goes. The notes are there, and the books and PDFs follow by themselves. The bookmarks and the places where they stopped reading don't, and nobody says so. Bringing the notes back once more gets them.

**Where.** `settle` in `src/bring_back.rs`: the notes get their name first, the places later, and the list of what is still to come names only the books. **Test.** `notes_that_come_back_bring_the_places_in_the_books_whenever_the_power_goes`, `a2c7b97e`.

## Not faults, as I read the code

These come up when the work is done again after a stop. The first go had worked, but the power went before WrOS could say so.

- **A second whole copy** of an imported draft or project (*Draft 2*, *The Lamp 2*), of a project from Drive, and of the notes (*Commonplace from Google Drive*). WrOS never writes over what is there, and a writer can see which is which. **For you or the RC37 session to decide** whether WrOS should ask "this looks like the one you brought in a minute ago". I'd leave it.
- **Hidden folders** of a cut-off import (`.~lock.Draft.….tmp`, `.wros-import-…`) and of a cut-off restore of notes (`.Notes again.restore-staging-…`) stay in Documents. They only take up room. The hidden folders of a copy from Drive are cleared by the next one.
- **A note that is recovered twice** with `grimoire wros outline recover` is there twice under *Today*.

## The order of the flushes

A program that is ended isn't a power cut, because Linux still writes what it was given. So I looked at it apart, in two ways, for each piece of work: the ext4 disk in a file, and emptying every file that had been written and not flushed.

- **Every file with words is flushed before it gets its name.** I found no exception. Nothing was lost in either way.
- **It matters.** With the flush taken out of `atomic.rs`, 240 of 279 stops while saving showed lost words, many of them after "saved". Ending the program alone doesn't show that.
- **Names are flushed later than words.** When WrOS says "moved scene Tide up", the folder isn't flushed yet, so a power cut can take the move back. Then the scene is in its old place, whole. ext4 keeps the names in order, so no scene got lost between two folders. **A disk without a journal, like FAT, may not.** I couldn't test that.

## Can the tool fail?

I broke the code on purpose, outside the branch, and put it back.

| What was broken | Found |
|---|---|
| a scene is written in place, not beside the old one | yes: 25 of 183 stops while saving lost words |
| nothing is flushed | yes, by the two kinds of power cut: 240 of 279 stops while saving. Restoring a version showed nothing |

One test on the branch passes today, `a_save_that_stops_halfway_keeps_the_scene_and_the_word_that_was_saved`, and fails with the first break. So the others fail for their fault, and not because the small laptop doesn't work.

## To run it

```sh
cargo test --release --locked -p grimoire-tui --bin grimoire --no-run
tests/stop-anywhere/stop.py --bin <the program it names> --work save --how kill,torn,full,eio,enospc,power,cut
tests/stop-anywhere/stop.py --bin <the program it names> --work save --how kill,full --like exfat
```

`--help` lists the rest. `--count` shows the calls and what wasn't flushed when WrOS spoke. `cut` and `disk` need root. It needs Linux on x86-64 and a C compiler. The tests of the faults use the same small program, so they need the C compiler too.

## Not checked

- Real USB sticks, network drives and Google Drive. The drives are imitated, and Drive is `stand_in.rs`.
- A Mac, Windows and the phone. There the swap and the flush are other calls.
- Two stops in a row: the second power cut while WrOS puts the first one right.
- Imports from Word and EPUB. I took a Markdown draft and whole projects.
- Two windows or a sync program at work at the same time.
- Restic backups, which are another program.

## Checks

On `a2c7b97e`:

- `cargo fmt --all --check`: clean.
- `cargo clippy --locked -p grimoire-tui --all-targets -- -D warnings`: clean.
- The new tests: 8 fail, each for the fault it's named after, and 1 passes.
- **Not run:** the rest of the workspace's tests. Only test files of `grimoire-tui` were added, and one `mod` line in `src/ui_tests.rs`.
