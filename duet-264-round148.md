# Duet: fix round 148 in place on PR 264

Alan asked for Duet to fix round 148's CodeRabbit findings in place on PR 264 (https://github.com/j5cfk7qm49-web/WrOS/pull/264). Round 148 (Neon, NRISK-143-002 and NRISK-142-002) folds old productivity ledger parts into an archive and raises the size limits of the settings, pins and Spark stores.

**Branch:** cut `neon/fix-264-148` from `origin/neon/sweep-rc36-rest` and push only there. Claude merges it into the PR branch after review. Three Neon sessions are fixing the PR's other findings at the same time; they are told to stay out of `accounting.rs`, `productivity.rs`, `pins.rs` and `spark.rs`, so those are yours.

**What done looks like:** each finding below is fixed with a test that fails without the fix, or answered with the reason it doesn't hold. fmt, clippy (`-D warnings`) and `cargo test --workspace` pass. A writer-visible change updates `assets/help` in the same commit (casual, warm, plain, short sentences, no em dashes, menu paths with `›`). No force-push.

**Owner decision (Alan, 2026-12-17):** keep the bigger settings, pins and Spark limits. Alan is OK with a file saved under the new limits not fully opening in rc35 after a rollback. So the last architecture finding (rollback) needs no code change. Answer it on the PR with Alan's decision. Per AGENTS.md, add a line to `CHANGELOG.md` saying plainly what rc35 can't read: productivity settings over 1 MiB, and pin or scratchpad counts above rc35's caps.

## Architecture findings (CodeRabbit, whole-PR)

- major: Ledger folding and recovery grant project-controlled filesystem state
authority over moves and cleanup that the base loader did not perform. On a
threshold-triggered fold, the new sibling archive destination is not checked by
the symlink guard, which inspects entries inside the active ledger instead. On
replay, the journal's recorded filenames are used for filesystem mutations
without validating that they belong to the affected day and fold. Opening or
auditing a project can therefore act outside the intended ledger paths under the
invoking user's existing filesystem permissions. No concurrent path swap is
required for the missing checks.
- minor: WrOS check-config no longer honors its read-only audit contract. Its
unchanged call to Ledger::load now starts a fold when the threshold is met or
replays an existing journal. An audit can move original files and commit
replacement files, yet its successful result still says “No files changed.” This
occurs with a valid project and no concurrent writer or crash. The CLI needs an
inspection path that cannot take ownership of ledger maintenance.
- minor: The new fold makes availability of otherwise intact history depend on a
recovery marker that is not published atomically. If a process stops during the
marker write, the original parts can all still be present while fold.pending is
empty or incomplete. On restart, recovery parses the marker before checking the
originals, so reload marks the ledger incomplete and check-config refuses to
finish. Restarting again does not resolve it. The accounting store must publish
a complete marker atomically or provide a safe recovery decision for this
pre-transfer state.
- minor: Two ordinary consumers of the same project can now both take ownership
of folding the same history. If the app and check-config both snapshot an
eligible day before either moves the originals, they can publish different
replacement sets for the same receipts under one shared marker. The new receipt
identities pass duplicate-ID checking, and a later reload can count both sets as
valid history. An overlapping reader can also miss the marker and see only a
partial active set. The archive retains evidence for repair, but normal restart
does not reconcile two committed replacement sets. Unlike the base read path,
the new path needs an exclusive transition owner and a consistent reader view.
- minor: The productivity writer and the configuration audit no longer agree on
what constitutes valid saved state. The app uses the new 64 MiB settings store,
but check-config still opens the same productivity.json with the default 1 MiB
limit. After a successful save above 1 MiB, the current app can reopen the file
while the current CLI exits before auditing the ledger, challenges, or Spark.
Previously the writer and auditor shared the cap. The CLI must use the owning
settings loader to restore the audit contract.
- minor: Rollback of the executable no longer restores access to all project
state the new release can save. Once productivity settings exceed the base
reader's limit, the base app preserves the file but opens without a writable
settings store and disables tracking, achievements, and challenges. Newly valid
pin or scratchpad counts can also make the base validator reject the entire
affected index, rather than just ignoring the extra items. Reopening the intact
files with the new build restores access; there is no evidence that the checked
base refusal paths silently overwrite them. A downgrade needs compatible state,
not just a compatible ledger format.

After applying the fix, consider running `coderabbit review --agent` for local
review. Visit https://docs.coderabbit.ai/cli?utm_source=ghpr
```

Plus one outside the diff: `src/app/spark.rs:760`. The `u` reload path still reads with the 1 MiB default; use `read_with_limit` with `SPARK_MAX_BYTES` (moot if the Spark limit goes back to its old cap).

## Inline findings (13)

### Major: Keep `check-config` read-only.

`crates/grimoire-core/src/accounting.rs:575` (CodeRabbit comment 4972257797)

`grimoire wros check-config PROJECT` can rewrite a valid project and still print “No files changed.” The command calls `Ledger::load` (`src/wros_cli.rs:87`, `src/wros_cli.rs:106`). With 1,024 compatible parts on a past day, the new `reload` path writes a replacement and archives the originals before returning. The previous reader did not write. Give `check-config` a read-only ledger audit that never folds or recovers on disk. Keep maintenance on a separate write path.

**Suggested change:** @crates/grimoire-core/src/accounting.rs at line 575:
Keep `check-config` read-only by separating its ledger audit from the write-capable `Ledger::load`/`reload` path: auditing must not fold or recover files on disk. Preserve folding and recovery on a separate maintenance path using `fold_if_needed` where appropriate.

### Major: Do not recover a fold that another process is still running.

`crates/grimoire-core/src/accounting.rs:620` (CodeRabbit comment 4972265676)

A second load can remove the first fold's staged parts. The first load can then report a complete ledger with that day's totals missing. Serialize fold and recovery for the same project, and require every replacement to be present before reporting success.

Step by step

1. The first load writes and syncs `fold.pending`. It has not moved any originals yet. (`crates/grimoire-core/src/accounting.rs:779-796`)
2. **A second load treats the live fold as interrupted.** It sees all originals and removes the staged parts and marker. (`crates/grimoire-core/src/accounting.rs:619-620`, `crates/grimoire-core/src/accounting.rs:948-961`)
3. The first load archives the originals, skips the missing staged parts, and returns `Ok(true)`. It then reads the active directory without a marker and sets `complete = true`. (`crates/grimoire-core/src/accounting.rs:797-820`, `crates/grimoire-core/src/accounting.rs:907-944`, `crates/grimoire-core/src/accounting.rs:580-584`)

**Expected:** The active ledger still counts the day's recorded work.

**From code:** The originals remain in the archive, but neither reload nor retry restores them to the active ledger.

**Suggested change:** @crates/grimoire-core/src/accounting.rs around lines 619 - 620:
Serialize fold creation and recover_pending_fold for the same project so recovery cannot treat a live fold as interrupted. Ensure every staged replacement is present before the fold reports success; if any is missing, do not report success or allow the active ledger to be marked complete while that day’s totals are absent.

### Major: Apply scan limits before folding or collecting journal parts.

`crates/grimoire-core/src/accounting.rs:710` (CodeRabbit comment 4972257807)

A past day over 64 MiB can be read and deserialized in full before `read_all` has a chance to enforce its byte limit. Likewise, the journal branch collects listed and unrelated files without charging them to the file limit. The documented bounds no longer bound a reload. Enforce a file and byte budget during fold planning and across both read branches. If larger ledgers need repair, use bounded batches rather than loading an entire day before checking the budget.

Also applies to: 897-905

**Suggested change:** @crates/grimoire-core/src/accounting.rs at line 710:
Update the ledger fold-planning and read paths, including the statefile::read call and read_all, to enforce the documented file and byte budgets before reading or collecting journal parts, charging both read branches to the same limits. If larger ledgers require repair, process them in bounded batches rather than loading an entire day before checking its size.

### Major: Publish `fold.pending` atomically.

`crates/grimoire-core/src/accounting.rs:792` (CodeRabbit comment 4972257812)

If WrOS stops after creating `fold.pending` but before writing its complete JSON, every reload fails before reading the intact originals. `write_synced` creates the final file before writing its contents, and recovery requires valid JSON (`crates/grimoire-core/src/accounting.rs:1023-1032`, `crates/grimoire-core/src/accounting.rs:948-951`). Write and sync the journal under a temporary name, then publish it atomically before moving originals. Add an interruption test before marker publication; both existing fixtures start with a complete marker.

**Suggested change:** @crates/grimoire-core/src/accounting.rs at line 792:
Update the `fold.pending` publication flow around `write_synced` so the complete journal is written and synced under a temporary name, then atomically renamed to `journal_path` before any originals are moved. Add an interruption test before marker publication that verifies intact originals remain reloadable; do not rely only on the existing fixtures, which begin with a complete marker.

### Major: Reject archive links before moving ledger parts.

`crates/grimoire-core/src/accounting.rs:796` (CodeRabbit comment 4972257820)

If a project has a linked `ledger-archive` directory, a valid fold can move records into a directory outside the project. The same applies to recovery. Someone who supplies the local project tree must arrange the link and have the user run a fold or recovery. The check at `crates/grimoire-core/src/accounting.rs:606-610` guards `ledger/archive`, not the sibling destination that the writes use. Use a shared checked archive-directory helper in both paths. Require real directories for the sibling archive and its day directory.

Also applies to: 963-964

**Suggested change:** @crates/grimoire-core/src/accounting.rs around lines 795 - 796:
Update both fold and recovery paths to use a shared checked archive-directory helper before moving ledger parts. Validate that the sibling archive directory and its day directory are real directories, rejecting linked destinations; use the existing archive_dir destination logic in both paths.

### Major: Validate recovery paths before using them in filesystem operations.

`crates/grimoire-core/src/accounting.rs:950` (CodeRabbit comment 4972265683)

A user who audits an existing project gives WrOS access to its `fold.pending` file (`src/wros_cli.rs:66-88`, `crates/grimoire-core/src/accounting.rs:619-620`). Recovery accepts names from that file and uses them in moves and staging cleanup without requiring them to be ledger filenames. Someone who supplies the project metadata can direct those operations outside the ledger, subject to the user's filesystem permissions. The checked ledger root does not constrain the names read from the marker.

Use one bounded, no-symlink journal loader for recovery and `read_all`. Validate every name as a single canonical part filename before resolving it. Guard the resolved source, staging, and destination paths before any mutation.

**Suggested change:** @crates/grimoire-core/src/accounting.rs at line 950:
Update the FoldJournal loading paths used by recovery and read_all to share a bounded, no-symlink loader. Before resolving any journal-provided name, validate it as a single canonical part filename; before mutation, guard the resolved source, staging, and destination paths so operations remain within the ledger.

### Major: Keep the recovery marker when a replacement is missing.

`crates/grimoire-core/src/accounting.rs:980` (CodeRabbit comment 4972257824)

If a pending fold has already archived an original and a replacement is missing from both staging and the active directory, recovery skips the missing part and removes `fold.pending`. The normal reload runs recovery first (`crates/grimoire-core/src/accounting.rs:619-620`), so it never reaches the missing-part check at `crates/grimoire-core/src/accounting.rs:881-890`. It can accept smaller totals as complete. Validate the full set of staged or committed replacements before moving more originals or removing the marker. Keep the marker and report the ledger incomplete if that check fails.

**Suggested change:** @crates/grimoire-core/src/accounting.rs around lines 976 - 980:
Update fold recovery in accounting.rs to validate that every expected replacement exists in staging or the active directory before moving any more originals or removing fold.pending. If any replacement is missing, retain the marker and report the ledger as incomplete so normal reload cannot accept partial totals.

### Major: Avoid rescanning all prior entries for every merge candidate.

`crates/grimoire-core/src/accounting.rs:1049` (CodeRabbit comment 4972257830)

A past day with 256 full parts and 32,768 distinct source references takes 536,854,528 merge-predicate evaluations. With 320-character references, the files cross the 8 MiB trigger from the reference text alone. None of the entries merge, so packing still yields 256 parts and the fold writes nothing (`crates/grimoire-core/src/accounting.rs:732-776`). The next eligible checkpoint can repeat the same work. Index candidates by date, zone, source, mode, and origin. Keep the existing count and activity checks within each matching set.

**Suggested change:** @crates/grimoire-core/src/accounting.rs around lines 1042 - 1049:
Update the merge-candidate search in the accounting fold to index entries by date, zone, source, mode, and origin, then run can_merge_counts and can_merge_activity only within the matching candidate set. Preserve the existing merge behavior while avoiding a full scan of prior entries for each candidate.

### Minor: Let a writer continue after its part is folded.

`crates/grimoire-core/src/accounting.rs:801` (CodeRabbit comment 4972265679)

If a writer returns to a past civil date after a clock rollback, its next checkpoint can fail until the writer explicitly reloads. The fold moves the file that its cached `Store` still expects. `flush` reuses that store, and fingerprint verification rejects the missing file (`crates/grimoire-core/src/accounting.rs:469-488`, `crates/grimoire-core/src/statefile.rs:112-119`). Before folding, the unchanged file passed that check. Pending groups remain queued, but a normal retry uses the same stale writer.

Invalidate affected writers after a local fold. For a fold by another client, refresh or rotate the writer only after confirming that maintenance retired the old part. Keep the conflict check for ordinary external edits.

**Suggested change:** @crates/grimoire-core/src/accounting.rs at line 801:
Update the part-folding flow around fs::rename and the affected writer’s Store: invalidate writers after a local fold, and for folds by another client refresh or rotate a writer only after confirming maintenance retired its old part. Preserve fingerprint conflict checks for ordinary external edits.

### Minor: Explain why the persisted-group count can fall.

`crates/grimoire-core/src/accounting.rs:1052` (CodeRabbit comment 4972257835)

Folding can combine three recorded groups into one without changing the word or activity totals. The Edits tab reports `ledger.known.len()` as the persisted-group count (`src/app/productivity/rows.rs:36-44`), so the count falls after a fold. Explain in `assets/help/33-productivity.md` that older groups can be combined and that this does not remove recorded work. As per path instructions, “a change a writer can see or press […] updates the help in assets/help in the same pull request.”

**Suggested change:** @crates/grimoire-core/src/accounting.rs around lines 1051 - 1052:
Update the productivity help in `assets/help/33-productivity.md` to explain that folding can combine older recorded groups, reducing the persisted-group count without removing recorded work or changing word and activity totals. Ensure this writer-visible behavior is documented alongside the related Edits tab guidance.

### Minor: Update the in-app help for the new limits.

`crates/grimoire-core/src/pins.rs:9` (CodeRabbit comment 4972250509)

Writers can now add pins, Scratchpad notes and productivity history beyond the previous limits. The relevant help topics remain unchanged: `assets/help/29-pins.md`, `assets/help/31-scratchpad.md` and `assets/help/33-productivity.md`. Document the 64 MiB bounds and removed count caps there. The changelog and developer docs do not satisfy the in-app help requirement.

As per path instructions, “a change a writer can see or press ... updates the help in assets/help in the same pull request.”

**Suggested change:** @crates/grimoire-core/src/pins.rs at line 9:
Update the in-app help topics assets/help/29-pins.md, assets/help/31-scratchpad.md, and assets/help/33-productivity.md to document the 64 MiB bounds and removed count caps for pins, Scratchpad notes, and productivity history. The MAX_BYTES limit in the pins code identifies the updated limit; make the corresponding help changes in these topics rather than relying on changelog or developer documentation.

### Minor: Use the enlarged settings loader for reload and configuration checks.

`crates/grimoire-core/src/productivity.rs:774` (CodeRabbit comment 4972250512)

Once valid `productivity.json` grows beyond 1 MiB, project startup succeeds, but pressing `r` refuses to reload it. `reload_productivity` still calls the default `Store::load` at src/app/productivity/accounting.rs:356-360. That loader retains the 1 MiB limit and returns before the ledger reload.

`check-config` rejects the same valid file through src/wros_cli.rs:82-86. Use `Settings::load` at both sites so all readers accept the settings this API can save. Existing files remain intact, but the reload and validation workflows fail.

**Suggested change:** @crates/grimoire-core/src/productivity.rs at line 774:
Update reload_productivity in src/app/productivity/accounting.rs and the check-config path in src/wros_cli.rs to use the enlarged Settings::load loader instead of the default Store::load, so reload and validation accept valid productivity.json files that Settings can save.

### Minor: Do not announce a successful reload while the ledger is incomplete.

`src/app/productivity/accounting.rs:196` (CodeRabbit comment 4972257914)

If the archive remains unwritable, pressing `r` can display “Recorded metadata explicitly reloaded/retried” while the ledger warning says it is incomplete. The explicit reload marks the ledger incomplete, but the forced checkpoint discards the retry error and can return `true` (`src/app/productivity/accounting.rs:385-392`, `src/app/productivity/accounting.rs:268-277`). Base the explicit reload message on both the checkpoint result and `ledger.complete`. If the ledger is still incomplete, show its warning. A later successful reload can still clear the warning and show success.

**Suggested change:** @src/app/productivity/accounting.rs at line 196:
Update the explicit reload path in `src/app/productivity/accounting.rs` to base its success message on both the forced checkpoint result and `ledger.complete`; when the ledger remains incomplete, show its warning instead. Preserve the ability for a later successful reload to clear the warning and show success.
