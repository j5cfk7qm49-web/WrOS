# Duet: fix the ledger fold again on PR 264 (CodeRabbit's third review)

Alan chose to keep the productivity ledger fold and have Duet fix it again in place on PR 264 (https://github.com/j5cfk7qm49-web/WrOS/pull/264). CodeRabbit's third review (after your round 148 fix, fb8c4e1f) found 7 more issues in `crates/grimoire-core/src/accounting.rs` (4 major) plus 3 architecture findings, all about crash recovery and acknowledged history going missing. Two productivity items from the review body are yours too.

**Branch:** cut `neon/fix-264-fold2` from `origin/neon/sweep-rc36-rest` (now at aa4c0f38, with your round 148 fix and Neon's 264a to 264c) and push only there. Claude merges it after review. Three Neon sessions are fixing the PR's other findings at the same time and are told to stay out of `accounting.rs`, `productivity.rs`, `pins.rs`, `spark.rs` and `src/app/productivity/`, so those are yours, plus `src/ui_tests.rs` for the CLI audit test and `assets/help/33-productivity.md`.

**What done looks like:** each finding is fixed with a test that fails without the fix, or answered with the reason it doesn't hold. Pay most attention to the first architecture finding: a writer already open during an interrupted fold must never have an acknowledged group dropped by recovery. fmt, clippy (`-D warnings`), `cargo test --workspace`, nix gates and the Python suite pass (known setup-only failures: the Drive folder browser UI test and wros-boot `a_console_that_goes_away_ends_with_nothing_written`). Help changes in the same commit (casual, warm, plain, short sentences, no em dashes, menu paths with `›`). No force-push, no merge, no CodeRabbit tags; Claude Code answers the PR threads.

**Off limits:** any saved-format change beyond what Alan already approved (the bigger settings, pins and Spark limits). If a fix needs one, stop on that finding and describe it in the report. WrOS ships on Linux only, but `accounting.rs` must still build everywhere; for the Windows directory-open architecture finding, the non-Unix path should not make ordinary reads fail (a no-op lock is fine there, as before).

**Report:** a table of comment id, verdict, fix in a line, test; the head SHA you pushed; check results.

## Architecture findings (CodeRabbit, whole-PR)

· An interrupted fold leaves the recovery journal and a surviving writer with…

An interrupted fold leaves the recovery journal and a surviving writer with conflicting authority over the same original. If a fold stops after moving one part but before moving another, an already-open rc36 writer with a pending group for that day can acquire the shared lock and append to its unchanged, still-active part. The store accepts the write and the writer dequeues the group. Recovery then archives the updated original but publishes replacements prepared before that append. App and audit can report complete history without the acknowledged group. The archive preserves the bytes, but ordinary reload or retry does not reconcile them. The base checkpoint had no fold that could remove the saved group from active history.

   · WrOS now makes ordinary ledger reads and checkpoints depend on opening the…

WrOS now makes ordinary ledger reads and checkpoints depend on opening the ledger directory itself. On Windows the non-Unix branch uses File::open without the directory-opening flag Windows requires. With the same user permissions and a valid existing ledger, the base could enumerate and read the parts, whereas head can fail before reading them or saving pending groups. An app can therefore get past the absent-directory path and create the first ledger part, then fail later checkpoints or reloads after the directory exists. The audit stays read-only but cannot finish, and retrying does not change the platform prerequisite. This is separate from whether concurrent folds are serialized.

   · The app checkpoint now owns maintenance as well as saving new groups, but…

The app checkpoint now owns maintenance as well as saving new groups, but it treats a failed fold like a no-op. After a successful flush, a fold error, including one after disk state changed, is converted to false. The checkpoint skips reload and can keep the prior complete flag while refreshing the snapshot and evaluating productivity milestones. The help says Edits will report an unfinished fold; the live checkpoint does not do so. Explicit reload reports the failure, but only after the user initiates it. Preserve the successful save result separately from the maintenance failure so the UI and dependent decisions do not rely on stale completeness.

## Findings

### 4974097164

`crates/grimoire-core/src/accounting.rs:509` (CodeRabbit comment 4974097164)

** Major** · **Data Integrity & Integration** · **Quick win**

**Keep newly saved work out of parts an interrupted fold will replace.**

A checkpoint can report that it saved an edit group, then recovery can remove that group from active totals. Before appending to a day with `fold.pending`, require recovery or return a retryable error that retains the group. Keep normal writes to days without a pending fold working.

### 4974097168

`crates/grimoire-core/src/accounting.rs:903` (CodeRabbit comment 4974097168)

** Major** · **Data Integrity & Integration** · **Heavy lift**

**Check operation IDs before a fold can hide a conflict.**

Suppose a past day has two eligible parts, and one operation ID also appears in a valid part on another day. Before this change, a ledger read rejected that conflict. At the fold threshold, `load` now folds before the global check. The fold checks IDs only within its batch, then replaces them. The later read can accept both records and mark their totals complete. The same problem applies to a duplicate outside the selected batch on the same day.

Check folding candidates against operation IDs outside the batch before changing any IDs. Preserve the existing conflict warning instead of publishing totals from ambiguous history.

### 4974097175

`crates/grimoire-core/src/accounting.rs:968` (CodeRabbit comment 4974097175)

** Major** · **Data Integrity & Integration** · **Quick win**

**Do not publish a fold marker that recovery cannot read.**

A batch can fit both part scan limits and still produce a marker above 1 MiB. For example, 8,192 compatible one-entry parts with 120-character session names fit the batch limits. A standalone serialization check with those filenames and one replacement produced a 1,146,942-byte marker. The publisher has no byte check. If WrOS stops after publishing it, both the app and `check-config` reject the marker, even if all originals remain active.

Check the serialized marker before staging or publishing anything. If it exceeds the reader's limit, plan a smaller batch. Keep the reader's bound in place.

### 4974097181

`crates/grimoire-core/src/accounting.rs:1031` (CodeRabbit comment 4974097181)

** Major** · **Data Integrity & Integration** · **Quick win**

**Validate replacements before finishing recovery.**

If one original has already moved and the staged replacement is truncated to zero bytes, `regular_file` accepts it. Recovery archives the remaining originals, publishes the empty file, and removes `fold.pending`. The next read still reports incomplete history, but retry no longer has the marker that identifies the interrupted fold.

Validate each selected staged or committed replacement as a bounded v1 part, with the expected filename and day, before moving any remaining original. If validation fails, keep the marker and report the incomplete history. A valid replacement can still finish recovery.

### 4974097172

`crates/grimoire-core/src/accounting.rs:945` (CodeRabbit comment 4974097172)

** Minor** · **Functional Correctness** · **Quick win**

**Keep valid empty parts from making history unavailable.**

A past day with 1,024 valid empty parts triggers folding. The planner produces no replacements and treats zero as a reduction. Journal validation then rejects the empty replacement list, and `reload` exits before it can read the ledger. The previous reader accepted the same parts and returned no recorded edits.

Skip a batch with no replacements before preparing the archive, or publish one valid empty replacement. Nonempty batches should still fold normally.

### 4974097189

`crates/grimoire-core/src/accounting.rs:1467` (CodeRabbit comment 4974097189)

** Minor** · **Performance & Scalability** · **Quick win**

**Avoid quadratic work when one merge key has many full groups.**

The index avoids comparisons across different keys, but it still scans every previous group for the same key. A valid batch of 16,384 same-key entries at the operation limit requires 134,209,536 candidate checks. An explicit fold can admit that batch, then write nothing because no group fits. Automatic maintenance can do the same work once its threshold is reached, on the checkpoint path.

Keep full targets out of searches for groups that cannot fit them. Add a same-key case to the comparison-count test; the distinct-key case does not cover this path.

### 4974097194

`crates/grimoire-core/src/accounting.rs:2709` (CodeRabbit comment 4974097194)

** Minor** · **Stability & Availability** · **Quick win**

**Keep the lock held until the test attempts maintenance.**

If the test thread is delayed for more than 400 ms after receiving the notification, the owner releases the lock before `Ledger::load` attempts maintenance. The loader correctly recovers the fold, but the test fails because it expects the marker and staging to remain.

Have the owner wait for a release signal. While it holds the lock, call the nonblocking `fold_if_needed` and assert that it defers maintenance. Release the owner before calling a reader that waits for the shared lock.

### body1

`assets/help/33-productivity.md:53` (in the review body, no thread; commit as `Fix CR264-body1: …`)

**Document both rc35 history limits.**

assets/help/33-productivity.md, lines 53 · Functional Correctness · Minor · Low value
A writer can return to rc35 with a settings file under 1 MiB and still lose access to productivity settings. rc35 rejects more than 128 retained sprints or 120 prior calendars. Add both limits here, as in CHANGELOG.md:11.
As per coding guidelines, “Every change that adds, removes or alters something a writer can see or press updates the help in the same commit.”

Source: Coding guidelines

**What to change:** Review comment at @assets/help/33-productivity.md at line 53:
Update the `productivity.json` help text to document that rc35 rejects settings with more than 128 retained sprints or 120 prior calendars, even when the file is under 1 MiB; preserve the existing description of current-version limits.

### body2

`src/ui_tests.rs:16475` (in the review body, no thread; commit as `Fix CR264-body2: …`)

**Isolate the CLI audit test from the developer's personal settings.**

src/ui_tests.rs, lines 16475 · Functional Correctness · Minor · Low value
This test runs check-config against a temporary project, but the command also validates the runner's personal diagnostic settings when HOME is set. A malformed personal profile or a nonexistent HOME makes the assertion fail even when the project passes every check.
Pass a fixture profile root to the audit or run the command in a subprocess with a temporary HOME. Do not change process-wide HOME in a parallel test.

**What to change:** Review comment at @src/ui_tests.rs at line 16475:
Update the `check-config` audit test that calls `crate::wros_cli::command` to isolate it from the developer’s personal diagnostic settings: pass a fixture profile root, or run the command in a subprocess with a temporary `HOME`. Do not change process-wide `HOME` in a parallel test.
