DUET REPORT 17

# Newer stores: loro 1.21.3 and rusqlite 0.44.0

**Both versions can go in, and going back works.** Old book files and old Brain data open, are complete, can be written to and open again. A file saved by the new versions opens in the pinned ones, for the book file and for Brain, and RC36 as shipped reads the new Brain data too. No test that passed before fails now.

- **Branch:** `duet/newer-stores` at `74026203`, from `claude/rc37-fix-open` at `46bca128`, with `duet/old-stores` (pull request 302) merged in. No pull request yet.
- **This report:** `duet/report-17`, folder `duet-reports/job-17`.

## Results per commit

| Check | Before (`7b2b4477`) | `loro` 1.21.3 (`88de9403`) | `rusqlite` 0.44.0 (`74026203`) |
|---|---|---|---|
| `cargo fmt`, `check-wros.py` | pass | pass | pass |
| Clippy, whole workspace | pass | pass | pass |
| Workspace tests | 4,222 pass, 18 fail | 4,230 pass, 11 fail | 4,230 pass, 11 fail |
| Brain with `qualification` | pass | pass | pass |
| Old book files, old Brain data | pass | pass | pass |
| Book rounds of job 16 | see below | no new fault | the same program |

**The 11 failures aren't from the new versions.** The same 11 fail before the change:

- **10 `prose_ui_tests`:** they need the pinned Python parts, which this machine doesn't have.
- **1 `every_interface_symbol_is_as_wide_as_the_layout_gives_it`:** `क` (U+0915) in `crates/grimoire-core/src/letters.rs` takes two cells in the font and one in the layout. This one is a real fault on `46bca128`.

The other 7 failures before were `lexicon_ui_tests` without the word list on this machine. I installed it before the later runs, and all 7 pass.

**Book rounds.** I played the rounds of `duet/book-runs` (at `47bf11cf`) with both versions. Every round was played to the end, faults or not (`WROS_BOOK_ALL=1`).

| Test | Rounds | Rounds with a fault, 1.21.3 | The same with 1.20.0 |
|---|---|---|---|
| two devices | 5,000 | 6 | 6, the same rounds |
| power cuts, shortened pasts | 5,000 | 6 | 6, the same rounds |
| a forgotten past | 5,000 | 5 | 5, the same rounds |
| three devices | 5,000 | 43 | 21 in the first 2,000, where 1.21.3 has 20 |
| a full disk, whole folders, long scenes, cut scenes, chapters that go, every script | 1,000 each | 21 in all | the two kinds that were new to me are there too |

So the tests are red with both versions, and the new one adds nothing. Nearly all of these rounds show the two losses named below. IDs in a book are random, which is why three devices differ by one round. The seeds and the other kinds:

- **`chose for the writer`, seed 29007298:** one laptop takes a word out, the other cuts that paragraph and joins its end to the next one. The merge drops the word without asking. One of the two did delete it, but the other had moved it, so the writer should be asked. It shows 20 of 20 times.
- **`doubled`, seed 2193564** (full disk): both cut the same paragraph, one also carries a passage away, and the answer *mine* leaves words twice. 4 of 4 with both versions.
- **`two places` and `never settled`, seed 5487868** (cut scenes): begins with two scenes in one file, and then the two laptops send each other changes without end.
- **`the folder has other chapters`, seed 6739070:** most likely a fault of the test, which `duet/book-runs` has mended since (`f6419a30`).

I passed these on here for job 16, whose part they are.

`grimoire-book` doesn't use `rusqlite`, so the second commit doesn't change that program and I didn't play the rounds again.

## What moved in `Cargo.lock`

- **`loro` commit:** `loro` 1.20.0 → 1.21.3, `loro-common` → 1.21.2, `loro-delta` → 1.21.0, `loro-internal` → 1.21.3, `loro-kv-store` → 1.21.2. Two packages go: `heapless` 0.8.0 (0.9.4 was already there) and `twox-hash` 2.1.5. The commit text says three, which is wrong.
- **`rusqlite` commit:** `rusqlite` 0.43.0 → 0.44.0, `libsqlite3-sys` 0.40.0 → 0.41.0 and `sqlite-wasm-rs` 0.6.3 → 0.7.1, which is only for programs in a web page. SQLite itself goes from 3.54.1 to 3.55.0.
- **`fsrs`** and everything else stay.

## One thing changed in how `loro` behaves

A laptop that was away too long gets a book with a shortened past. The old version said that something was missing. The new one refuses the file. Without a change, the writer would have read "a saved change can't be read" where WrOS means to say "this device was away too long to merge the two versions".

`Book::add` in `crates/grimoire-book/src/doc.rs` now treats both the same, and the new test `a_laptop_that_was_away_too_long_is_told_so` checks it. Nothing was lost in either case. The other way round, the pinned version already gave the wrong message, and that is fixed too.

## Going back

| Written by | Read by | Book file | Brain |
|---|---|---|---|
| new | pinned | works, 7 of 7 tests | works, 5 of 5, its SQLite cache too |
| new | RC36 (`main`) | RC36 has no book file | works, 5 of 5 |
| pinned | new | works, 8 of 8 | works, 5 of 5 |

**Many invented books:** each version wrote 6,750 books from random play with two and three laptops, cut-off saves and shortened pasts. Both versions read all 13,500 and agreed on every word, every past and the result of every merge. The files are about as large (7,114 bytes on average, 7,268 before).

## New tests on the branch

- **`crates/grimoire-book/tests/old_books.rs`:** a small invented project, saved by today's code (224 KB on disk): chapters, scenes, marks, a deleted scene, two laptops, two finished merges and a cut-off save. Its README has the recipe.
- **`crates/grimoire-brain/tests/old_stores.rs`:** the test of pull request 302 can now try going back too.

## Two losses I found on the way

Both are in today's code with any version of `loro`. The app doesn't call the merge yet, so no writer can meet them now. I didn't change the code.

1. **[*Both* can lose a paragraph](both-loses-a-paragraph.md)** when three laptops carried it to different chapters.
2. **[Two pieces of a chapter can want the same file](two-scenes-in-one-file.md).** This is the same fault as job 16's first one, with another test and two ways to fix it.

## For whoever merges this

- **Licence lists:** `os/licenses/RUST-THIRD-PARTY-NOTICES.txt` and `docs/software-licenses.json` still name the old versions. They were off limits for me. `python3 tools/generate-wros-manifests.py` writes them again.
- **`docs/superpowers/specs/2026-12-11-brain-outliner-design.md`** names `rusqlite` 0.43.0.

## Not checked

- The Nix build, the installer, the VM tests and the driven tests.
- The laptop. All of this ran on a cloud machine.
- The 10 prose tests above, and builds with fewer features.
- The release notes of `rusqlite` 0.44.0, which I couldn't find. I read what changed in its code where WrOS uses it.

## Scripts

`scripts/` has what I ran: `full.sh` (all checks of one commit), `goback.sh` (one version writes, another reads), `rounds.sh` (the book rounds), `cross.sh` with `cross_append.rs` (the 13,500 books; the second file goes at the end of `judge_sim.rs`). The paths in them are those of my machine.
