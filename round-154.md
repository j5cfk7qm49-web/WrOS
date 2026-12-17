# WrOS, Neon round 154: project moves and timeline uploads

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r154`**:
`git fetch origin neon/sweep-r154 && git checkout -B neon/sweep-r154 origin/neon/sweep-r154`.
Stay inside the batches' file lists (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r154`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r154.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r154..HEAD`. No credentials, and never ask for any.



**Saved formats:** do not add, remove or rename fields in any file WrOS saves. If a fix needs that, stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on this branch first (https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the batches below in order and take as many findings as you can this run; package when you're done or near your limit. Some findings may already be fixed: check first, and if so name the commit and test and change nothing.

**Building:** batches in `grimoire-core` or `grimoire-brain`: run that crate's tests (`cargo test -j2 -p <crate>`) and show each new test failing first. Batches in the app: don't link the `grimoire-tui` test binary; type-check with clippy and say what each new test should print when it fails on the old code. The coordinator runs those tests and the GitHub VM tests named in each batch.

Other Neon sessions work at the same time on the drop inbox and PDF review, the Brain crate's `bounded_store/`, and the editor, sync, merge and history files. Stay in `crates/grimoire-core/src/project.rs`, `crates/grimoire-core/src/timeline/`, and `assets/help/02-the-outline.md`.

**Shared upstream file:** `project.rs` also exists in upstream Grimoire. Keep changes small and local, no restructuring.

## Batch C11-project-mutations · section C

**Codex Astra medium.** Ordinary, shared upstream. Filesystem moves and lossless settings edits need careful failure tests. GitHub VMs — none.

Files — crates/grimoire-core/src/project.rs, assets/help/02-the-outline.md

Review together — Keep edits local. Exercise swaps, unchanged destinations, conflict copies, broken links, missing parents and malformed settings. Preserve a_move_that_fails_halfway_puts_everything_back, restore_puts_a_deleted_scene_back_where_it_was, moving_within_a_chapter_swaps_numbers_and_follows_links and sections_keep_the_order_they_are_given_with_the_trash_last. Keep a_parked_copy_is_shown_but_never_counted_or_compiled and a_new_book_is_not_stale_the_moment_it_is_read green. No change to keys, numbering conventions, formats or unrelated migration logic.

Help — Update Moving things and Renaming and deleting in 02-the-outline for unsafe move and restore refusals, settings preservation, linked entry refusals and incomplete export warnings in the same commit.

### MAJ-C-006 · Major · real

crates/grimoire-core/src/project.rs:2627 move_item → rename_all. Move the last 01-X.md down into a chapter containing only 00-X.md with different prose and no revision notes. Both destinations become 01-X.md. Both exist checks pass and the second Linux rename replaces the first scene. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · zero_prefix_move_never_replaces_scene — assert refusal with both originals byte-identical, no staged files or link changes. Include two shifted names that normalize to one destination.

Change — Before MoveGuard preparation validate the expanded rename list has unique sources and destinations. Refuse collisions before staging, including numbering, Keep Both and undo.

### MAJ-C-007 · Major · real

crates/grimoire-core/src/project.rs:2414 restore_with_note trusts trashed_from. Delete a scene, replace its old parent with a directory link to a sibling project, then restore. The scene leaves Trash for the other project. An absolute or parent-relative .origins entry also escapes root. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · restore_stays_inside_project — exercise linked parent, absolute and ../ records using two temp roots. Assert no external changes or directory creation, and original Trash bytes and record intact.

Change — Validate recorded relative components and reject links in existing source and destination ancestors below the project before mkdir or rename. Refuse unsafe records without consuming them. Preserve missing-record fallback and nested restores.

### MAJ-C-008 · Major · real

crates/grimoire-core/src/project.rs:3212 rewrite_links → collect_md follows directory links. With a project subdirectory linked to another project whose note mentions [[01-X]], rename 01-X.md here. The unrelated note is rewritten through the link. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · relink_skips_linked_entries — Unix temp fixture with linked outside directory and file, plus real local note. Only local note changes and links survive.

Change — Walk only real directories and regular Markdown files via DirEntry::file_type. Skip links and unknown types.

### MAJ-C-009 · Major · real

crates/grimoire-core/src/project.rs:2850 save_section_order replaces just the opening line of a valid multiline sections array when a section moves. The old elements and closing bracket remain, making project.toml unreadable. Prefix matching also deletes sections_extra. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · section_move_preserves_multiline_settings — move with a multiline sections array, sections_extra and a nested sections key. Require parseable settings and preserved unrelated values on success or byte-identical refusal. Check legacy novel.toml too.

Change — Limit editing to the exact top-level sections assignment. Validate old and proposed TOML and compare the parsed result against the intended single-key change before writing. Refuse unsupported layouts unchanged.

### MAJ-C-010 · Major · real

crates/grimoire-core/src/project.rs:Project::scan marks unreadable folders unavailable and drops individual read_dir errors. With one readable scene and one unreadable chapter, missing_from_manuscript counts only never_read scenes. export.rs:207,349 can pass ensure_whole and publish a partial draft. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · incomplete_chapter_blocks_export — deny read on one of two chapters as ordinary user. Require ensure_whole and export to fail before publication, reload after repair and assert both scenes export. Inject a mid-list error too.

Change — Record iterator errors on the container, retain readable entries and include unavailable manuscript folders in missing_from_manuscript. Distinguish missing optional areas from stat errors.

### MAJ-C-011 · Major · real

crates/grimoire-core/src/project.rs:Project::scan follows directory links. Two links in manuscript each pointing to its own directory produce a binary tree of paths up to Linux link depth, over a million visits by depth 20. Opening can exhaust memory. A linked outside chapter also becomes editable. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · linked_chapter_is_never_followed — Unix fixture with one link to self and one linked outside scene in separate cases, require prompt refusal and untouched outside bytes. Never run an unbounded branching fixture.

Change — Refuse linked project sections and children with a clear error before descent. Align list_tree and tree_entries with the same boundary, including linked Markdown files. Preserve iCloud placeholders.

### RISK-C-005 · Major · real

crates/grimoire-core/src/project.rs:copies_after_originals rescans every sibling for each copy for each original. With 1,000 scenes and 1,000 parked copies sorted beside them, opening or reloading after a move does roughly 1 billion inner visits, many allocating stems, freezing the outline on low-end hardware. Shared upstream.

First regression — crates/grimoire-core/src/project.rs · many_parked_copies_group_once — use synthetic nodes with 1,000 originals and one copy each. Count stem lookups through a test seam, require near-linear calls and exact adjacency without a timing threshold.

Change — Index eligible originals and their copies once by stem and emit in existing order. Preserve orphan and nested copy handling.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Use the outline topic above. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.


### MAJ-C-028 · Major

MAJ-C-028 · details.rs:save_details accepts a synopsis on a non-UTF-8 scene. App::mark_changed refuses and reloads the node at app.rs:1415, but save_details overwrites the refusal with details saved. Reopen and all typed details are gone. Shared upstream. First regression — src/app/overlays/details.rs · read_only_details_never_claim_success — use an invalid UTF-8 scene and a writable scene turned read-only after typing. Check the warning, unchanged disk bytes, no dirty mutation and preservation of the pending form in the latter case. Change — Refuse read-only or never-read scenes before accepting input. Recheck before applying fields and retain the form if availability changed. Never announce success after refusal.

Guard aliases, synopsis and export flags alike. Keep details_set_status_pov_target_and_leave_a_scene_out_of_exports green. Explain read-only refusal in topic 02 in the same change. Narrow shared-file edits only. No key changes.


### MAJ-C-030 · Major

MAJ-C-030 · submission.rs:put_table explicitly skips [[...]] as a boundary. Put [[research]] with title = "Notes" directly after [contact] in project.toml. Save Author details via App::save_submission. The unrelated research table disappears and TOML validation succeeds. Same upstream. save_mla shares the helper. First regression — crates/grimoire-core/src/submission.rs · submission_keeps_array_tables — save byline and MLA against both settings names, assert repeated unrelated tables and comments survive byte-for-byte. Test a multiline string containing a fake header and require preservation or unchanged refusal. Change — Stop at array-of-table headers too. Compare parsed before and after outside the intended keys and refuse ambiguous edits before publishing, including header-like lines in multiline strings. Preserve unrelated source lines.

Keep saving_keeps_every_other_line_and_reads_back and an_unreadable_novel_toml_is_never_written_over green. Retain existing whole-table replacement within owned settings. Check put_key callers for collateral changes and preserve MLA fingerprint checks. Explain refusal in 18-compile. No new parser dependency, menu or file format.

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

