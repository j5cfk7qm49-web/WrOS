# WrOS, Neon round 155: history clock and timeline uploads

This is the second wave of the rc36 minor-bug sweep. The batches below were written by Astra (a
separate reviewer) after a full scan of WrOS. They say "Codex Astra" in places: the owner has since
given these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub
VMs, which scripts to run on Windows, or who pushes: the coordinator does all of that.

**Start from the current `origin/neon/sweep-r155`**:
`git fetch origin neon/sweep-r155 && git checkout -B neon/sweep-r155 origin/neon/sweep-r155`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Saved formats:** do not add, remove or rename fields in any file WrOS saves, and don't change
history file names or the Git ref layout. If a fix needs that, stop on that finding and say so in
the report instead.

**This is a queue.** Read `queue.md` on this branch first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches below in order and take as many findings as you can this run; package when you're done or
near your limit. Some findings may already be fixed: check first, and if so name the commit and test
and change nothing.

**Skip MAJ-C-014.** It also sits in the editor batch another session is working on.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB, and
last round two sessions ran out of space. So:
- Build only `grimoire-core`: `cargo test -j2 -p grimoire-core <test name>` with
  `CARGO_TARGET_DIR=/tmp/target-r155`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
  `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix.
- Check `df -h /` before building. If less than 1.5 GB is free, don't build: say in the report what
  each new test should print on the old code, and the coordinator runs it.
- **Don't run workspace-wide clippy** or link the `grimoire-tui` test binary. For `src/app/` files,
  `cargo fmt --all --check` and careful reading are enough; the coordinator runs the full checks.
- Delete `/tmp/target-r155` before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on `project.rs`, the editor and find files (`src/app.rs`,
`editor.rs`, `search.rs`), sync and conflicts, the drop inbox and PDF review, and the Brain crate.
Stay in the files each batch lists.

**Shared upstream files:** `history.rs`, `sessions.rs` and their help topics also exist in upstream
Grimoire. Keep changes small and local, no restructuring.

Deliver `WrOS-Neon-result-r155.zip` (built with Python's `zipfile`) with `NEON_REPORT.md` (a table:
finding id, verdict, fix in a line, test, failure before the fix (as run, or as expected if you
couldn't build), checks run) and `git format-patch origin/neon/sweep-r155..HEAD`. No credentials,
and never ask for any.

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


## Batch C12-timeline-bundles · Resume small timeline uploads after repair

Codex Astra medium for Git dependencies and interrupted publication. Ordinary. GitHub VM — book-timeline. WrOS only. Work from development on one dedicated branch. Change only crates/grimoire-core/src/timeline/bundles.rs including its tests.

RISK-C-009 · next_bundle:114 checks every uploaded ref forever. Lose bundle 1, retain 2 and upload full repair 3. With [2,3] present the next edit still forces full 4, and so does every later edit. At 20 MiB packed history, 512 small syncs add at least 10 GiB for incompressible retained data. Drive fills and timeline_fetch must stage the entire series locally on recovery.

Write first — crates/grimoire-core/src/timeline/bundles.rs · repair_resumes_incremental_uploads — extend full_bundle_when_drive_lost_one through one edit and require incremental 4 based on 3, then lose 3 and require a new full repair. Rebuild from retained bundles. Simulate failure before acknowledgement and partial marker cleanup. Guard with incremental_bundles_have_no_gap_or_overlap, a_session_tag_without_a_new_commit_is_bundled_once and rebuild_uses_a_later_full_bundle_when_a_prerequisite_was_lost.

Once a full upload is confirmed, retire superseded local upload markers below it, keeping the full marker itself. Never delete Drive files or history. Interrupted cleanup must err toward another full upload. Only retire markers after mark_uploaded durably records the new full tip. Keep concurrent newer markers, tag-only uploads, other machines and damaged-repository recovery intact. A failed upload cannot advance the baseline. Preserve existing receipt and bundle formats. Leave remote retention, sync scripts and UI alone. No change to writer commands, messages, locations or recovery promises. No help, every-key, menu or changelog change expected.

Run offline in NixOS-WSL from Git Bash, sequentially, using the coordinator's checkout-specific copy of check-minors3.sh with all then gates. No live network tests. Claude runs book-timeline on GitHub. Commit locally and report the checks to Claude. No push.


## Also in this batch · Project history ownership and recovery

Additional permitted files — crates/grimoire-core/src/sessions.rs, src/app/timeline.rs, crates/grimoire-core/src/timeline/mod.rs, assets/help/21-writing-sessions.md. Same route and VM. sessions.rs is shared with upstream, so make only narrow fixes. The other Rust files are WrOS code.

MAJ-C-018 · sessions.rs:173 claims compares raw ID files although outside_dir trims them. Copy a live project and remove the final LF from the copied ID. Both resolve to the same repo but claims rewrites its marker to the copy. Worker::record then commits the copy into the original history. A missing or unreadable marker also grants ownership. Upstream has the same claims logic. Compare validated normalized IDs. Do not transfer on ambiguous marker or original-ID reads, or failed marker publication. Preserve genuine moves and avoid mutating either project on probe errors. Test first — crates/grimoire-core/src/sessions.rs · copied_id_whitespace_does_not_steal_history — repeat a_copied_book_keeps_out_of_the_originals_history with a trimmed ID, then failed marker read. Verify original HEAD, marker and ID stay intact and a valid move retains history.

MAJ-C-019 · Worker::enable:321 treats every is_damaged error as corruption. A healthy offline project whose connectivity check exceeds sessions.rs LOCAL_TIMEOUT (30 seconds) goes through rebuild(root, &[]). Its complete history moves to .damaged-* and only a new initial commit is shown. Synced rebuild can similarly omit local-only revisions. Distinguish an inconclusive probe from confirmed damage. Propagate timeout, launch and I/O errors without moving the repository or changing its ID. Leave recording retryable with the existing failure status. Test first — src/app/timeline.rs · inconclusive_probe_keeps_local_history — inject an immediate Git timeout at fsck on both enable branches with two commits. Assert no rebuild, upload or ID change, then retry and see both versions. Exercise confirmed missing HEAD and missing tree separately.

MAJ-C-020 · fetch_bundle:367 maps tags to refs/machines/<machine>/tags/session/*. session_tags reads only refs/tags/session/. After a single-machine Drive rebuild, H drops every saved session divider and mark_session can mark the same tip twice. The two-machine rebuild test explicitly verifies the namespace split. Read annotated session tags under restored machine namespaces too. Match by commit on the active history, retain deterministic local precedence and use only local tag names for suffix allocation. Test first — crates/grimoire-core/src/timeline/bundles.rs · restored_session_divider_is_visible — mark one session, upload and rebuild matching files. Check scene_versions retains diary text and marking unchanged HEAD is a no-op. Include a second machine with the same tag name and a repeated rebuild.

Keep ownership and health checks consistent across store, enable, record and rebuild. Test failed marker writes, genuine moves, malformed IDs and no parent Git discovery. Keep damaged_repository_rebuilds_from_drive_bundles and a_copied_book_keeps_out_of_the_originals_history green. Never change saved formats, rewrite old tags, delete damaged copies or drop unsynced work. No changes to Drive naming, lock or boot. Update Writing sessions in the same commit to explain restored labels, independent copies and retry after unavailable history. History help already promises dividers. No key or menu changes. Send Claude a changelog line for release. Run python tools/check-wros.py too. From Git Bash use MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh all then gates only if pointed at your assigned checkout.

