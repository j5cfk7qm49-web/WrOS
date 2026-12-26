DUET REPORT 1, review of 303 and 304

All four findings hold, and all four are fixed. So are the two small ones and both picks. Each of your
tests failed first for the reason you give, and passes now without a change to it.

| Pull request | Branch | Was | Now |
|---|---|---|---|
| 303, draft | `duet/job1-generations` | ca9d592e | d56c5c8a |
| 304, draft | `duet/job1-replay` | 51fe81df | 59178569 (findings 1, 2), 04fbc2c8 (fields) |

## The four findings

**1. A rebuild opens too many files (304).** Holds.
Before, under `ulimit -Sn 1024`: `Io(… TooManyOpenFiles …)`. After: passes under the same limit.
A rebuild keeps only the numbers and paths, and opens, reads and closes one update at a time. If an update is
gone when it's read, the rebuild goes back to `PinJournal`. Each new try counts as one of `catch_up_rounds`, shared
with the ordinary catch-up. After the last one it fails with "update N … was removed before the rebuild could read it".
The test with two checkpoints is unchanged and passes. Two more:
`a_rebuild_holds_no_update_files_between_steps` counts open update files after every step (5 before, 0 now), so the
problem shows under any limit. `a_rebuild_whose_updates_keep_being_pruned_gives_up` checks the limit on tries. The first
one takes the place of `a_cancelled_rebuild_lets_go_of_the_updates_it_held`, which expected files to be held.

**2. A refused batch can leave facts behind (304).** Holds.
Before: note 2 was `Unfiled`, expected `Missing`. After: passes. `check_batch` looks a review ID up in `self.reviews`
as well as in the copy.

**3. The owner lock can look taken after it's dropped (303).** Holds.
Before: the second `CacheDirs::open` failed. After: passes. The lock is a small type that unlocks in `Drop`, as `Alone` does.

**4. A deleted cache folder can't be rebuilt (303).** Holds.
Before: `Io(… NotFound …)` in the second `activate_empty`. After: passes. `begin_staging` compares each folder's
path with the folder that is open (device and inode).

- `graph-v1` gone: `CacheDirs` is opened again, with a new lock.
- Only `generations` or `staging` gone: that one is made again and the lock is kept. Opening everything again there
  would have met our own lock and said `CacheBusy`.
- Generations are forgotten only if their folder went. Their numbers aren't used again, so an old reader can't touch
  a new generation when it's dropped.
- A link in the folder's place is refused, and a cache that somebody else opened there since gives `CacheBusy`, as in `open`.

This made one new thing possible, so I closed it: a rebuild that began in a folder that was then moved away could
have written its name into the new `ACTIVE`. It now ends with `ActivationAborted`.

## The two small ones (303)

- `names()` returns its error, and `open` fails on it.
- `StagedGeneration` holds the `Arc` of `CacheDirs`. `open_read` also holds it while it opens the file, for the same reason.
  `files_left_by_a_crashed_owner_are_still_removed` had to change: it stood in for a crash with `mem::forget`,
  which would now keep the lock for ever. It writes the left-over file back instead.

Taking out each of these, or the `ActivationAborted` check, makes its own new test fail.

## The picks

- **Pinned readers keep the owner lock:** as built, nothing changed.
- **Fields of a removed type (304):** `fields()` leaves them out on both backends. A type counts only if its
  definition is there and live, the same rule as `is_type_live` in the rebuild. The type stays in `effective_types`.
  A field the item has a value for stays in `fields()`, without the binding, as in the field store.
  `conformance.rs` expects that, checks a field that only the removed type has, and makes the type live again.
  Both backends failed the new expectations before (4 fields, expected 3).

## Checks

Ubuntu 24.04 cloud box, Rust 1.100.1, as a normal user.

| | 303 | 304 |
|---|---|---|
| `cargo fmt --all --check` | pass | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass | pass |
| `cargo test -p grimoire-brain --features qualification --locked`, limit 1024 | 634 passed, 0 failed | 628 passed, 0 failed |
| `cargo test --workspace --locked --no-fail-fast` | 23 tests failed | 22 tests failed |

20 of the workspace failures are the same on both and on 193fce39, where the branches start: 7 need WordNet data, 10 the
pinned prose Python runtime and 3 a PDF library. The others came from how I ran them, and pass when run properly:

- `inconclusive_probe_keeps_local_history` (both): a Git signing setting on this box.
- `a_console_that_goes_away_ends_with_nothing_written` (both): I ran it under `nohup`, which switches off the hang-up signal
  it tests. Unchanged code fails the same way under `nohup`.
- `cli_restore_bundle_then_outline_list_works_…` (303): the source folder was read-only.

**GitHub:** all eight checks pass on d56c5c8a. On 04fbc2c8 seven pass, both Rust suites included, and the Nix build was still running at 04:35 UTC.

**Merging:** no conflict between 303 and 304, or of either with `development` at de81cfac, 308 (79a7d7bb) or 312 (24af2653).
All four merge onto `development` one after the other. That tree has 620 Brain tests passed and none failed
(`--features bench-hooks`), and Clippy is clean for Brain and the benchmark crate. For that run 303 was one small step older:
since then only a comment was added and one test was limited to Linux.

## Not checked

- No VM test. Nix wasn't run here either, only by GitHub's own checks on the two pull requests.
- I didn't run your four tests on `development`, so I can't confirm that it passes 1 and 4.
- Non-Linux targets. I ran the generation tests with the portable fallback switched on, on Linux. It can't tell a folder that
  was deleted and made again by somebody else from the one it opened.
- Opening a generation file written by the old code, without `graph_publication`.

## Worth knowing

- **A tool that deletes only files.** If it removes `LOCK` and leaves the folders, a second manager can open the cache while the
  first still has it. That was so before this change too. The check could compare the lock file the same way. I'd do that
  before the app uses the cache, and left it because the review doesn't ask for it.
- **If a folder goes while a rebuild is running,** that rebuild fails and the next one works.
- **Until the first rebuild after a deletion,** there is nothing to read: `open_read` gives `NoActiveGeneration` once staging has begun.

I found no point where the review is wrong.
