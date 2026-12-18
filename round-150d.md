# WrOS, Neon round 150d: six round-150 tests that fail when run

A full local test run of round 150 (merged with rounds 146, 160 and 161) found these failures. None
of them fail on `development`. Your sandbox can't run the app's tests, so they never ran before.

**Start from the current branch:** `git fetch origin neon/sweep-r150 && git checkout -B neon/sweep-r150 origin/neon/sweep-r150`.

For each one, read the code path step by step and decide: is the **test** wrong (bad setup or a wrong
expectation), or is the **fix** wrong or incomplete? Fix whichever it is. Explain your reasoning per
test in the report, since you can't run them. One commit per test: `Fix test <name>: <what>` or
`Fix CR249-0xx: <what>`.

1. `app::overlays::import::inbox::tests::rc36_cr249_053` (from 4ba1a2ad), `src/app/overlays/import/inbox.rs:2444`:
   `assertion failed: store.match_entry(&original, dir.path()).is_some()`. The receipt store no
   longer matches the original entry after the fingerprint gained device and ctime. Check that the
   test's `original` entry carries the same `local_dev` / `local_ctime_*` that the store recorded,
   and that `match_entry` compares like with like.
2. `rc36_cr249_056` (e64e3b1d), `inbox.rs:2271`: "PageDown on a nonempty page must advance the inbox
   page instead of moving sel by 10", left `0`, right `50`. PageDown didn't page.
3. `rc36_cr249_057` (b807d83d), `inbox.rs:2322`: left `(0, 50)`, right `(50, 50)`. Probably the same
   root cause as 2: check how the test builds "another page exists" and whether the key reaches the
   inbox's paging code.
4. `app::read::pdf::review::rc36_cr249_035_tests::rc36_cr249_035_duplicate_dialog_returns_pending_outcome`
   (7eca2b2a / 09921cd4), `src/app/read/pdf/review.rs:1240`: `unwrap()` on `Err("A file is already
   being added")`. An earlier step in the test leaves an add in progress; find it.
5. `pdf_reader::tests::cr258_arch_3_foreground_permit_preempts_background_scan` (1475993c),
   `src/pdf_reader/mod.rs:435`: panics with `background permit: Busy`. The test expects to take the
   background permit at that point; work out whether the permit is still held from an earlier step.
6. `ui_tests::a_synced_drive_book_imports_with_its_sync_identity` (an **older** test that passes on
   development), `src/ui_tests.rs:6003`: left
   `".../Documents/.wros-import-drive-fRo9do/Clip says Hello World."`, right
   `".../Documents/Clip says Hello World."`. The imported book's recorded path is the private staging
   folder instead of its final place. Suspect a8a8a3d4 (MAJ-C-003, "stage Drive New/KeepBoth
   privately", `src/app/overlays/import.rs` around the `.wros-import-drive-` prefix). The test is
   right: fix the code so the final path is recorded after the staged copy moves into place.

No saved-format changes beyond what round 150 already does. No new dependencies.

**Building:** don't link the `grimoire-tui` test binary. Run `cargo check -j2 -p grimoire-tui --tests`
(`CARGO_TARGET_DIR=/tmp/target-r150d`, `CARGO_INCREMENTAL=0`, debug info off) only if `df -h /` shows
at least 2 GB free; paste the last lines, which must say `Finished`. Delete the target dir before
packaging.

Deliver `WrOS-Neon-result-r150d.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r150..HEAD`. No credentials.
