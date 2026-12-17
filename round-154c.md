# WrOS, Neon round 154c: the two C11 findings outside project.rs

Round 154b rightly skipped these because the last message said to stay in `project.rs`. They are
yours now, with their own files.

**Start from the current `origin/neon/sweep-r154`** (fetch it; the coordinator's applied commits
have new hashes): `git fetch origin neon/sweep-r154 && git checkout -B neon/sweep-r154 origin/neon/sweep-r154`.

Files: `src/app/overlays/details.rs` (and the `App` code it calls for this fix only),
`crates/grimoire-core/src/submission.rs`, and the help topic a fix needs. Both files are shared with
upstream Grimoire: keep changes small and local. Same rules as round 154: one commit per finding
with a failing-first test, `Fix <id>: <what changed>`, no saved-format changes (keep every byte of
`project.toml` you don't mean to change), no new dependencies, no credentials.

**Building:** `submission.rs` is in `grimoire-core`, so run that crate's test
(`cargo test -j2 -p grimoire-core <name>`, `CARGO_TARGET_DIR=/tmp/target-r154c`, `CARGO_INCREMENTAL=0`,
debug info off) after checking `df -h /` (at least 1.5 GB free). `details.rs` is in the app: don't
link the `grimoire-tui` test binary or run workspace clippy; run `cargo fmt --all --check` and say what
the new test should print on the old code. Delete your target dir before packaging.

Deliver `WrOS-Neon-result-r154c.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r154..HEAD`.



### MAJ-C-028 · Major

MAJ-C-028 · details.rs:save_details accepts a synopsis on a non-UTF-8 scene. App::mark_changed refuses and reloads the node at app.rs:1415, but save_details overwrites the refusal with details saved. Reopen and all typed details are gone. Shared upstream. First regression — src/app/overlays/details.rs · read_only_details_never_claim_success — use an invalid UTF-8 scene and a writable scene turned read-only after typing. Check the warning, unchanged disk bytes, no dirty mutation and preservation of the pending form in the latter case. Change — Refuse read-only or never-read scenes before accepting input. Recheck before applying fields and retain the form if availability changed. Never announce success after refusal.

Guard aliases, synopsis and export flags alike. Keep details_set_status_pov_target_and_leave_a_scene_out_of_exports green. Explain read-only refusal in topic 02 in the same change. Narrow shared-file edits only. No key changes.


### MAJ-C-030 · Major

MAJ-C-030 · submission.rs:put_table explicitly skips [[...]] as a boundary. Put [[research]] with title = "Notes" directly after [contact] in project.toml. Save Author details via App::save_submission. The unrelated research table disappears and TOML validation succeeds. Same upstream. save_mla shares the helper. First regression — crates/grimoire-core/src/submission.rs · submission_keeps_array_tables — save byline and MLA against both settings names, assert repeated unrelated tables and comments survive byte-for-byte. Test a multiline string containing a fake header and require preservation or unchanged refusal. Change — Stop at array-of-table headers too. Compare parsed before and after outside the intended keys and refuse ambiguous edits before publishing, including header-like lines in multiline strings. Preserve unrelated source lines.

Keep saving_keeps_every_other_line_and_reads_back and an_unreadable_novel_toml_is_never_written_over green. Retain existing whole-table replacement within owned settings. Check put_key callers for collateral changes and preserve MLA fingerprint checks. Explain refusal in 18-compile. No new parser dependency, menu or file format.

