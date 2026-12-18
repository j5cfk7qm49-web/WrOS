# Duet: CodeRabbit's fourth review of PR 264, the ledger (fold round 3)

Your fold2 fixes (neon/fix-264-fold2) are in PR 264 at 2fb5f8f8 and passed our full local check. CodeRabbit's re-review found 8 ledger findings (one Major, caused by the architecture-3 fix: a fold failure now blocks a measured sprint), 2 architecture findings and a help item, and kept one round-2 thread open. Fix them on a new branch `neon/fix-264-fold3` cut from `origin/neon/sweep-rc36-rest`: new commits, no force-push, no merge, no CodeRabbit tags, no PR comments. One commit per fix (`Fix CR264-<comment id>: <what>`, `Fix CR264-arch1: …`, `Fix CR264-body-rollback: …`), a test that fails without it, help in the same commit (casual, warm, plain, short sentences, no em dashes, menu paths with `›`). Stop and report any saved-format change.

Stay in `crates/grimoire-core/src/accounting.rs`, `src/app/productivity/` (and its sprint code if 4976658617 needs it), `src/ui_tests.rs`, `assets/help/33-productivity.md` and `CHANGELOG.md`. Neon is fixing the other findings in parallel; don't touch `readable.rs`, `library_projection.rs`, `merge.rs`, `project.rs`, `timeline/bundles.rs` or `src/app.rs`. Claude already fixed 4972265708 (sync.rs).

Notes from Claude's review: 4976658532 and architecture finding 1 are the same hole: flush's recovery must go through the checked store's path rules (reject a linked day directory, as project-open maintenance does) before any rollback or cleanup. For architecture finding 2 and the open thread 4972265676, an honest answer is fine if a real lock off Unix isn't practical: WrOS only ships on Linux, so the non-Unix build may refuse folding (and say history may be incomplete during maintenance) rather than pretend to lock. 4976658599 and 4976658608 together mean every flush-time recovery outcome must reach the checkpoint: failure marks history incomplete, success triggers a reload. For 4976658617, keep the last complete baseline and defer the sprint's advance while history is temporarily incomplete; only lost measurements end it.

## Architecture findings (CodeRabbit, whole-PR)

**Added after CodeRabbit's fifth review (15:37):** rc36 takes ownership of replacing old ledger parts, but an already-running base writer does not participate in the new lock. If it successfully appends pending edits for a date after rc36 reads the part for folding but before rc36 archives it, the archive can contain the acknowledged edit while the active replacement does not. The old writer's guarded update succeeds against the still-live part; the fold checks that the file is regular before moving it, not that its contents still match the plan. Once the marker is removed, neither the normal active scan nor a routine retry reconciles the archived edit into the active history. The base had no fold to create this split. This requires overlapping versions and a write to the selected date, not a downgrade after all writers have stopped.

Claude's note: before archiving each original, check it still matches what the plan read (size plus content hash, or inode and mtime), and abandon the fold for that day if it changed, so an rc35 writer's edit is never archived out of the active history.

· The checkpoint gained authority to recover a pending date before opening…

The checkpoint gained authority to recover a pending date before opening its checked metadata store, but it does not inherit the store's path checks. When measured edits are pending for a date whose directory is a project-controlled link, the checkpoint can enter recovery through that link. Recovery's rollback and unpublished-marker cleanup can then remove matching files in the linked directory under the invoking user's permissions. Checks on the marker and files themselves do not validate their parent. This requires neither a concurrent path swap nor a redirected archive. Ordinary project-open maintenance rejects linked date directories, check-config does not mutate, and the base checkpoint used the checked store without this recovery step. A later refusal to save the pending edits does not undo cleanup that already ran.

   · WrOS gives maintenance exclusive ownership of a ledger transition in its…

WrOS gives maintenance exclusive ownership of a ledger transition in its documented contract, but the non-Unix implementation grants both shared and exclusive requests without locking. With a fold and check-config running concurrently against the same project, the audit can enumerate a day after the originals have moved but before replacements are published, then find no marker because maintenance finished in the meantime. It can report a short history as complete. The read-only audit cannot repair that result, although a fresh audit after maintenance stops can see the completed ledger. The base had no such fold transition. Avoiding concurrent access off Unix is an operator constraint, not a condition WrOS currently enforces.

### Architecture context on the flush-recovery path

Recovery now runs inside the save step as well as after it. If same-day recovery fails during flush, the checkpoint warns that the pending groups were not saved and correctly skips milestone evaluation, but returns before invalidating or refreshing the earlier complete snapshot. Edits can still hold cached totals marked complete until a refresh or explicit reload. The fix for maintenance errors after a successful save does not cover this path. A failed recovery must leave the queued groups intact without leaving the previous completeness assertion in force.

## Still open: 4972265676 (round 2)

CodeRabbit's reply to the earlier fix:

`@j5cfk7qm49-web` A second loader can still interfere with a live fold on non-Unix platforms where opening the ledger directory succeeds.

At Line 1254, `DirLock::acquire` opens the directory but does not lock it. The missing-replacement check prevents the fold from reporting success, but it does not serialize recovery.

Please add non-Unix locking and a regression test. I am not marking the finding as addressed.

---

## Help item from the review body: warn about totals after rollback during a fold

`assets/help/33-productivity.md`, line 55

assets/help/33-productivity.md, lines 55 · Functional Correctness · Minor · Low value
If a fold stops after moving originals, rc35 can show smaller totals because it does not recover the fold marker. Returning to rc36 lets it finish recovery. Add this exception beside the statement that totals stay the same; the changelog already describes it.
As per path instructions, “a change a writer can see or press … updates the help.”

## Inline findings

### 4976658617

`src/app/productivity/accounting.rs:201`

** Major** · **Functional Correctness** · **Quick win**

**Keep a temporary fold failure from disabling a measured sprint.**

A writer can lose the ability to finish a word-count sprint even after the next checkpoint restores history. A blocked archive path is enough. No edit groups need to be lost.

Defer measured sprint advancement while history is temporarily unavailable because of maintenance. Keep the last valid baseline for the next complete reading. Continue to mark the sprint incomplete when measurements are actually lost.

### 4976658532

`crates/grimoire-core/src/accounting.rs:509`

** Minor** · **Security & Privacy** · ** Detected with Advanced Tier** · **Quick win**

**Path Traversal**

**Reachability:** External  
**Exploitability:** Moderate  
**CWE:** [CWE-59](https://cwe.mitre.org/data/definitions/59.html)

**Reject linked day directories before recovering a fold from `flush`.**

Saving edits can remove fold files outside the project. If a project day is replaced by a directory link after the writer queues edits, `flush` can follow the link to a writable ledger directory. It checks the ledger root but not the day (`crates/grimoire-core/src/accounting.rs:491-509`). If all originals are present, recovery removes the staged files and `fold.pending` through that link without calling `statefile::checked` (`crates/grimoire-core/src/accounting.rs:1008-1017`). Canonical marker filenames do not constrain the parent directory.

Require a real day directory under the checked ledger root before recovery. If the day is linked, leave its files untouched and retain the queued edits. Keep recovery available for real day directories.

### 4976658542

`crates/grimoire-core/src/accounting.rs:512`

** Minor** · **Data Integrity & Integration** · **Quick win**

**Keep the external-edit check when recovery leaves the writer's part in place.**

A checkpoint can report success even though another process changed the writer's active part.

Keep writers whose parts were not archived. Rotate a writer only after confirming that recovery archived that specific part unchanged, as `writer_retired` does for a fold by another process.

### 4976658599

`src/app/productivity/accounting.rs:199`

** Minor** · **Functional Correctness** · **Quick win**

**Mark history incomplete when recovery fails inside `flush`.**

If a fold has moved an original and a staged replacement is missing, saving on that day attempts recovery inside `flush`. The error retains the pending edits, but the checkpoint returns before updating `ledger.complete` or refreshing the snapshot. The writer can still see the old totals as complete, including after retrying while the replacement is missing. (`crates/grimoire-core/src/accounting.rs:506-510`, `crates/grimoire-core/src/accounting.rs:1022-1031`, `src/app/productivity/accounting.rs:185-204`)

Propagate the recovery failure as an incomplete-history result on the flush error path. Refresh the displayed status and still return `false` for the unsaved groups. A later successful recovery and reread can then restore completeness.

### 4976658608

`src/app/productivity/accounting.rs:197`

** Minor** · **Data Integrity & Integration** · **Quick win**

**Signal reload when `flush` finishes an interrupted fold.**

When `flush` recovers an interrupted fold on a day with pending groups, it removes the fold marker and returns no change signal. The checkpoint then runs `fold_if_needed`, which finds no marker and no new fold work, so it returns `Ok(false)`. The checkpoint skips `reload()` while `ledger.complete` stays `true`. The snapshot is built from the old `known` cache plus this window's pending group, so another window's saved group on that day is missing from a snapshot marked complete.

Trigger: window A has a pending group dated D. An earlier fold on D stopped after moving an original, leaving `fold.pending`. Window B saved a group on D after A loaded its ledger. The fold that B's group entered was interrupted before its marker was cleared.

Recovery in `flush` is the gap. The same fold run by `fold_if_needed` would return `true` and trigger a reload (crates/grimoire-core/src/accounting.rs:741-809). Ordinary cross-window staleness without any fold is the existing design and is not the defect here. Fix: make `flush` report whether it recovered a fold, and reload when it did, in addition to the existing `fold_if_needed` changed check.

Check: confirm the required outcome with a test that starts two ledger handles on one day, interrupts a fold after an original moves, saves a group through the second handle, then calls `flush` and `checkpoint_productivity` on the first. Passing means B's group appears in `known`; failing means it does not.

### 4976658551

`crates/grimoire-core/src/accounting.rs:3234`

** Minor** · **Stability & Availability** · **Quick win**

**Synchronize the interrupted-writer test with the lock attempt.**

This test can fail on a slow runner even when `flush` works. If the worker releases the lock before the test thread reaches `flush`, the writer correctly recovers the fold and saves the group. The assertion at Line 3244 still requires an error.

Use a synchronization point to keep the lock held until the writer's nonblocking maintenance attempt has run. Release it before the writer's shared-lock wait completes. Keep the second flush as the check that recovery and save succeed.

### 4976658547

`crates/grimoire-core/src/accounting.rs:935`

** Minor** · **Performance & Scalability** · **Heavy lift**

**Reuse operation-ID checks across fold batches.**

Opening or checkpointing a project can reread most of the ledger for each day it folds. For example, 512 past days with two parts per day from the same two sessions meet the automatic threshold. Each day's batch checks every other day and parses parts that match either session prefix. The 64 MiB limit resets for each batch, so it does not bound the total work while maintenance holds the exclusive lock.

Build a bounded operation-ID index once per maintenance pass and update it as folds commit. Keep the duplicate check against parts outside each batch.

### 4976658504

`assets/help/33-productivity.md:55`

** Minor** · **Functional Correctness** · **Quick win**

**Give the complete audit command.**

A writer cannot run `wros check-config` as shown. The executable is `grimoire`, and the audit requires a project path. Show `grimoire wros check-config PROJECT` instead.
