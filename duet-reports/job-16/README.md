DUET REPORT 16

# Trying to make the book file lose words

Played on `claude/rc37-fix-open` at `46bca128`. The tests are on `duet/book-runs` at `d614f2f5`, and only test files changed there. The app doesn't use the merge of two laptops yet, so none of this has reached anybody's words. I didn't change the code.

## In short

- **Four ways to lose words**, all with *Both* or with a stop in the middle of a merge. In each one the code is wrong, not the test. Two laptops are enough for every one of them.
- **Nothing lost** on one laptop: typing, moving, renaming, deleting, power cuts, wrong clocks and full disks. Nothing lost in the copies on Google Drive.
- Five tests that fail today are on the branch, marked `ignored` with the reason. Take the mark off when the code is fixed.

## Words that were lost

### 1. *Both*, twice in one chapter

**What a writer sees.** Two laptops, two questions, both answered with *Both*. One scene is gone on both laptops.

**Why.** After *Both*, words can stand before the first `#scene` line of a chapter. They get a file named after the chapter, `99-Found-<chapter>.md`. The second time there are two such pieces with the same name, and the second replaces the first. `no_name_twice` in `judge.rs` looks at real scenes only. Job 17 found the same and wrote it up in `two-scenes-in-one-file.md`.

**To see it.** `both_twice_in_one_chapter_keeps_both_scenes`. Seeds 9653262 (`a_forgotten_history…`) and 1892642 (`three_devices…`).

```text
red deletes the first scene of a chapter, blue writes in it, they sync, the writer picks Both
red deletes the next scene of that chapter, blue writes in it, they sync, the writer picks Both
```

**How I'd fix it.** Give words before the first scene a scene of their own when the answer is written.

### 2. A merge that was saved, and then the power goes

**What a writer sees.** The laptop took in the other one's words, and stopped before they were in its folder. After the next start the old folder counts as the writer's own change. The other laptop's new words are taken out again, on both laptops, and nobody is asked.

**Why.** `Store::save` and `Store::write_out` are two steps. `writing.json`, the note that tells a half-written folder from the writer's changes, is only written by the second one. A full disk between them does the same.

**To see it.** `a_merge_saved_before_it_is_written_out_stays`. Seed 293004 (full disk, with `SAVES_FIRST` set to true in `judge_sim_disk.rs`).

```text
blue writes a sentence
red takes blue's book in, and saves
red's power goes before write_out
red opens the project, takes its folder in, and syncs with blue
```

**How I'd fix it.** Never call `save` between a merge and `write_out`, and make that one call in `Store`, so the app can't do it wrong. `write_out` without a save before it lost nothing in any round.

### 3. *Both* leaves out what both have

**What a writer sees.** A paragraph, or **a whole scene**, is in both versions on the screen, in different chapters. After *Both* it is in neither.

**Why.** Job 17 found it and has the cause, a test and a fix in `both-loses-a-paragraph.md`: `Trial::both` looks at one chapter at a time. New here: **two laptops are enough, and it can take a whole scene.** With three laptops it's the most common of the four: 693 of 100,000 rounds.

**To see it.** Job 17's test. Seeds 3191358 (`folders_and_their_books…`), 1401664 (`a_disk_that_gets_full…`, a whole scene) and 10714408 (`scenes_cut_in_two…`).

```text
0 takes a word out of a scene
1 moves a scene to another chapter
0 takes in 1's book, picks Mine
1 takes in 0's book, picks Theirs
0 takes in 1's book, picks Both
1 takes in 0's book, picks Both      <- the scene is gone
```

### 4. One scene, twice

**What a writer sees.** A paragraph they wrote is gone on both laptops. The scene's file gets a new name, and sometimes a longer one with every sync: `03-Tide-2.md`, `03-Tide-2-2.md`, and so on.

**Why.** A `#scene` line is a paragraph too, with an ID of its own. When a scene is carried away and a new one is written in its place, the new `#scene` line takes over the old one's paragraph ID, and the carried scene gets a fresh one. If the other laptop carried the same scene, *Both* sees two different paragraphs and keeps both. Now one scene stands in the chapter twice, with one ID and one file. One half replaces the other. `no_name_twice` gives both the same new name, so it can go on at every sync.

**To see it.** `a_scene_carried_on_both_laptops_stands_there_once`, which failed 40 of 40 times. Seed 5487868 (`scenes_cut_in_two…`).

```text
both laptops carry the same scene to the same other chapter
blue writes a new scene where it was, and then a first paragraph in the carried one
red takes blue's book in, and the writer picks Both
```

**How I'd fix it.** Two things. In `Trial::both`, know a `#scene` line by the scene in it, not by its paragraph ID. In `ids::follow`, let a `#scene` line keep its paragraph ID only if it names the same scene.

## Other things, with no words lost

- **The newest copy on Drive may not stand first.** `look` in `grimoire-copy/src/back.rs` sorts by the laptop's clock. If the clock was a day ahead and then put right, an older copy stands before the newest one, and a writer could bring that one back. Test: `after_a_wrong_clock_the_newest_copy_still_comes_first` (ignored, fails today). Fix: for copies from one laptop, sort by `number` first.
- **Chinese paragraphs aren't known again once they're changed.** By the code it's the same for Japanese and Thai, which I didn't try. Carry a paragraph to another chapter and change a word in it. In English the book knows it, and asks about both chapters together. In Chinese it asks about one chapter only, and after the answer the paragraph can stand in both. Why: `alike` and `enough` in `doc.rs` tell words apart by spaces, so a whole Chinese paragraph counts as one word. One that was carried and not changed is known. Test: `a_carried_paragraph_is_known_in_every_script` (ignored, fails today). Seeds 110889758 and 109456419. Fix: count letters where a script has no spaces.
- **A few words can stand there twice.** Cut the end off a paragraph and carry it to another chapter in one save, fewer than six words. If the other laptop changed that chapter and picks *Mine*, the words are in both places. The code says on purpose that fewer than six words are too few to be sure they moved (`enough` in `doc.rs`). Seed 2193564 (`a_disk_that_gets_full…`), 1 round of 10,000. **For Alan or the RC37 session to decide:** leave it, ask about both chapters, or accept fewer words. I'd leave it, because nothing is lost and it's easy to see.
- **An empty chapter called `manuscript`.** When the last chapter is deleted, the empty folder counts as a chapter in the book. It holds nothing. Seed 6739070, *the folder has other chapters*. The test leaves it out since `f6419a30`.

## Every kind of fault, sorted

| The test says | Seed | What it is |
|---|---|---|
| *two scenes in one file: 99-Found-…* | 9653262, 1892642, 1512530 | loss 1 |
| *taken for the writer's own*, *missing from the draft* | 293004, 1211608, 1306636 (only with `SAVES_FIRST`) | loss 2 |
| *both had it* | 2457099, 3191358, 1401664, 10714408 | loss 3 |
| *two places*, *never settled*, *two scenes in one file: 07-…-2-2-2* | 5487868, 151933935, 557275869, 26267324, 66511682, 45653036, 107635049, 669923644, 734756497, 765917762 | loss 4. In some rounds the two laptops send each other a new name without end |
| *doubled*, after *Mine* or *Theirs* | 2193564, 60358619, 143230954 | a piece too short or too much changed to be known again, above. No loss |
| *doubled* and *chose for the writer*, in `words_in_every_script…` | 110889758, 109456419, 130441769 | Chinese that was carried and changed, above. No loss |
| *chose for the writer*, after *Both* | 84986709 | the same with a paragraph of two words. No loss |
| *chose for the writer* | 29007298, 185209573, 643347480 | **the test is too strict.** One laptop takes a word out. The other one breaks the same paragraph in two and joins it again, and its text is what it was. So there is only one change, and the book rightly takes it without asking. The test counts the breaking and joining as a change |
| *doubled*, in `words_in_every_script…` | 13026756 | **the test was too strict**, and is put right. The writer had put a deleted chapter back, and so had the words twice by their own choice |
| *chose for the writer* | 22790883, 19100629, 73884271 | **the test is too strict.** It follows a word, not each place where it stands. After *Both*, or when a deleted chapter is put back, a word can stand in two places. Then one laptop changes one place and the other one the other, or both answered the same. The book sees that nothing clashes |
| *the folder has other chapters* | 6739070 | the empty `manuscript`, above |

## Rounds

| Test | Rounds | With a fault | Loss 1, a few times loss 4 | Loss 3 | The rest |
|---|---|---|---|---|---|
| `a_forgotten_history_loses_no_words` | 100,000 | 65 | 63 | 0 | 2 |
| `power_cuts_and_shortened_histories_lose_nothing` | 100,000 | 65 | 63 | 0 | 2 |
| `two_devices_lose_nothing_and_never_choose_alone` | 100,000 | 87 | 84 | 0 | 3 |
| `three_devices_lose_nothing_and_never_choose_alone` | 100,000 | 933 | 238 | 693 | 5 |
| `scenes_cut_in_two_and_put_together_lose_nothing` (new) | 20,000 | 12 | 6 | 2 | 4 |
| `chapters_that_go_while_somebody_writes_in_them_lose_nothing` (new) | 20,000 | 19 | 13 | 0 | 6 |
| `words_in_every_script_lose_nothing` (new) | 20,000 | 11 | 4 | 3 | 4 |
| `long_scenes_lose_nothing` (new) | 10,000 | 1 | 1 | 0 | 0 |
| `folders_and_their_books_lose_nothing` (new) | 10,000 | 75 | 60 | 14 | 1 |
| `a_disk_that_gets_full_in_the_middle_of_a_save_loses_nothing` (new) | 10,000 | 79 | 69 | 9 | 1 |
| `random_weeks_never_lose_a_copy` | 50,000 | 0 | | | |
| `random_weeks_with_wrong_clocks_never_lose_a_copy` (new) | 50,000 | 0 | | | |

A round can have more than one fault. *The rest* is what is left over: mostly loss 4 without a shared file name, and the lines above where the test is too strict. Loss 2 isn't in the table, because no round saves before `write_out` while `SAVES_FIRST` is off. With it on, 3 of 200 rounds with a full disk showed it.

The machine has 4 cores and 15 GB. No test needed more than 50 MB (I didn't measure the one with the full disk), so memory doesn't limit these runs, only time does. All of it took 4 hours and 40 minutes. The three-laptop test is the slowest by far. I stopped at the 100,000 you asked for, not because the machine couldn't go on.

Two things to know about the seeds. The IDs in a book are random, so a seed doesn't always end the same way. I played seeds 9653262 and 1892642 again, and both showed the fault 40 of 40 times. The tests now try each shorter list three times, and say how often the last one shows the fault. And with its own number of rounds every test passes, so nothing turns red that was green.

`WROS_BOOK_RUNS=100000` alone stops early: the tests give up at the first faults, and there are some. So I added all of these but `WROS_BOOK_RUNS`, which was there:

| Name | What it does |
|---|---|
| `WROS_BOOK_RUNS`, `WROS_COPY_RUNS` | how many rounds |
| `WROS_BOOK_FROM`, `WROS_COPY_FROM` | leave out so many of the first rounds, to play a long run in parts, or one round alone (the round is (seed - 1) / 7919) |
| `WROS_BOOK_ALL=1` | play every round, count each kind of fault, and show each kind once |

## What the new kinds play

| You asked for | Test |
|---|---|
| longer scenes | `long_scenes_lose_nothing`: scenes that begin with twelve paragraphs of twelve words, and whole pages typed, cut and carried |
| a paragraph moved between scenes, a scene split and joined | `scenes_cut_in_two_and_put_together_lose_nothing`: also carried and changed in one go, and scenes given new numbers |
| a chapter renamed or deleted while the other laptop writes in it | `chapters_that_go_while_somebody_writes_in_them_lose_nothing`: also put back, joined and new ones |
| emoji, accents and Chinese | `words_in_every_script_lose_nothing`: also Thai, Turkish and German letters, and emoji and accents built from several signs |
| a clock that is a day wrong | `folders_and_their_books_lose_nothing` (the times of files), `random_weeks_with_wrong_clocks_never_lose_a_copy` (the times of copies) |
| a disk that is full in the middle of a save | `a_disk_that_gets_full_in_the_middle_of_a_save_loses_nothing` |

The last two book tests use real folders and `Store`, with power cuts in the middle of writing the folder. The full disk is a real one of 2 MB, lent by Linux (`unshare` and `tmpfs`), with room left for a few pages. **Where that isn't allowed, the test passes without playing**, for example in some containers.

## Can the new tests fail?

I broke the code on purpose, one thing at a time, outside the branch, and put it back. *Old* means the four tests that were there, with their own number of rounds.

| Kind | What was broken | New test | Old tests |
|---|---|---|---|
| longer scenes | only the first ten paragraphs of a chapter keep their ID | caught | passed |
| a scene split | the new scene may get the ID of the one it was cut from | caught | caught |
| a passage carried | a carried paragraph gets a new ID | caught | caught by three of the four |
| carried and changed | one that was carried and changed a little gets a new ID | caught | passed |
| a chapter deleted | a deletion on this laptop counts as nothing new | caught | passed |
| a chapter put back | it comes back with a new ID | caught | passed |
| scripts | letters are counted in bytes | caught | passed |
| scripts | a text is cut at a byte | caught | passed |
| wrong clock, book | a file that is older than the known one isn't read | caught | passed |
| wrong clock, copies | the two copies to keep are the newest by the clock | caught | passed |
| full disk | the book file is written in place, not beside the old one | caught | passed |
| power cut | the note about a half-written folder is empty | caught | passed |

Two breaks weren't caught:

- A save that failed is reported as done. Nothing is lost: the words are still in the folder, and the next start takes them in.
- A renamed chapter counts as a new one. No words went missing, so these tests can't see it. A writer would probably only be asked more often. I didn't look further.

## Checks

On `d614f2f5`, as a normal user:

- `cargo fmt --all --check`: clean.
- `cargo clippy --locked --all-targets -- -D warnings` for `grimoire-book` and `grimoire-copy`: clean.
- `cargo test --locked` for the same two: 104 passed and 4 ignored, 35 passed and 1 ignored.
- **Not run:** clippy and the tests for the whole workspace, and the Brain's `qualification` tests. Only test files of these two crates changed.

The new tests make a test run of `grimoire-book` about two minutes longer on 4 cores without `--release`, four minutes in place of two. If that's too much for the checks on GitHub, halve the numbers of rounds in the new files. I'd leave them until the losses are fixed.

## Not checked

- Only `46bca128`. I didn't play the newer library versions from job 17.
- The app's own code around the merge, because there is none yet.
- More than two laptops with real folders, and three laptops only without them.
- Real Google Drive. The copies test uses the stand-in for it.
- A disk that breaks or lies about what it saved.
