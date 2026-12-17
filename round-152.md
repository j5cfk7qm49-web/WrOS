# WrOS, Neon round 152: editor and history queue

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r152`**:
`git fetch origin neon/sweep-r152 && git checkout -B neon/sweep-r152 origin/neon/sweep-r152`.
Stay inside the batches' file lists (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r152`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r152.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r152..HEAD`. No credentials, and never ask for any.



**This is a queue.** Read `queue.md` on this branch first (https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the batches below in order and take as many findings as you can this run; package when you're done or near your limit. Some findings may already be fixed: check first, and if so name the commit and test and change nothing.

**Building:** batches in `grimoire-core` or `grimoire-brain`: run that crate's tests (`cargo test -j2 -p <crate>`) and show each new test failing first. Batches in the app: don't link the `grimoire-tui` test binary; type-check with clippy and say what each new test should print when it fails on the old code. The coordinator runs those tests and the GitHub VM tests named in each batch.

## Batch C01-editor · section C

**Codex Astra medium for coupled document and undo state.** Ordinary. GitHub VMs — book-timeline.

Files — src/app.rs, crates/grimoire-core/src/editor.rs, crates/grimoire-core/src/search.rs, src/app/overlays/find.rs, assets/help/07-find-and-replace.md

MAJ-C-015 to 017 and RISK-C-007 · Check stale selection, changed same-path text, second pane, equal counts at different positions and Unicode. Keep a_book_search_replaces_one_match_and_keeps_its_place, wros_secondary_book_wide_replace_and_undo_update_inactive_buffers_too and drift_finds_a_misspelt_name_and_where_it_is green. Update Find & replace (07) for stale results and reconfirmation in the same change. No new keys, menu or command. Keep search options and metrics policy unchanged. No changes to Neon files. All five files are shared upstream.

Also present upstream — src/app.rs, crates/grimoire-core/src/editor.rs. Minimal fixes only in shared files.

MAJ-C-013 · Local replay_settled and take_step checks only. Preserve settling_takes_the_copy_and_ctrl_z_puts_both_back, Keep Both ordering and existing failure messages. No new command or help wording needed for restoring the existing failed-undo guarantee. Test late failure and stale text. Include book-timeline VM.

MAJ-C-014 · Keep restore metadata tied to the exact step across undo, redo, history swaps, external updates and redo invalidation. Preserve before_restore_is_recorded_before_the_restored_text and undo_takes_back_a_word_at_a_time. History & recovery (11) already promises undo. No new controls or changed contract. Exclude undo budget policy.

Review together — Clone identical text then diverge both editors with the same number of edits. Check cache identity and stable unchanged reads. Keep undo history semantics.

Existing guards — independent_editors_keep_independent_operation_queues, words_are_stepped_over_and_deleted_whole, typing_after_word_deletion_has_its_own_undo_step

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · CR214-034 · Minor · Give cloned editors distinct revision identities

crates/grimoire-core/src/editor.rs:129 — revision_stamp

Failure case — An editor and its clone copy the same instance and revision. If each receives one different edit, revision_stamp() returns the same value for different text. A consumer that uses the stamp to detect stale results can accept the wrong result. Assign a new instance identity to the clone.

First regression — src/app.rs, crates/grimoire-core/src/editor.rs · rc36_cr214_034 — Give cloned editors distinct revision identities. Exercise an editor and its clone copy the same instance and revision.

Change — Implement Clone with a fresh instance identity while retaining history and text.

### C · MAJ-C-013 · Major

src/app.rs:3311 replay_settled writes the old scene before reversing moves. Take a copy, empty Trash, then undo in the outline. Permanent deletion adds no step. The old scene replaces the chosen version before apply_moves fails on the missing copy and take_step discards the step. Upstream shares this order.

First regression — src/app.rs · failed_settlement_undo_preserves_taken_text — take a distinct copy, permanently remove its Trash entry, undo and assert the chosen bytes remain on disk and in memory. Also cover occupied return path and redo after a scene edit.

Change — Preflight all move sources, targets and expected text before either direction mutates. Propagate read errors even for expected empty text. Preserve a recoverable copy of displaced bytes and roll back completed operations on late failure without clobbering newer changes.

### C · MAJ-C-014 · Major

src/app.rs:4532 restore_version replaces Node.front separately from the body. Restore a headerless version over a scene with a YAML synopsis, undo and save. Editor::Snap only carries lines and cursor data for the text, so the synopsis disappears despite undo. Shared upstream.

First regression — src/app.rs · restore_undo_round_trips_front_matter — save after restore, undo and redo, reopening the file each time to compare both fields. Repeat with identical bodies, pane switches and an intervening ordinary edit.

Change — Attach an optional before/after front matter pair to the restore undo step. Apply it with the body in App::undo and redo and mark even metadata-only changes dirty. Preserve ordinary edits and history stashing.

### C · MAJ-C-015 · Major

src/app.rs:3034 replace_current checks the selection in isolation. Select ann inside planned, open Ctrl-F, Tab, type X and hit Enter. Whole words reports no match but the selection becomes X, saving plXed. Shared upstream.

First regression — src/app.rs · current_replace_respects_selection_boundaries — exercise the exact keys and assert planned survives. Allow the same edit with whole words off.

Change — Require the current single-line selection to equal a hit in the full line under current options. Otherwise just find the next match.

### C · MAJ-C-016 · Major

src/app.rs:3182 go_to_hit selects cached offsets even when open_scene fails or loads new bytes. With A open and a hit at the start of B, delete B, allow one missing disk check, then Enter. The second miss returns Gone. The selection lands on A and typing overwrites unrelated prose. Shared upstream.

First regression — src/app.rs · failed_hit_open_never_selects_other_prose — simulate both misses, assert no selection or success notice on A. Repeat with changed B and a valid secondary-pane hit.

Change — Check the opened node and live hit before changing focus or selection. Keep opening errors and decline stale matches, including when the source changed at the same path.

### C · MAJ-C-017 · Major

src/app/overlays/find.rs:70 on_find_book_key confirms cached hits but src/app.rs:3215 replace_in_book recomputes matches across current nodes. Leave a one-match confirmation open while sync_tick adopts another match in an existing second scene. Press y and both are rewritten. Shared upstream.

First regression — src/app.rs · replace_requires_current_hit_set — adopt a second match during confirmation, assert neither file changes until reconfirmed. Also swap a single hit during a dirty timeline save and verify unrelated words survive.

Change — Retain the reviewed hits through any pending save and revalidate paths, line content, ranges and options immediately before mutating. On drift refresh and require a new confirmation. Revalidate replace_hit after commit_saves_inner too, since a parked conflict can swap the body after its first check.

### C · RISK-C-007 · Major

crates/grimoire-core/src/search.rs:walk and drift copy a full paragraph per Hit. Search a single imported 256 KiB paragraph containing 16,384 standalone occurrences of a. The hit strings alone take 4 GiB before draw_find_book converts the line to chars for every match. Project search can exhaust RAM. Shared upstream.

First regression — crates/grimoire-core/src/search.rs · dense_hits_share_line — on a scaled Unicode paragraph assert one shared allocation, exact first and last ranges and unchanged count. Exercise drift too. In src/app/overlays/find.rs assert bounded snippet builds at the last page.

Change — Share immutable line storage per matched paragraph in both producers and render only visible snippets. Count grouped hits once. Keep full positions for navigation, replacement and name corrections.

## Boundaries and checks

Clone identical text then diverge both editors with the same number of edits. Check cache identity and stable unchanged reads. Keep undo history semantics.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Your projects (26) and Writing (03). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

### MAJ-C-023 · src/app.rs:3288–3294 replace_book_sources marks dirty and commits in one action. On a clean project with verified backups, replace across the project and pause. The only AutoBackup::observe call (backup.rs:1113) sees clean before and after. saves remains zero and even an hour later there is no automatic backup of the replacement. WrOS scheduling in shared app.rs.

First regression — src/app.rs · project_replace_arms_backup_between_ticks — clean fixture, one replace_in_book, no intermediate tick, observe clean and require due after AUTO_PAUSE but not earlier. No helper or network.

In commit_saves_inner alongside sync.saved, feed successful nonempty saves to the existing AutoBackup observer as activity with a dirty edge, letting the next clean tick finish it. Preserve failure, pending edits, retry and hourly gates. Check saves during a running backup and no-op replace. Keep at_most_once_an_hour_and_saves_made_during_a_run_are_not_lost green. Mention automatic backup after replacement in 07 in the same commit, consistent with topic 20. No key or menu change.


## Additional Major cases · same checks and VM

Additional file — assets/help/03-writing.md. Explain a cancelled restore or replacement in Writing, and update topic 07 for replacement failure. Topic 11 already promises a prior copy. Check both panes, unchanged snapshots, permission errors, partial preflight and timeline offline. Preserve before_restore_is_recorded_before_the_restored_text and existing whole-project undo tests. Do not change automatic save policy.

MAJ-C-027 · src/app.rs:4529 restore_version and :3285 replace_book_sources ignore pre-change snapshot errors. With timeline unavailable and a regular file blocking .grimoire/history, restore or replace an unsaved edit, save and reopen. Neither history nor undo retains the edit. Upstream also ignores these results. Require a successful snapshot or identical existing copy before replacing prose. Preflight every affected scene before changing any. Report failure without overwriting the message with a success count. Keep routine saves available. First regression — src/app.rs · destructive_edit_needs_history — block history for the second of two targets. Verify restore and whole-project replace retain all bodies, headers and undo state, then remove the obstruction and retry.

## Batch C08-conflicts · section C

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — book-timeline.

Files — assets/help/20-sync-and-conflicts.md, crates/grimoire-core/src/sync.rs, crates/grimoire-core/src/merge.rs, src/app/overlays/conflicts.rs, src/ui_tests.rs

MAJ-C-012 · Keep settling_takes_the_copy_and_ctrl_z_puts_both_back and secondary pane closure green. Cover failed Trash move after save, stale input, automatic retry, and practice. Update topic 20 for retained originals and failures. Only local edits in shared files, no Drive protocol changes.

Also present upstream — assets/help/20-sync-and-conflicts.md, crates/grimoire-core/src/sync.rs. Minimal fixes only in shared files.

Review together — Keep same-minute names readable by copy_of. Avoid publishing partial bytes or replacing a racing writer even where hard links fail. Test the same invariant for deleted originals.

Existing guards — two_clashes_in_one_minute_park_two_copies, the_losing_version_is_kept_beside_the_scene

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · MAJ-C-002 · Major · Publish a fully written private sibling with an atomic no-clobber operation and retry only collisions

crates/grimoire-core/src/sync.rs:158 — park / write_conflict_copy

Failure case — Two callers parking different drafts of one scene in the same minute can both pass copy.exists before either write. write_atomic replaces the first name, both callers report success and one draft disappears. Upstream shares park.

First regression — crates/grimoire-core/src/sync.rs · rc36_maj_c_002 — Two callers parking different drafts of one scene in the same minute can both pass copy.exists before either write. write_atomic replaces the first name, both callers report success and one draft disappears. Upstream shares park. Verify the following outcome. Publish a fully written private sibling with an atomic no-clobber operation and retry only collisions. Synchronize two callers after choosing one name and require both contents under distinct names in the scene folder and in Trash.

Change — Publish a fully written private sibling with an atomic no-clobber operation and retry only collisions. Synchronize two callers after choosing one name and require both contents under distinct names in the scene folder and in Trash.

### C · MAJ-C-012 · Major

src/app/overlays/conflicts.rs:228 finish_merge writes merged prose directly over the parked Drive copy before settlement. A full disk after truncation destroys its bytes despite the failure message. Even success trashes the merged text, so choosing Yours then undoing cannot recover the rejected Drive paragraph. Shared file, WrOS-only merge path.

First regression — src/ui_tests.rs · merge_preserves_both_inputs_through_undo — use distinct local and Drive paragraphs, choose Yours and undo. Require both exact originals. Inject failed publication and changed copy, check originals, pending state and message. Include automatic merge.

Change — Never use the conflict copy as scratch. Validate both versions against the merge inputs, snapshot the original and use guarded atomic save on the scene. Move the unchanged copy to Trash and record both the move and actual scene before/after in one Settled step. Handle partial failure explicitly and clear pending only on confirmed success.

## Boundaries and checks

Keep same-minute names readable by copy_of. Avoid publishing partial bytes or replacing a racing writer even where hard links fail. Test the same invariant for deleted originals.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Sync and conflicts (20) and WrOS (28). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/20-sync-and-conflicts.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

### MAJ-C-029 · WrOS merge.rs paragraphs drops all separators and assemble recreates a single blank line. Base poem has stanzas A and B separated by one blank line. Edit A locally and insert a deliberate extra blank line before B on Drive. three_way sees Drive as unchanged, backup.rs merge_pending finds zero clashes and finish_merge silently discards the spacing edit. The same happens to blank lines inside fenced text.

First regression — crates/grimoire-core/src/merge.rs · merge_keeps_stanza_spacing — merge the two edits and assert both the local text and extra blank line survive, or require an explicit clash with the Drive spacing intact. Repeat with a fenced example.

Keep separators with the blocks used by three_way and reassemble without synthesizing replacement spacing. Where edits cannot be aligned losslessly, ask for a choice preserving both raw alternatives. Exercise the automatic and manual paths, blank-only input, CRLF, EOF, YAML and Both. Keep edits_to_different_paragraphs_combine_without_asking green. Update topic 20 in the same change. No new controls or stored formats.

## Batch C09-clock · section C

**Codex Astra medium for recovery and concurrent publication.** Ordinary. GitHub VMs — book-timeline.

Files — assets/help/11-history-and-recovery.md, crates/grimoire-core/src/history.rs

Also present upstream — assets/help/11-history-and-recovery.md, crates/grimoire-core/src/history.rs. Minimal fixes only in shared files.

Review together — Use injected local time, paired same-second versions and a future file. Keep history browse order and existing format. Do not silently prune.

Existing guards — copies_are_spaced_out_and_never_repeat_themselves, two_copies_in_the_same_second_both_survive

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · RISK-C-003 · Major · For spacing select the latest readable snapshot no later than now, retaining future versions for browsing

crates/grimoire-core/src/history.rs:123 — snapshot_at / newest

Failure case — Set the laptop clock one year ahead, take a snapshot, correct the clock and edit the same scene. Negative age becomes zero via unwrap_or_default so spaced fallback history is skipped until the future date plus GAP. Upstream shares this check.

First regression — crates/grimoire-core/src/history.rs · rc36_risk_c_003 — Set the laptop clock one year ahead, take a snapshot, correct the clock and edit the same scene. Negative age becomes zero via unwrap_or_default so spaced fallback history is skipped until the future date plus GAP. Upstream shares this check. Verify the following outcome. For spacing select the latest readable snapshot no later than now, retaining future versions for browsing. Test a year rollback, first changed save, suppression at 30 seconds and acceptance after six minutes. Do not change filenames.

Change — For spacing select the latest readable snapshot no later than now, retaining future versions for browsing. Test a year rollback, first changed save, suppression at 30 seconds and acceptance after six minutes. Do not change filenames.

## Boundaries and checks

Use injected local time, paired same-second versions and a future file. Keep history browse order and existing format. Do not silently prune.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Your projects (26) and Writing (03). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/11-history-and-recovery.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.


## Additional Major cases · same checks and VM

Additional file — crates/grimoire-core/src/recovery.rs. Codex Astra medium for concurrent publication and recovery safety. Shared upstream, narrow edits only. Update topic 11 about unavailable recovery paths. Keep clearing_removes_the_copy, words_whose_scene_is_gone_are_offered_and_kept_in_the_trash and double_digit_snapshots_in_one_second_are_newest_first green. Check directory swaps, full disk, no-clobber failures and preexisting links. Never delete an unknown file. Do not change recovery formats or deferred draft policy.

MAJ-C-025 · recovery.rs:pending follows directory links via collect. Link recovery/manuscript to the real manuscript. For a canonical Markdown scene matching node.file_text(), opening the project executes remove_file through the link and deletes the live scene. Upstream too. Reject links and non-regular entries, including linked recovery roots and ancestors below the project, before enumeration, keep, clear and orphan cleanup. Never follow a replaced directory for removal. Preserve ambiguous files. First regression — crates/grimoire-core/src/recovery.rs · linked_recovery_never_deletes_manuscript — create the directory link in a Unix temp book and check pending, keep and clear leave live bytes untouched. Repeat with a linked recovery root and a loop.

MAJ-C-026 · history.rs:snapshot_at checks file.exists then replaces via write_atomic. Two forced snapshots in one second can both select the bare timestamp before either publishes. Both return true but only one pre-restore draft survives. Upstream too. Publish the complete synced sibling without replacement and retry only name collisions using the existing suffix. Preserve errors where safe publication is unavailable. First regression — crates/grimoire-core/src/history.rs · simultaneous_snapshots_survive — synchronize two forced writes at the first candidate with a fixed clock. Require two readable texts and no leaked staging files. Repeat with an existing suffix.


### MAJ-C-031 · Major

MAJ-C-031 · draw_history compares bodies only and says identical to the scene as it is now. Change only a YAML synopsis or compile flag and select the earlier version. Enter calls restore_version and replaces the entire header, silently reverting the synopsis or export selection. Shared upstream. Distinct from undo in MAJ-C-014. First regression — src/app/overlays/versions.rs · history_warns_on_metadata_only_restore — render equal bodies with different synopsis or missing header at 80x24. Require warning instead of identical, then test equal headers and body-plus-header changes. Change — Compare parsed front matter against the live node too. Show a persistent warning whenever restore would change details, even if the body matches. Preserve source-list preview handling.

Cover plain and timeline versions, missing scenes and long labels. Keep a_version_says_how_its_length_compares_with_now green. Explain full-scene restore in topic 11. No key changes or restore-policy edits. Leave undo to C01.

## Batch C00-copies · section C

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — import-book.

Files — assets/help/26-your-projects.md, crates/grimoire-core/src/shelf.rs

Also present upstream — crates/grimoire-core/src/shelf.rs. Minimal fixes only in shared files.

Review together — Use the same budget as open_copy. Check partial directory enumeration, temporary cleanup, same-name copy preservation and round trips with empty manuscript. Do not change ZIP format.

Existing guards — open_copy_refuses_two_entries_for_one_file, zip_copy_of_project_toml_project_opens_as_project, open_copy_never_replaces_existing_folder

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · MAJ-C-001 · Major · Propagate entry and regular-file metadata errors

crates/grimoire-core/src/shelf.rs:99 — entries_of / save_copy

Failure case — entries_of::walk flattens read_dir errors. A scene, EIO, another scene yields a shortened list that passes the ZIP count check. Upstream shares flatten.

First regression — crates/grimoire-core/src/shelf.rs · rc36_maj_c_001 — entries_of::walk flattens read_dir errors. A scene, EIO, another scene yields a shortened list that passes the ZIP count check. Upstream shares flatten. Verify the following outcome. Propagate entry and regular-file metadata errors. Inject a middle iterator error and require no named ZIP. Retain intentional skips and link policy.

Change — Propagate entry and regular-file metadata errors. Inject a middle iterator error and require no named ZIP. Retain intentional skips and link policy.

### C · RISK-C-001 · Major · Checked-sum actual unpacked ZIP sizes before publication against MOST

crates/grimoire-core/src/shelf.rs:177 — save_copy / open_copy

Failure case — save_copy checks entry count while open_copy rejects totals above MOST. At 4 GiB plus one byte across included assets a published copy becomes unreadable. Upstream shares this mismatch.

First regression — crates/grimoire-core/src/shelf.rs · rc36_risk_c_001 — save_copy checks entry count while open_copy rejects totals above MOST. At 4 GiB plus one byte across included assets a published copy becomes unreadable. Upstream shares this mismatch. Verify the following outcome. Checked-sum actual unpacked ZIP sizes before publication against MOST. Use a small injected budget and test equal and plus one across two files. Reopen the accepted copy.

Change — Checked-sum actual unpacked ZIP sizes before publication against MOST. Use a small injected budget and test equal and plus one across two files. Reopen the accepted copy.

### C · MAJ-C-004 · Major · Refuse linked files with a clear error before publication and use no-follow regular-file opens

crates/grimoire-core/src/shelf.rs:99 — entries_of / save_copy

Failure case — A project contains a file link notes/link.md to an outside private text file. path.is_file follows it and File::open includes the outside bytes in the shared ZIP. upstream/main has the same walk.

First regression — crates/grimoire-core/src/shelf.rs · rc36_maj_c_004 — A project contains a file link notes/link.md to an outside private text file. path.is_file follows it and File::open includes the outside bytes in the shared ZIP. upstream/main has the same walk. Verify the following outcome. Refuse linked files with a clear error before publication and use no-follow regular-file opens. Test a private sentinel outside the project, no final archive and no change to the target.

Change — Refuse linked files with a clear error before publication and use no-follow regular-file opens. Test a private sentinel outside the project, no final archive and no change to the target.

## Boundaries and checks

Use the same budget as open_copy. Check partial directory enumeration, temporary cleanup, same-name copy preservation and round trips with empty manuscript. Do not change ZIP format.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Your projects (26) and Writing (03). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/26-your-projects.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

### MAJ-C-021 · src/main.rs:280 grimoire copy always targets Documents/Copies. Create a project there with grimoire new ~/Documents/Copies, save another private project as a ZIP, then copy the first project. shelf.rs:177 save_copy walks the destination too, embedding the private ZIP in the file offered for sharing. Repeated copies include every earlier ZIP. Upstream also lacks the overlap guard.

First regression — crates/grimoire-core/src/shelf.rs · copy_refuses_its_own_output_folder — seed a private sibling archive, check equal, nested and aliased destinations fail without publishing or changing existing bytes, then round-trip to a separate directory.

Before enumeration compare canonical folders and refuse a destination equal to or inside the project, including aliases. Explain moving the project outside Copies in the error and assets/help/26-your-projects.md. Leave unrelated ZIP attachments intact and preserve two_copies_same_day_are_two_files.

## Batch A18-help · section A

**Neon for mechanical documentation and reference checks on a public branch, no credentials.** Ordinary. GitHub VMs — none.

Files — assets/help/04-focus-mode.md, assets/help/24-every-key.md, docs/KEYBOARD_SHORTCUTS.md, docs/keyboard-reference.html

Also present upstream — assets/help/04-focus-mode.md, assets/help/24-every-key.md. Minimal fixes only in shared files.

Review together — Check key precedence in solo, tiled and overflowing views and after a failed review. Verify printable output against the source and actual handlers. No runtime changes.

Existing guards — each_place_opens_the_help_on_its_own_topic, every_menu_row_is_in_the_menu_help, every_key_in_every_key_does_something

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · RB242-002 · Minor · Document typewriter scrolling for larger layouts

assets/help/04-focus-mode.md — document or test block

Failure case — A writer with three or four views may think typewriter scrolling only works when expanding Write from a pair. It works for those larger layouts too. Update this sentence to describe a multi-view layout.

First regression — Manual check rc36_rb242_002 in assets/help/04-focus-mode.md against the live action — Document typewriter scrolling for larger layouts.

Change — Document typewriter scrolling for larger layouts. Update this sentence to describe a multi-view layout.

### A · RB242-005 · Minor · Include larger layouts in the typewriter guidance

assets/help/04-focus-mode.md — document or test block

Failure case — A writer who expands Write from three or four views also gets typewriter scrolling. This line mentions only a pair. Update it to say that Write can be expanded from a multi-view layout.

First regression — Manual check rc36_rb242_005 in assets/help/04-focus-mode.md against the live action — Include larger layouts in the typewriter guidance.

Change — Include larger layouts in the typewriter guidance. Update it to say that Write can be expanded from a multi-view layout.

### A · RB242-004 · Minor · Describe typewriter scrolling for larger layouts

assets/help/04-focus-mode.md — document or test block

Failure case — Writers can expand Write from a three- or four-view layout, but this topic says typewriter scrolling applies when expanding from a pair. Update the description to cover all multi-view layouts.

First regression — Manual check rc36_rb242_004 in assets/help/04-focus-mode.md against the live action — Describe typewriter scrolling for larger layouts.

Change — Describe typewriter scrolling for larger layouts. Update the description to cover all multi-view layouts.

### A · RB242-006 · Minor · Describe typewriter scrolling for larger layouts

assets/help/04-focus-mode.md — document or test block

Failure case — A writer expanding Write from three or four views can use typewriter scrolling. This topic says it applies when expanding from a pair. Update the paragraph to cover any multi-view layout.

First regression — Manual check rc36_rb242_006 in assets/help/04-focus-mode.md against the live action — Describe typewriter scrolling for larger layouts.

Change — Describe typewriter scrolling for larger layouts. Update the paragraph to cover any multi-view layout.

### A · CR249-001 · Minor · Describe the overflow-dependent navigation keys

assets/help/24-every-key.md — document or test block

Failure case — With no selection, a zoomed PDF that still fits the pane width turns pages when the writer presses Left or Right, rather than panning as stated here. Those keys pan only when horizontal overflow exists. Page Up and Page Down similarly turn pages when vertical overflow is absent. State these conditions here and in the unconditional navigation descriptions at Line 114 and docs/KEYBOARD_SHORTCUTS.md:32-36. Keep [ and ] documented as unconditional page-turn keys.

First regression — Manual check rc36_cr249_001 in assets/help/24-every-key.md against the live action — Describe the overflow-dependent navigation keys.

Change — Describe the overflow-dependent navigation keys. Keep [ and ] documented as unconditional page-turn keys.

### A · RB214-001 · ? · Qualify the global shortcuts that change inside an EPUB

assets/help/24-every-key.md — document or test block

Failure case — The “Everywhere” table tells readers that Tab switches panes and Ctrl-F searches the manuscript. Inside an EPUB, Tab and Shift-Tab select links, and Ctrl-F opens Find in book. Add the Read exception to the global rows so they agree with the new Read section.

First regression — Manual check rc36_rb214_001 in assets/help/24-every-key.md against the live action — Qualify the global shortcuts that change inside an EPUB.

Change — Qualify the global shortcuts that change inside an EPUB. Add the Read exception to the global rows so they agree with the new Read section.

### A · CR253-001 · Minor · Document the conflict keys in this reference

assets/help/24-every-key.md — document or test block

Failure case — A writer cannot find how to select, edit or save a conflict version here. The table below also describes Enter only as reveal and Esc only as filter/menu. During conflict editing, Enter saves and Esc returns to version selection. Add the number, E, Enter/Ctrl-S and Esc controls with their conditions. Update the printable reference too.

First regression — Manual check rc36_cr253_001 in assets/help/24-every-key.md against the live action — Document the conflict keys in this reference.

Change — Document the conflict keys in this reference. Add the number, E, Enter/Ctrl-S and Esc controls with their conditions.

### A · CR249-025 · Minor · Limit the s instruction to PDF and audio review

docs/keyboard-reference.html — document or test block

Failure case — A writer reviewing an EPUB from Library Drop can press s as instructed and nothing happens. The inbox routes EPUBs to a separate review , where Enter confirms the import and s does not. Distinguish the two review workflows in the help source and regenerate this page.

First regression — Manual check rc36_cr249_025 in docs/keyboard-reference.html against the live action — Limit the s instruction to PDF and audio review.

Change — Limit the s instruction to PDF and audio review. Distinguish the two review workflows in the help source and regenerate this page.

## Boundaries and checks

Check key precedence in solo, tiled and overflowing views and after a failed review. Verify printable output against the source and actual handlers. No runtime changes.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/04-focus-mode.md, assets/help/24-every-key.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

