# WrOS, Neon round 148, part c: keep the ledger readable by rc35

Your round 148b (ledger folding) is applied and pushed: **start from the current
`origin/neon/sweep-r148`** (`git fetch origin neon/sweep-r148 && git checkout -B neon/sweep-r148 origin/neon/sweep-r148`).
It also holds round 148a (the 64 MiB limits) and a merged changelog.

The coordinator reviewed the fold line by line. The crash handling is good: an interrupted fold reads
either the originals or the folded parts, never both and never neither, and recovery finishes it.
Folded parts pass rc35's own checks, and challenge baselines are lifetime totals, so they stay exact.

**One problem to fix:** the archive is `.grimoire/writingdeck/ledger/archive/`, inside the ledger
folder. rc35's `read_all` bails on any non-date directory there ("unrecognized ledger entry"), so after
the first fold, rolling back to rc35 loses goals and calendar history. The brief asked that an older
WrOS can still read the ledger.

What to do:
- Move the archive **beside** the ledger: `.grimoire/writingdeck/ledger-archive/<day>/`. Create
  nothing new inside `ledger/` except the folded parts themselves and the short-lived `fold.pending`
  and `*.json.fold` files (rc35 skips files that don't end in `.json`).
- Keep `read_all` skipping an `archive` folder if one exists (so a ledger folded by this branch before
  the fix still reads), but never create it.
- Add a test that simulates rc35's reader on a folded ledger: run the pre-fold `read_all` logic (copy
  rc35's loop from `git show 6dc780ef:crates/grimoire-core/src/accounting.rs` into the test as a helper)
  and check it reads the folded ledger with the same totals. It must fail before your fix.
- Update `CHANGELOG.md` and `docs/DAILY_CHALLENGES.md` to the new path, and say plainly that rc35 still
  reads a folded ledger, except while a fold is half done (a rollback at that exact moment can show
  smaller totals until rc36 finishes the fold).

**Building:** `cargo test -j2 -p grimoire-core` (show the new test failing first), then
`cargo clippy -j2 --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`,
`python3 -I tools/check-wros.py`, with `CARGO_TARGET_DIR=/tmp/target-r148c`, `CARGO_INCREMENTAL=0`,
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Delete the target dir before packaging.
Your files: `crates/grimoire-core/src/accounting.rs`, `src/app/productivity/accounting.rs`,
`docs/DAILY_CHALLENGES.md`, `CHANGELOG.md`.

Deliver `WrOS-Neon-result-r148c.zip` (build it with Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r148..HEAD`. Commit subject: `Fix NRISK-143-002: keep the ledger
archive outside the ledger so rc35 can still read it`. No credentials, and never ask for any.
