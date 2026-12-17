# WrOS, Neon round 163: Brain publication, projection and rebuild tests

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r163`**:
`git fetch origin neon/sweep-r163 && git checkout -B neon/sweep-r163 origin/neon/sweep-r163`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`), then run
  `python3 -I tools/generate-keyboard-reference.py` and `python3 -I tools/check-wros.py`.
- Do not touch `apps/mobile`, `crates/grimoire-brain/src/storage.rs`, `bounded_store/` or
  `graph/bundle/` (held for a later decision).

**VM tests:** these batches name GitHub VM tests (brain-backup). You can't run them; the coordinator runs them before merging. Keep your changes inside what each batch asks so those tests stay meaningful.

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r163`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- Brain code: `cargo test -j2 -p grimoire-brain --features runtime --lib <test name>` (or `--test <file>`
  for its tests folder). Show each new test failing before its fix.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r163`
  before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on Brain's edges, fields, `graph/markdown.rs` and its renderer, queries and Study. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r163.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r163..HEAD`. No credentials, and never ask for any.

# B10-publication · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — brain-backup.

Files — crates/grimoire-brain/src/graph/markdown/publish.rs, crates/grimoire-brain/tests/graph_markdown_r128.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — One cancellable try-lock loop with bounded backoff. Cancel before commit only. Test contended marker, late cancellation, post-rename sync error and swapped staging. Retain r136 protections.

Existing guards — a_staging_folder_swapped_for_a_link_is_not_written_through, a_failed_promotion_leaves_a_swapped_in_folder_alone, a_cancelled_export_leaves_a_swapped_in_folder_alone

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

**MAJ-B-014 · B storage · Major**

crates/grimoire-brain/src/graph/markdown/publish.rs commit_latest_renameat2:1369 exchanges a racing writer LATEST.txt into export-0002/.wros-latest.tmp-* before verifying it. Stop there using the r136_b replacement fixture. LATEST now points to 0002. A third publication calls cleanup_old_exports:1458 and HeldFolder::remove_from:965 recursively deletes the displaced writer file. A failed exchange-back can also leave LATEST pointing at pages the error handler removes.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · interrupted_exchange_preserves_displaced_writer_file — interrupt just after successful exchange with the r136_b newcomer, then publish again. Require original bytes and inode recoverable. Repeat with rollback EIO, verify LATEST still resolves to intact pages. Keep clean exchange cleanup and dead staging fixtures green.

Change — Keep numbered folders containing any unresolved temporary pointer out of recursive cleanup, including after restart. On failed rollback preserve both potential targets and the displaced file, surface the recovery location and skip unreferenced-folder cleanup. Keep old and new pages readable until the pointer is certain. Do not infer ownership from pointer-shaped bytes. Update r128_leftovers_cleaned_and_numbering_widens_past_9999 to preserve the unresolved pointer folder and separately verify removal of a clean marked orphan. Still assert export-10000 and stale staging cleanup.

**MAJ-B-015 · B storage · Major**

crates/grimoire-brain/src/graph/markdown/publish.rs commit_latest_pointer:1275 checks version_held.is_at before the last rename hook. Move export-0002 aside at that hook. Linux renameat2 uses the open folder descriptor and succeeds even though the public name is gone. Publication returns success with a dangling LATEST and removes good export-0001.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · moved_promoted_directory_keeps_last_good_export — publish 0001, use set_before_latest_rename to rename 0002 away, assert failure, readable old pointer and untouched 0001. Repeat with a replacement folder and with no prior export. Keep the existing destination-move success case green.

Change — Check that the promoted directory still has its held identity at the pointer change and again before discarding the old pointer or cleaning earlier versions. On mismatch restore the prior pointer only when safe, otherwise preserve both and signal recovery. Never clean an uncertain commit.

Run both Linux runtime fixtures first. Include r136_b_latest_replaced_after_validation_is_restored, stop_after_step_5_keeps_new_latest_and_next_export_cleans_old and a_reader_keeps_its_export_until_it_is_done. Coordinate help about recovery with Claude after Neon, without editing Neon files in this batch. No changes to the export layout or reader API.

### B · CR253-032 · Minor · Let Esc cancel an export waiting for the publication lock

crates/grimoire-brain/src/graph/markdown/publish.rs:1063 — lock_publication

Failure case — If another publisher holds the marker lock, the worker blocks in marker.lock() and does not check cancellation until it acquires the lock. WrOS accepts Esc and shows “Cancelling Markdown export…”, but the export stays pending until the other publisher releases the lock. The later cancellation check prevents publication. It does not let the writer finish cancelling while the lock is held. Use a nonblocking lock attempt with a bounded wait between retries. Check cancellation between attempts and continue to propagate lock errors other than contention.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · rc36_cr253_032 — Let Esc cancel an export waiting for the publication lock. Exercise if another publisher holds the marker lock, the worker blocks in marker.lock() and does not check cancellation until it acquires the lock.

Change — Let Esc cancel an export waiting for the publication lock. Use a nonblocking lock attempt with a bounded wait between retries.

### B · CR250-069 · Minor · Report committed output with uncertain durability and retain both generations

crates/grimoire-brain/src/graph/markdown/publish.rs:691 — publish_with_hooks

Failure case — publish_with_hooks syncs the destination with ? after the pointer commit. A sync failure looks like unpublished output.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · rc36_cr250_069 — Report committed output with uncertain durability and retain both generations. Exercise publish_with_hooks syncs the destination with ? after the pointer commit.

Change — Report committed output with uncertain durability and retain both generations. Inject sync failure after pointer rename and assert the new complete export remains visible.

### B · RB253-009 · ? · Let Esc stop an export that is waiting for the publication lock

crates/grimoire-brain/src/graph/markdown/publish.rs:1063 — lock_publication

Failure case — If another export holds the marker lock, this worker blocks in File::lock. Esc sets the cancellation flag, but WrOS stays in “Cancelling Markdown export…” until the lock becomes available and the worker can check the flag. The later check prevents publication, but it does not end the wait. Use cancellation-aware lock acquisition with a bounded retry interval.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · rc36_rb253_009 — Let Esc stop an export that is waiting for the publication lock. Exercise if another export holds the marker lock, this worker blocks in File::lock.

Change — Let Esc stop an export that is waiting for the publication lock. Use cancellation-aware lock acquisition with a bounded retry interval.

### B · RB253-003 · ? · Let Esc cancel an export that is waiting for another writer

crates/grimoire-brain/src/graph/markdown/publish.rs:1063 — lock_publication

Failure case — If another publisher holds the destination's marker lock, marker.lock() blocks the worker. Esc sets the cancel flag, but WrOS stays on “Cancelling Markdown export…” and refuses to start another export until the worker returns. The check after lock acquisition prevents unwanted publication, but it cannot end the wait.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · rc36_rb253_003 — Let Esc cancel an export that is waiting for another writer. Exercise if another publisher holds the destination's marker lock, marker.lock() blocks the worker.

Change — Poll try_lock with bounded backoff and cancellation before acquisition and after success.

### B · CR253-017 · Minor · Make the swap test distinguish a held path from a name

crates/grimoire-brain/src/graph/markdown/publish.rs:1929 — a_staging_folder_swapped_for_a_link_is_not_written_through

Failure case — If staging falls back to the replaced pathname, this test still passes: create_new refuses the existing INDEX.md, the test discards the write error, and promotion independently rejects the symlink. The test never establishes that a write to a new filename stays in the held directory. On Linux, require a successful staged write to a fresh filename and assert that it appears in the moved staging folder, not in the linked folder. Keep the assertion that promotion fails.

First regression — crates/grimoire-brain/src/graph/markdown/publish.rs · rc36_cr253_017 — Make the swap test distinguish a held path from a name. Exercise if staging falls back to the replaced pathname, this test still passes: create_new refuses the existing INDEX.md, the test discards the write error, and promotion independently rejects the symlink.

Change — Stage a fresh sentinel through the held directory and assert exact contents before promotion.

## Boundaries and checks

One cancellable try-lock loop with bounded backoff. Cancel before commit only. Test contended marker, late cancellation, post-rename sync error and swapped staging. Retain r136 protections.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B11-projection · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — brain-backup.

Files — crates/grimoire-brain/src/graph/projection/codec.rs, crates/grimoire-brain/src/graph/projection/rebuild.rs, crates/grimoire-brain/src/graph/projection/rebuild/facts.rs, crates/grimoire-brain/src/graph/projection/rebuild/generations.rs, crates/grimoire-brain/src/graph/projection/rebuild/journal.rs, crates/grimoire-brain/src/graph/projection/reference.rs, crates/grimoire-brain/src/graph/projection/sqlite.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Hold a live reader while a second manager rebuilds, checkpoints and fails. Inject cancellation at ACTIVE. Verify old data remains readable and stale rows never acquire a new revision. Cache invalidation only.

Existing guards — the_final_scan_holds_off_a_first_writer_when_publish_lock_is_missing, apply_staging_delta_mutates_in_place_and_apply_delta_keeps_cow

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · Major · MAJ-B-007 · Protect projects during cache cleanup

GenerationManager::open follows an existing graph-v1/staging directory symlink. If it points at a project manuscript, cleanup_directory unlinks every regular chapter there before reading ACTIVE. The generations sweep also unlinks unrecognized files. Public manager API verified statically, no current interactive call established.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · cleanup_never_follows_project_links — in temporary directories point staging then generations at a mock manuscript. Open must refuse and leave all bytes intact. Cover linked graph-v1, unrelated files in real cache directories, a checked ACTIVE with a parent traversal filename and ordinary crash cleanup.

Change — Reject linked cache subdirectories before cleanup and use directory-relative operations anchored to verified directories. Remove only recognized obsolete generation and staging names under exclusive ownership. Validate ACTIVE filenames against expected generation and backend before joining paths, including retirement. Preserve unknown files, active sidecars and pinned readers. Run restart_mid_rebuild_cleans_staging_and_preserves_prior_generation. Do this before the Minors with CR250-029. Internal cleanup only, no controls changed.

### B · CR250-022 · Minor · Reject continuations from an earlier view even when the frontier is unchanged

crates/grimoire-brain/src/graph/projection/codec.rs:27 — validate_delta_header

Failure case — A caller can read the first child from [A, C], then apply a public delta with from == to that inserts B before A. Both backends accept the delta. A new handle accepts the old cursor and returns C, so the caller skips B without a stale-cursor error. The old pinned handle still reads the original view. Bind continuations to an identity that changes when published facts change. Keep private staging batches usable: crates/grimoire-brain/src/graph/projection/rebuild.rs:754-765 intentionally reuses the staging revision between batches.

First regression — crates/grimoire-brain/src/graph/projection/codec.rs · rc36_cr250_022 — Reject continuations from an earlier view even when the frontier is unchanged. Exercise a caller can read the first child from [A, C], then apply a public delta with from == to that inserts B before A. Exercise SQLite and reference children and connections cursors, preserving valid pinned readers and private same-revision staging batches.

Change — Reject continuations from an earlier view even when the frontier is unchanged. Bind continuations to an identity that changes when published facts change.

### B · CR250-025 · Minor · Honor cancellation before committing ACTIVE

crates/grimoire-brain/src/graph/projection/rebuild.rs:473 — step_inner

Failure case — If cancellation arrives while the backend finalizes the generation, the entry check has already passed. Finalization can run an integrity check and sync the database before activate() writes ACTIVE. The caller gets Completed even though it cancelled before publication. Pass cancellation through to activation and check it immediately before manifest publication. On cancellation, remove the uncommitted artifact and leave the prior generation active.

First regression — crates/grimoire-brain/src/graph/projection/rebuild.rs · rc36_cr250_025 — Honor cancellation before committing ACTIVE. Exercise if cancellation arrives while the backend finalizes the generation, the entry check has already passed.

Change — Honor cancellation before committing ACTIVE. Pass cancellation through to activation and check it immediately before manifest publication.

### B · CR250-023 · Minor · Do not mark a skipped journal update as covered

crates/grimoire-brain/src/graph/projection/rebuild.rs:473 — step_inner

Failure case — When a listed update fails its checksum, import_checked_update() returns Ok(false). The rebuild ignores false. If no later files arrive, the activation report can say Current and include the skipped sequence in journal_tail, even though the projection never imported it. Preserve the previous generation on this failure, or report an explicit incomplete recovery state that identifies the skipped update. Keep successful imports on the normal path.

First regression — crates/grimoire-brain/src/graph/projection/rebuild.rs · rc36_cr250_023 — Do not mark a skipped journal update as covered. Exercise when a listed update fails its checksum, import_checked_update() returns Ok(false). Also checkpoint A then B, damage the active snapshot and remove the intervening update. pin_journal selects A but claims B’s tail. Require contiguous coverage from the selected slot to the advertised tail before publishing Current.

Change — Do not mark a skipped journal update as covered. Preserve the previous generation on this failure, or report an explicit incomplete recovery state that identifies the skipped update.

### B · CR250-026 · Minor · Emit active bindings even when their owner has no members

crates/grimoire-brain/src/graph/projection/rebuild/facts.rs:263 — EmitStage

Failure case — If a writer binds a field to a type before assigning that type to any item, the rebuild drops the binding from the projection. This loop only discovers bindings through item reads. The domain store still has the binding; the journal does not lose it. Enumerate active bindings from the field store independently of items. Use item reads to emit per-item validations.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/facts.rs · rc36_cr250_026 — Emit active bindings even when their owner has no members. Exercise if a writer binds a field to a type before assigning that type to any item, the rebuild drops the binding from the projection.

Change — Emit active bindings even when their owner has no members. Use item reads to emit per-item validations.

### B · CR250-038 · Minor · Clean up files when finalization or the final space check fails

crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:1058 — activate

Failure case — If finalize_staging() fails before its rename, the staging file can remain. If it succeeds but the final space check fails, the finalized file can remain. Taking staged.staged disarms StagedGeneration::drop() before either operation, so retrying on the same manager can leave the old artifacts consuming space. Keep cleanup armed across finalization and the final space check. Track which path owns the artifact and disarm cleanup only once publication has taken ownership.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · rc36_cr250_038 — Clean up files when finalization or the final space check fails. Exercise if finalize_staging() fails before its rename, the staging file can remain.

Change — Clean up files when finalization or the final space check fails. Keep cleanup armed across finalization and the final space check.

### B · CR250-031 · Minor · Do not let an older rebuild replace a fresher active generation

crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:1058 — activate

Failure case — If rebuild A pauses in Activating at tail 10, rebuild B can finish at tail 11 on the same manager. When A resumes, the activation mutex serializes the write but does not stop A from replacing B's manifest. New readers return to tail 10 and no longer see the save at sequence 11. Existing pins on B remain valid. Under the activation lock, reject a candidate older than the active generation and clean up the rejected artifact. A fresh candidate should still replace the active record.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · rc36_cr250_031 — Do not let an older rebuild replace a fresher active generation. Exercise if rebuild A pauses in Activating at tail 10, rebuild B can finish at tail 11 on the same manager.

Change — Compare active revision under the activation lock and discard stale output without invalidating pins.

### B · CR250-027 · Minor · Do not report a reference cache as healthy when its data is not loaded

crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:385 — verify_active_file / open_read

Failure case — After reopening with a fresh ReferenceBackend, the generation marker can pass its checksum while projections is empty. verify_active_file() returns success, so health() reports Healthy. The next open_read() returns CacheCorrupt because it requires the in-memory projection. The restart test reuses its backend and therefore keeps that state. Report that the cache needs a rebuild when the projection is absent. Keep reporting Healthy when the loaded projection matches the manifest.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · rc36_cr250_027 — Do not report a reference cache as healthy when its data is not loaded. Exercise after reopening with a fresh ReferenceBackend, the generation marker can pass its checksum while projections is empty.

Change — Do not report a reference cache as healthy when its data is not loaded. Report that the cache needs a rebuild when the projection is absent.

### B · CR250-028 · Minor · Open pinned SQLite generations without a writer transaction

crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:798 — open / health

Failure case — A pinned read can fail because it cannot acquire a writer lock. After the read-only integrity check, this path calls SqliteProjection::open(), which opens for writing and starts an IMMEDIATE transaction. health() uses the same path. Neither operation needs to initialize an already published generation. Open the pinned snapshot directly from a read-only connection and validate its stamp there. Keep schema initialization on the staging path.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · rc36_cr250_028 — Open pinned SQLite generations without a writer transaction. Exercise a pinned read can fail because it cannot acquire a writer lock.

Change — Open pinned SQLite generations without a writer transaction. Open the pinned snapshot directly from a read-only connection and validate its stamp there.

### B · CR250-029 · Minor · Do not remove another manager's live staging files

crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:798 — open

Failure case — If a caller opens a second manager on the same cache root while the first is staging a rebuild, startup cleanup removes the first manager's staging files. The two managers have separate mutexes. The first rebuild can then fail when finalization tries to reopen or rename its file. Enforce exclusive cache ownership across manager instances, or coordinate staging and cleanup with a lock shared by all instances. Cleanup must still remove abandoned files after a crash.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · rc36_cr250_029 — Do not remove another manager's live staging files. Exercise if a caller opens a second manager on the same cache root while the first is staging a rebuild, startup cleanup removes the first manager's staging files.

Change — Do not remove another manager's live staging files. Enforce exclusive cache ownership across manager instances, or coordinate staging and cleanup with a lock shared by all instances.

### B · CR250-030 · Minor · Retire a superseded generation when its last open attempt fails

crates/grimoire-brain/src/graph/projection/rebuild/generations.rs:934 — open_read

Failure case — If a reader reserves a pin, a rebuild supersedes the generation, and the backend then fails to open it, this branch reduces the reader count to zero without retiring the file. A successful open followed by a drop performs that cleanup. The failed-open path leaves the file until an explicit sweep or reopen. Create the GenerationLease before calling the backend. Move it into PinnedRead on success and let it drop on failure.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/generations.rs · rc36_cr250_030 — Retire a superseded generation when its last open attempt fails. Exercise if a reader reserves a pin, a rebuild supersedes the generation, and the backend then fails to open it, this branch reduces the reader count to zero without retiring the file.

Change — Retire a superseded generation when its last open attempt fails. Create the GenerationLease before calling the backend.

### B · CR250-032 · Minor · Read unpaged Loro edits before the first checkpoint

crates/grimoire-brain/src/graph/projection/rebuild/journal.rs:139 — pin_journal

Failure case — If a caller appends a note to Journal<LoroStore> and rebuilds before the first checkpoint, CURRENT does not identify the engine. This branch assumes LoroPaged. The writer stored the note in brain-edits-v1 , but map discovery scans brain-edit-pages-v1 instead. The resulting projection reports the saved note as Missing. After a checkpoint records Engine::Loro, the same rebuild can find it. Use an explicit engine when no manifest exists, or detect the populated layout after importing the updates. Keep manifest-less paged journals working.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/journal.rs · rc36_cr250_032 — Read unpaged Loro edits before the first checkpoint. Exercise if a caller appends a note to Journal<LoroStore> and rebuilds before the first checkpoint, CURRENT does not identify the engine.

Change — Read unpaged Loro edits before the first checkpoint. Use an explicit engine when no manifest exists, or detect the populated layout after importing the updates.

### B · CR250-033 · Minor · Keep pinned journal updates readable through checkpoint pruning

crates/grimoire-brain/src/graph/projection/rebuild/journal.rs:139 — pin_journal

Failure case — A rebuild can fail on a valid journal while its writer checkpoints. This pin retains update paths after releasing the shared publish lock. Two checkpoints can prune an unread path, and the next loading step returns NotFound instead of finishing the pinned rebuild.

First regression — crates/grimoire-brain/src/graph/projection/rebuild/journal.rs · rc36_cr250_033 — Keep pinned journal updates readable through checkpoint pruning. Exercise a rebuild can fail on a valid journal while its writer checkpoints.

Change — Lease update files before releasing publication exclusion and hold through replay, including cancellation cleanup.

### B · CR255-003 · Minor · Keep rejected Reference staging batches out of later reads

crates/grimoire-brain/src/graph/projection/reference.rs:236 — apply_staging_delta

Failure case — A caller that corrects a rejected batch can finalize a Reference generation that still contains facts from the rejected batch. Keep the staging batch atomic, including when a review fails state-dependent validation. The ordinary rebuilder already discards a failed generation, but callers of the public GenerationBackend can keep and reuse the staging handle.

First regression — crates/grimoire-brain/src/graph/projection/reference.rs · rc36_cr255_003 — Keep rejected Reference staging batches out of later reads. Exercise a caller that corrects a rejected batch can finalize a Reference generation that still contains facts from the rejected batch.

Change — Keep rejected Reference staging batches out of later reads. Keep the staging batch atomic, including when a review fails state-dependent validation.

### B · CR250-040 · Minor · Exclude bindings owned by retired types from field reads

crates/grimoire-brain/src/graph/projection/reference.rs:416 — fields

Failure case — If a delta retires a type but retains its membership and field binding, fields() can still return a field whose only source is that retired type. It can also include the retired binding when an entry or another owner makes the field relevant. Domain resolution excludes retired owners. Filter the owners used for field discovery and binding lookup. Preserve the field if an entry or a live owner still makes it relevant. Apply the same rule to the SQLite read.

First regression — crates/grimoire-brain/src/graph/projection/reference.rs · rc36_cr250_040 — Exclude bindings owned by retired types from field reads. Exercise if a delta retires a type but retains its membership and field binding, fields() can still return a field whose only source is that retired type. Repeat on SqliteRead::fields. Exclude retired graph_types owners from both binding queries while retaining stored entries. Compare both backends after reopen.

Change — Exclude bindings owned by retired types from field reads. Filter the owners used for field discovery and binding lookup.

## Boundaries and checks

Hold a live reader while a second manager rebuilds, checkpoints and fails. Inject cancellation at ACTIVE. Verify old data remains readable and stale rows never acquire a new revision. Cache invalidation only.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B16-rebuild-tests · section B

**Codex Astra low for local logic and repository fixtures.** Ordinary. GitHub VMs — brain-backup.

Files — crates/grimoire-brain/tests/graph_rebuild.rs, crates/grimoire-brain/tests/graph_rebuild_r113.rs, crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Measure actual stage work, preserve independent baseline facts and prove staged files exist before restart. Check cancellation by reopening from disk.

Existing guards — domain_replay_takes_several_steps_and_stops_between_them_when_cancelled, graph_placement_commands_rebuild_into_projection_with_shared_children, bounded_rebuilder_equivalence_across_batch_sizes_reference_and_sqlite

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-060 · Minor · Leave a staging file for the restart to clean up

crates/grimoire-brain/tests/graph_rebuild.rs:302 — restart_mid_rebuild_cleans_staging_and_preserves_prior_generation

Failure case — This test passes its staging assertion even if startup stops removing abandoned staging files. The fixture overwrites G2’s actual staging file, then drop(rebuilder) removes that file before startup. Write the leftover after dropping the rebuilder, and assert that it exists immediately before reopening the manager.

First regression — crates/grimoire-brain/tests/graph_rebuild.rs · rc36_cr250_060 — Leave a staging file for the restart to clean up. Exercise this test passes its staging assertion even if startup stops removing abandoned staging files.

Change — Leave a staging file for the restart to clean up. Write the leftover after dropping the rebuilder, and assert that it exists immediately before reopening the manager.

### B · CR250-061 · Minor · Check that note 2 keeps its original placement after rebuild

crates/grimoire-brain/tests/graph_rebuild.rs:857 — graph_placement_commands_rebuild_into_projection_with_shared_children

Failure case — The test checks only the new placement under note 1. If rebuild stops emitting note 2’s original root placement, all assertions still pass. Assert that Parent::Root contains PlacementId::Legacy(node(2)) as well as checking the new placement under note 1.

First regression — crates/grimoire-brain/tests/graph_rebuild.rs · rc36_cr250_061 — Check that note 2 keeps its original placement after rebuild. Exercise the test checks only the new placement under note 1.

Change — Check that note 2 keeps its original placement after rebuild. Assert that Parent::Root contains PlacementId::Legacy(node(2)) as well as checking the new placement under note 1.

### B · CR255-004 · Minor · Measure work inside domain replay, not just calls in ReplayingDomains

crates/grimoire-brain/tests/graph_rebuild_r113.rs:352 — domain_replay_takes_several_steps_and_stops_between_them_when_cancelled

Failure case — A large library could still block during item replay without failing this test. History construction also reports ReplayingDomains, so its calls contribute to large_steps > small_steps. The unit limits at Lines 368, 391, and 409 would still pass if item replay built its entire worklist on the first call and then drained it one unit at a time. The cancellation check runs between calls and would also pass. Keep the phase-transition and cancellation checks. Add a domain-specific check that counts actual item visits during one batch-1 call, including worklist construction, and verifies that work remains for the next call.

First regression — crates/grimoire-brain/tests/graph_rebuild_r113.rs · rc36_cr255_004 — Measure work inside domain replay, not just calls in ReplayingDomains. Exercise a large library could still block during item replay without failing this test.

Change — Measure work inside domain replay, not just calls in ReplayingDomains. Keep the phase-transition and cancellation checks.

### B · CR255-005 · Minor · Check preserved fixture data independently of batch parity

crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs:1144 — bounded_rebuilder_equivalence_across_batch_sizes_reference_and_sqlite

Failure case — A rebuild could lose the fixture's edition at every batch size and still pass. Both baselines use BoundedRebuilder. If the staging handoff drops FactChange::Edition, the edition assertion compares None with None, and the emitter unit test does not exercise that handoff. Keep the parity checks and add a fixture-derived assertion for the expected edition. Check the other claimed outcomes explicitly. For pending history, assert that the journal exposes the intended IDs in History::legacy_pending and History::graph_pending before rebuilding. The imports at Lines 963 and 1040 withhold an earlier Loro update, so they exercise Loro's pending queue, not those history branches. Keep that transport case separate. For run_query and preview_schema, assert NotBuiltYet if that is the expected contract. Neither backend can verify saved-query results through these methods.

First regression — crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs · rc36_cr255_005 — Check preserved fixture data independently of batch parity. Exercise a rebuild could lose the fixture's edition at every batch size and still pass.

Change — Check preserved fixture data independently of batch parity. Keep the parity checks and add a fixture-derived assertion for the expected edition.

### B · CR255-006 · Minor · Check what cancellation leaves on disk and what readers can still open

crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs:1209 — check_cancel_at_every_step / walk

Failure case — The cancellation test can pass after a rebuild leaves an empty directory in the journal or in generations/. The snapshot records only files. It also skips directory and entry errors, so it can mistake an incomplete scan for an unchanged tree. Record directory entries and propagate traversal errors, including errors from the staging scan. Keep the ACTIVE check. Compare the full active record and read a known item through both pinned_prior and a newly opened reader after cancellation. The generation ID check alone only proves that the pinned handle still stores the same ID.

First regression — crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs · rc36_cr255_006 — Check what cancellation leaves on disk and what readers can still open. Exercise the cancellation test can pass after a rebuild leaves an empty directory in the journal or in generations/.

Change — Check what cancellation leaves on disk and what readers can still open. Record directory entries and propagate traversal errors, including errors from the staging scan.

### B · CR255-007 · Minor · Measure work per step as well as step-count ratios

crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs:1375 — count_phase_steps

Failure case — The scaling assertions can pass while a large library still blocks in one rebuild step. For replay, the counter includes history construction. An item replay that eagerly builds its full worklist and then drains it by batch can preserve the measured ratios. For staging, collecting every fact before returning the first batch can also preserve all the measured ratios and reported units. Keep the ratios as throughput checks. Add deterministic work counters for a library-sized replay stage and for fact production. Check that an individual step respects the configured budget and leaves remaining work for the next call.

First regression — crates/grimoire-brain/tests/graph_rebuild_r124_e2e.rs · rc36_cr255_007 — Measure work per step as well as step-count ratios. Exercise the scaling assertions can pass while a large library still blocks in one rebuild step.

Change — Measure work per step as well as step-count ratios. Keep the ratios as throughput checks.

## Boundaries and checks

Measure actual stage work, preserve independent baseline facts and prove staged files exist before restart. Check cancellation by reopening from disk.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — test or comment changes only. No writer-facing change expected. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

