DUET REPORT 14

# Tests that depend on how fast the machine is

Tested: `claude/rc37-draft` at 3b142488. Suggested changes: `duet/steady-tests`, tests only, no pull request. The change for `tests/driven.rs`, which was off limits, is in `driven.patch` beside this file.

## In short

- In the runs you asked for, two tests failed by chance, both only on a busy machine. One was in the workspace tests (1 of 5 busy runs) and one in the driven tests (3 of 5 busy runs).
- With the machine made about three times slower, three more failed. All three are e-book speed tests in `epub_budget.rs`.
- One more test fails whenever it's started under `nohup`. That has nothing to do with speed. Report 6 put it down to load, and that was wrong.
- In every case the test is too strict or written the wrong way, and the app is right. None of them leads to a fault in the app.
- None is related to the two known faults (a terminal window closed with a box open, and letters lost when only the keyboard is unplugged).

## The runs

"Busy" means `stress-ng` with one full-speed process for each of the 4 cores. "Very busy" means 12 of them for the workspace tests and 16 for the driven tests. Every workspace run started with a fresh home folder.

| Tests | Machine | Runs | Time for one run | Failed by chance |
| --- | --- | --: | --- | --- |
| Workspace | quiet | 5 | 524 to 579 s | none |
| Workspace | busy | 5 | 747 to 802 s | 1 test, in 1 run |
| Workspace | very busy (extra) | 1 | 1522 s | 2 tests |
| Driven | quiet | 5 | | none |
| Driven | busy | 5 | | 1 test, in 3 runs |
| Driven | very busy (extra) | 8 | | the same test, in 1 run |

A quiet workspace run has 4138 tests that pass, 14 ignored, and 10 that can't pass on this machine. Those 10 are all of `ui_tests::prose_ui_tests`. They need the pinned Python packages, which I didn't install, and they failed in the same way in every run.

## Every test that failed by chance

| Test | How often | Cause | Too strict, or the app? |
| --- | --- | --- | --- |
| `music::ytmusic::tests::helper_errors_return_the_json_reason` | quiet 0 of 5, busy 1 of 5, very busy 0 of 1 | "Text file busy", see 1 below | The test |
| `settings_pages_are_reached_by_name_and_drawn_as_their_snapshots` (driven) | quiet 0 of 5, busy 3 of 5, very busy 1 of 8 | It looks before both halves of the screen have arrived, see 2 | The test |
| `guard_realistic_novel_full_book_search_fits_budget` | quiet 0 of 5, busy 0 of 5, very busy 1 of 1 | A speed limit measured by the clock, see 3 | The test |
| `guard_limits_book_opens_and_walks_within_budget` | the same | the same | The test |
| `a_single_near_limit_paragraph_can_open_scroll_and_jump` | quiet 0 of 5, busy 0 of 5, very busy 0 of 1, and once in a very busy run of the fix branch before its last commit | the same | The test |

And one that fails for a reason other than speed:

| Test | When | Cause |
| --- | --- | --- |
| `a_console_that_goes_away_ends_with_nothing_written` (`wros-boot`, `unlock_pty.rs`) | always under `nohup`, never otherwise | See 4 |

### 1. "Text file busy"

The test writes a small script and starts it at once. Tests run side by side. If another test starts a program while the script is still open for writing, that program briefly holds a copy of the open file, and Linux refuses to run a script that anyone has open for writing. I found nowhere that the app does this on Linux while it's running. The nearest is the YouTube Music setup, which is a command of its own.

I checked this with a small separate program that does the same thing on several threads. When it wrote the scripts itself, 1190, 1207 and 939 of 3200 starts failed with "Text file busy". When a shell wrote them, none of 3200 did, three times over. `prose_tools.rs` already uses that way round, with a comment saying why.

### 2. The Settings pages test

The app sends a frame to the terminal and its description of the page to a socket. Either can arrive first. The test waited for one and then checked the other:

- `tests/driven.rs:573` waits for the title on the screen, then checks the title in the description. The description was still the old one (3 busy runs).
- `tests/driven.rs:561` waits for the page in the description, then takes the snapshot from the screen. The frame wasn't there yet (1 very busy run).

`driven.patch` waits for both, and takes a snapshot only once the box is whole and has stopped changing. The snapshots themselves are the same. It also gives `a_narrow_console_lists_every_system_page` a wait for its rows.

### 3. The e-book speed tests

They allow 5 seconds for a chapter and 30 for a search through a whole book. They measured by the clock, so time that other programs used was counted too. They also run in a debug build. Under the very heavy load the search ran out of its 30 seconds, but it had only needed 11.7 seconds of the processor's time.

The branch keeps both limits and measures the time that the test's own thread worked.

**In the app:** a search in an e-book stops after 30 seconds by the clock, so on a slow and busy laptop it can show only part of the results. That's how it was designed, and I didn't see it go wrong.

### 4. The unlock test and `nohup`

`nohup` makes programs ignore the hang-up signal, and the test's child inherits that. The test closes the console and expects the child to end because of that signal. With `env --ignore-signal=HUP` it fails every time after 10 seconds, on a quiet machine too. Without it, it passes. On the branch the child gets the usual behaviour back before it starts.

## What is on `duet/steady-tests`

Five commits, starting from 3b142488. They merge into the newest draft (0bf74936) without conflicts.

| Commit | What it does |
| --- | --- |
| eaa2b6e | A shell writes the stand-in programs that tests start (`tests/support/program.rs`), used by the music, clipboard, voice and `cli_pdf` tests. `src/main.rs` gets three lines that load it for tests only |
| b2ff293 | The unlock test works under `nohup`, and its child is always ended |
| f29ac96 | Four tests check the order of things and not how long they took |
| b2c536c | Waits that end as soon as the thing happens may take up to 60 seconds, in 38 files or so |
| 4b8f1ca | The e-book limits count the thread's own work |

No check was removed without another in its place that catches the same fault. These are the ones to look at in a review:

- `src/app/timeline.rs`, `records_run_off_the_calling_thread`: allowed 5 ms. Now the worker is held, and the test checks that nothing has been recorded when the call returns.
- `crates/grimoire-core/src/sync.rs`, `a_window_that_owns_a_sprint_does_not_hold_up_saves_at_the_top`: the 500 ms check is gone. If the save were held up, it would return `Busy`, and the test already checks for `Held`.
- `crates/grimoire-brain/tests/brain/graph_rules.rs`: a fixed 20 ms sleep and an 80 ms wait became a wait for the late results. It now checks that each of them is discarded.
- `src/catalogue/search.rs`: the limit for one tick went from 20 ms to 2 s, and the slow reply it mustn't wait for from 300 ms to 3 s.
- `graph_query_r127.rs`: a cancelled run may take 10 s, not 500 ms. The check that it stopped before finishing its work is unchanged.
- Tests that stop a hung program (`epub_image.rs`, `backup_service.rs`, `wros-sys`, `tests/pdf_reader.rs`): the limit is longer, and the hung program sleeps longer still, so waiting for it is still a failure.

## The same pattern, left as it is

**Can't be fixed without touching the app or a file that's off limits**

- `crates/grimoire-core/src/recovery.rs:2030`, `restoring_onto_older_words_does_not_wait_for_itself`: allows 1.5 s, and the fault it looks for costs 2 s. A slow machine can take 1.5 s by itself. It needs a way for the test to see the wait.
- `src/display/desk.rs`: six 2-second waits, and a 700 ms limit at line 3008.
- `tests/driven.rs:704`: a fixed 500 ms sleep. If the machine is slow, "it left mid-sync" is checked too early and passes without checking much.
- `tests/driven.rs:434`: writes the stand-in locker and starts it, so it can meet "Text file busy" too.
- `crates/wros-wayland/src/lock/tests.rs:52`: a 1-second read limit.

**Can pass without checking anything on a slow machine**

- `src/catalogue/review.rs:2558`, `closing_or_changing_attachment_discards_in_flight_replies`: sleeps 120 ms for a reply that takes 80 ms. If the reply is late, there's nothing to discard.
- `src/ui_tests/epub_capture.rs:35`, `settle`: always 60 rounds of 5 ms, whether or not the page is ready.

**Speed limits on purpose**

These check that something doesn't become very slow on odd input. They have room to spare, and none failed. If one does, measuring the thread's own time would help here too: `epub/package.rs` (500 ms), `epub/reading.rs` (2 s, twice), `src/pdf_reader/text.rs` and `worker.rs` (1 s, twice each), `tests/epub_pictures.rs:459` (500 ms), `tests/pdf_reader.rs:587` (1 s), and longer ones in `bundle/restore.rs`, `pdf_reference.rs`, `book_file.rs` and `sessions.rs`.

**Others**

- A Brain query gives up after 1 second by the clock. Tests that expect complete results from one could fail on a very slow machine.
- `graph_query_r113.rs`, around line 490, is the opposite: its 300 ms limit has to be reached, so a much faster machine could fail it.
- Some tests write settings, themes and reader files into the real home folder (`~/.config/grimoire`, `~/.local/share/grimoire/reader`). Run them with `HOME` set to an empty folder.
- `drive_folder_browser_materialization_and_sync_forms_preserve_both_editors_at_all_sizes` fails when the path of the temporary folder is long, because the path is cut at 80 columns. That happens with a long `TMPDIR` and has nothing to do with speed.

## Checks on the changes

- **The branch, quiet:** one full workspace run without the last commit (620 s). Only the 10 prose tests failed.
- **The branch, very busy:** one full workspace run without the last commit (1656 s). The 10 prose tests and the three e-book tests failed, and nothing else. With the last commit, the e-book file passed 3 of 3 runs under the same load.
- **The newest draft (0bf74936) with the branch and `driven.patch`, quiet:** one full workspace run. 4139 passed, 14 ignored, and only the 10 prose tests failed.
- **The same, driven tests:** 5 of 5 busy runs and 5 of 5 very busy runs passed, with 11 tests each. On 3b142488 with the patch it was 12 of 12 and 12 of 12.
- `cargo fmt --check` is clean. Clippy with warnings as errors is clean for the workspace, and for `grimoire-tui` without default features.

"Text file busy" came up once in five busy runs, so passing runs alone don't prove that fix. The separate program in 1 is the better evidence.

## Not run

- The 10 prose tests, because the pinned Python packages weren't installed.
- The Typst tests that need Typst.
- The workspace tests with `--no-default-features`.
- Nix builds and VM tests, macOS and a real laptop. The machine was a 4-core cloud container with sway 1.9.
- The branch hasn't been through GitHub's checks.

## Questions for the owner

None that block anything. My picks: take `driven.patch` when `tests/driven.rs` is free, and leave the speed limits "on purpose" as they are until one of them fails.
