# WrOS, Neon round 148, part b: fold the productivity ledger

Astra (a separate reviewer) found that the productivity ledger stops working after about 550 hours
of active editing: WrOS flushes a small part every 30 seconds while you type, and `Ledger::read_all`
refuses the ledger past 64 MiB or 16,384 files. Goals and the calendar then stop reporting. Raising
the limit only delays this. **The owner's decision:** fold old parts together.

What to do:
- When the ledger passes a sensible threshold (for example 1,024 part files or 8 MiB), fold sealed
  parts from before today into one part **in the existing part format**, so an older WrOS can still
  read the folded part. Totals, goals, the calendar and exact lifetime baselines for accepted
  challenges must come out identical before and after folding.
- Keep the originals: move the folded parts into an archive folder inside the ledger directory that
  `read_all` does not read. Nothing is deleted.
- Fold safely: write the new part first (fsync), then move the originals, so a crash at any point
  leaves either the old parts or the new part counted, never both and never neither. Add a test that
  simulates a crash between the two steps and checks the totals.
- Tests: totals identical across a fold; a ledger that would have passed 16,384 parts keeps loading;
  crash safety as above.

Your files: `crates/grimoire-core/src/accounting.rs`, `src/app/productivity/accounting.rs`,
`docs/DAILY_CHALLENGES.md`, their tests, and `CHANGELOG.md`. Nothing else: another session raises
the other limits on the same branch.

**Start from the current `origin/neon/sweep-r148`**:
`git fetch origin neon/sweep-r148 && git checkout -B neon/sweep-r148 origin/neon/sweep-r148`.
Another Neon session works on the same branch at the same time, on other files, so stay inside
your file list.

Rules:
- One commit per finding, with a test that fails without the fix. Subject: `Fix <id>: <what changed>`.
- **No saved-format change.** Files must keep their current layout and fields, so an older WrOS
  can still read anything that stays under its old limits. Only the limits change.
- Keep every existing test working, and update the tests that pin the old numbers.
- Add one line per change to `CHANGELOG.md` under the unreleased rc36 section, saying plainly that
  WrOS rc35 cannot open the file once it grows past rc35's old limit.
- Update any help or doc that states the old limit (`grep -rn` for the old number in `assets/help`
  and `docs`). Style: casual, plain, short sentences, no em dashes.
- **Do not touch `apps/mobile`.**

**Building:** don't link the `grimoire-tui` test binary (shared disk). `grimoire-core` is small,
so do run its tests: `cargo test -j2 -p grimoire-core` and show each new core test failing first.
Type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings`, then
`cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Use `CARGO_TARGET_DIR=/tmp/target-r148b`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, and delete the
target dir before you package. For tests in the app binary, say what each should print when it
fails on the old code; the coordinator runs them on a bigger machine.

Deliver `WrOS-Neon-result-r148b.zip` with `NEON_REPORT.md` (a table: finding id, what changed,
test, failure before the fix (as run, or expected), checks run) and
`git format-patch origin/neon/sweep-r148..HEAD`. No credentials, and never ask for any.

## Astra's finding

### NRISK-143-002 · Major · owner

src/app/productivity/accounting.rs:checkpoint_productivity flushes groups every 30 seconds during continuous editing. Ledger::read_all (crates/grimoire-core/src/accounting.rs:570–635) fails above 64 MiB or 16,384 files, while flush continues adding parts. At 1 KiB per group and 120 groups per hour the byte cap is about 546 active hours. After reopening, refresh_productivity_snapshot marks history incomplete and Snapshot::value stops reporting recorded goals and calendar net. Reload encounters the same files. This is separate from N143-007 forecast work.

Choose an archival or summary policy before the busiest projects reach 64 MiB. Preserve originals, exact lifetime baselines for accepted challenges and old-reader access. docs/DAILY_CHALLENGES.md documents the bound.

Populate valid parts just over 64 MiB, reopen via Productivity::load and verify recorded totals remain available and an accepted challenge retains its baseline through archival and reload.

