# WrOS, Neon round 153: EPUB links and filing queue

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r153`**:
`git fetch origin neon/sweep-r153 && git checkout -B neon/sweep-r153 origin/neon/sweep-r153`.
Stay inside the batches' file lists (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r153`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r153.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r153..HEAD`. No credentials, and never ask for any.



**Saved formats:** do not add, remove or rename fields in any file WrOS saves. If a fix needs that, stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on this branch first (https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the batches below in order and take as many findings as you can this run; package when you're done or near your limit. Some findings may already be fixed: check first, and if so name the commit and test and change nothing.

**Building:** batches in `grimoire-core` or `grimoire-brain`: run that crate's tests (`cargo test -j2 -p <crate>`) and show each new test failing first. Batches in the app: don't link the `grimoire-tui` test binary; type-check with clippy and say what each new test should print when it fails on the old code. The coordinator runs those tests and the GitHub VM tests named in each batch.

Another Neon session works at the same time on the drop inbox and help routing (`src/app/overlays/import/`, `src/app/overlays/help.rs`, `src/app/overlays/menu.rs`). Don't touch those.

## Batch A01-epub-links · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — brain-backup epub-reader.

Files — crates/grimoire-brain/src/bounded_store/epub.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Hold publication exclusion across repair and identity checks. Inject rename and sync failures before and after publication. Reopen each surviving name and compare bytes, including a competing backup.

Existing guards — backup_bytes_recreate_a_missing_name_and_repair_preserves_a_replacement, a_lost_backup_link_is_rebuilt_from_the_readable_name_without_a_replacement, rollback_of_an_import_removes_its_links_even_when_another_file_took_a_name

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

**MAJ-B-012 · B storage · Major**

crates/grimoire-brain/src/bounded_store/epub.rs plan_epub_moves:508 returns version None for unchanged filing details. Preview a publisher correction on an edition, attach a new EPUB to that edition, then confirm the old empty preview. Both plans compare equal. PutEdition saves the stale files vector and the new attachment disappears from Library despite its bytes remaining on disk. Public API sequence, UI interleaving unverified.

First regression — crates/grimoire-brain/src/bounded_store/epub.rs · empty_epub_preview_rejects_intervening_attachment — preview metadata only, import a filed EPUB on the same key, confirm the stale preview and require an error, intact attachment after reopen and successful fresh preview. Repeat for a metadata-only intervening change.

Change — Bind every preview including early empty returns to the current edition fingerprint, compare again before confirmation, and refuse stale plans before any write. Preserve fresh no-move edits, shared attachments and direct non-preview calls. No stored format changes.

Coordinate visible Library help with Claude after Neon. Keep the same keys and menus.

### A · CR214-014 · Major · Keep the backup link present throughout a repair

crates/grimoire-brain/src/bounded_store/epub.rs:996 — verify_backup

Failure case — An encrypted backup can report success while omitting an EPUB that the writer was repairing. Both repair branches call verify_backup before taking the publication lock. Quarantine removes files/<sha256> before the replacement is published. If backup pins the store in that gap, it includes the edition but does not enumerate the missing file. Read-back verification compares against that same incomplete inventory (os/scripts/wros-backup:340-388,1147-1169). Hold one publication guard across quarantine and replacement. Make the transition recoverable if the replacement fails or the process stops. The backup process already takes the shared guard; it should see either the old entry, which fails hash verification if damaged, or the verified replacement.

First regression — crates/grimoire-brain/src/bounded_store/epub.rs · rc36_cr214_014 — Keep the backup link present throughout a repair. Exercise an encrypted backup can report success while omitting an EPUB that the writer was repairing.

Change — Hold the publication lock through verification and atomic replacement of the backup name.

### A · CR214-006 · Minor · Do not commit a filing rename after the source entry changes

crates/grimoire-brain/src/bounded_store/epub.rs:1030 — move_file

Failure case — The inode checks at crates/grimoire-brain/src/bounded_store/epub.rs:977-982 verify the current source entry. If another local file operation replaces that entry before Line 988, the rename moves the replacement and publication can commit an edition that points at the wrong bytes. RENAME_NOREPLACE only protects the destination. Publish the destination from the verified descriptor, and make source cleanup conditional on retaining control of the original directory entry. Do not commit a destination that has not been verified against the intended inode.

First regression — crates/grimoire-brain/src/bounded_store/epub.rs · rc36_cr214_006 — Do not commit a filing rename after the source entry changes. Exercise the inode checks at crates/grimoire-brain/src/bounded_store/epub.rs:977-982 verify the current source entry.

Change — Do not commit a filing rename after the source entry changes. Publish the destination from the verified descriptor, and make source cleanup conditional on retaining control of the original directory entry.

### A · CR214-001 · Minor · Refile the verified EPUB when no readable name survived the restore

crates/grimoire-brain/src/bounded_store/epub.rs:132 — open_epub_file

Failure case — If rc35 rewrites the edition without its filing map, an encrypted backup can restore the edition and files/<sha256> without a Books link. The EPUB opens, but the nlink() > 1 guard skips filing recovery. The EPUB design requires rc36 to recover a surviving readable name or file the verified backup again. Keep the existing-name recovery and add collision-safe filing from the backup when the name did not survive.

First regression — crates/grimoire-brain/src/bounded_store/epub.rs · rc36_cr214_001 — Refile the verified EPUB when no readable name survived the restore. Exercise if rc35 rewrites the edition without its filing map, an encrypted backup can restore the edition and files/<sha256> without a Books link.

Change — Refile the verified EPUB when no readable name survived the restore. Keep the existing-name recovery and add collision-safe filing from the backup when the name did not survive.

### A · CR214-012 · Minor · Rebuild a missing backup link before rejecting a duplicate import

crates/grimoire-brain/src/bounded_store/epub.rs:281 — import_epub

Failure case — A writer cannot share an EPUB if files/<sha256> is missing, even when the readable file and the selected original both verify. crates/grimoire-brain/src/bounded_store/epub.rs:289-312 rejects this case before the duplicate dialog. The error tells the writer to find the EPUB again, but opening the readable file succeeds and never offers repair. When the readable file verifies and the backup path is absent, link the verified readable inode under the publication lock. Then continue to the duplicate dialog. Keep rejecting an occupied or mismatched backup path.

First regression — crates/grimoire-brain/src/bounded_store/epub.rs · rc36_cr214_012 — Rebuild a missing backup link before rejecting a duplicate import. Exercise a writer cannot share an EPUB if files/<sha256> is missing, even when the readable file and the selected original both verify.

Change — Rebuild a missing backup link before rejecting a duplicate import. Keep rejecting an occupied or mismatched backup path.

### A · CR214-013 · Minor · Report a committed import separately from a cleanup failure

crates/grimoire-brain/src/bounded_store/epub.rs:644 — publish_epub

Failure case — If removing the intent fails after the journal append, the edition and both links are already saved. crates/grimoire-brain/src/bounded_store/epub.rs:645-659 reconciles against the committed edition, then returns an error anyway. The UI skips the saved result. Once cleanup can complete, retrying the same new-edition import finds the attachment from the first attempt and shows the duplicate dialog. Separate the commit result from intent cleanup. If reconciliation confirms the edition and links, return the committed outcome. If cleanup still needs attention, report that separately and retain recoverable state rather than presenting the import as unsaved.

First regression — crates/grimoire-brain/src/bounded_store/epub.rs · rc36_cr214_013 — Report a committed import separately from a cleanup failure. Exercise if removing the intent fails after the journal append, the edition and both links are already saved.

Change — Report a committed import separately from a cleanup failure. Separate the commit result from intent cleanup.

## Boundaries and checks

Hold publication exclusion across repair and identity checks. Inject rename and sync failures before and after publication. Reopen each surviving name and compare bytes, including a competing backup.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

## Batch A07-filing · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — brain-backup.

Files — crates/grimoire-brain/src/bounded_store/filing.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Test absent, detached, identical and changed inodes plus rollback and immediate retry. No successful receipt before verifying actual readable bytes.

Existing guards — unicode_and_case_collisions_preserve_existing_targets_and_ids, intact_filed_pdf_does_not_hash_on_desk_thread_and_hashes_same_inode_once, legacy_audio_over_limit_allows_publisher_edit_and_keeps_attachment

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

**MAJ-B-010 · B storage · Major**

crates/grimoire-brain/src/bounded_store/filing.rs restore_media calls verify_backup before locking publication. With a damaged PDF or audio blob and staged original, verify_backup:1257 moves files/<hash> aside. A backup in this gap pins the edition but omits its attachment because os/scripts/wros-backup:321-389 enumerates only existing files. The omission survives read-back. CR214-014 covers EPUB only.

First regression — crates/grimoire-brain/src/bounded_store/filing.rs · media_repair_never_exposes_missing_backup — pause both filed and legacy repairs at quarantine and try a shared lock via an independent descriptor. Require exclusion during repair and continuous name presence across injected failures. On success pin the original bytes, keep damaged bytes aside and reopen. Extend snapshot_restore_retains_compat_links_and_repairs_damaged_or_missing_copies.

Change — Under one publication guard, preserve damaged bytes and atomically replace the checked name without a missing-name interval, including crash and error exits. Reuse the guard through publish_media and reconciliation without nested unlocks. Verify inode identity, sync directories and never overwrite an unrelated occupant. No backup script edits.

**MAJ-B-011 · B storage · Major**

crates/grimoire-brain/src/bounded_store/filing.rs plan_filing_changes:616 returns version None for unchanged filing details. Preview a publisher correction on an edition, attach a new PDF to that edition, then confirm the old empty preview. Both plans compare equal. PutEdition saves the stale files vector and the new attachment disappears from Library despite its bytes remaining on disk. Public API sequence, UI interleaving unverified.

First regression — crates/grimoire-brain/src/bounded_store/filing.rs · empty_filing_preview_rejects_intervening_attachment — preview metadata only, import a filed PDF on the same key, confirm the stale preview and require an error, intact attachment after reopen and successful fresh preview. Repeat for a metadata-only intervening change.

Change — Bind every preview including early empty returns to the current edition fingerprint, compare again before confirmation, and refuse stale plans before any write. Preserve fresh no-move edits, shared attachments and direct non-preview calls. No stored format changes.

Coordinate visible Library help with Claude after Neon. Keep the same keys and menus.

### A · CR249-064 · Minor · Verify the existing Library copy before recording a Drop receipt

crates/grimoire-brain/src/bounded_store/filing.rs:206 — ensure_media_available

Failure case — If a regular file with the wrong bytes occupies files/<sha256>, Open existing copy in Library now reports Already in Library and records a receipt. Restore the content check for this action. Run it off the desk thread and keep successful duplicate handling for a verified copy.

First regression — crates/grimoire-brain/src/bounded_store/filing.rs · rc36_cr249_064 — Verify the existing Library copy before recording a Drop receipt. Exercise if a regular file with the wrong bytes occupies files/<sha256>, Open existing copy in Library now reports Already in Library and records a receipt.

Change — Verify the existing Library copy before recording a Drop receipt. Restore the content check for this action.

### A · CR249-065 · Minor · Check the readable PDF when it no longer shares the backup inode

crates/grimoire-brain/src/bounded_store/filing.rs:206 — ensure_media_available

Failure case — If a writer replaces Books/.../Archive.pdf but leaves files/<sha256> intact, Library opens the original PDF without reporting that the readable file now has different bytes. The previous check rejected this case. The new check only opens both names, and the worker hashes only the backup. Moving the check off the desk thread does not require dropping it. Pass the readable path into the background check, reuse the backup verification when both names share an inode, and verify a distinct readable file before reporting a successful open.

First regression — crates/grimoire-brain/src/bounded_store/filing.rs · rc36_cr249_065 — Check the readable PDF when it no longer shares the backup inode. Exercise if a writer replaces Books/.../Archive.pdf but leaves files/<sha256> intact, Library opens the original PDF without reporting that the readable file now has different bytes.

Change — Check the readable PDF when it no longer shares the backup inode. Pass the readable path into the background check, reuse the backup verification when both names share an inode, and verify a distinct readable file before reporting a successful open.

### A · CR249-022 · Minor · Return an error when neither attachment copy exists

crates/grimoire-brain/src/bounded_store/filing.rs:206 — ensure_media_available

Failure case — If both attachment paths are missing, ensure_media_available returns Ok(()) without verifying or creating a copy. Library starts the reader, which reports the missing file later. Library Drop can instead report “Already in Library” and record a receipt without opening any bytes. Return a missing-attachment error when neither path exists. Keep the repair paths for cases where one verified copy survives.

First regression — crates/grimoire-brain/src/bounded_store/filing.rs · rc36_cr249_022 — Return an error when neither attachment copy exists. Exercise if both attachment paths are missing, ensure_media_available returns Ok(()) without verifying or creating a copy.

Change — Return an error when neither attachment copy exists. Return a missing-attachment error when neither path exists.

### A · CR249-024 · Minor · Make the staged copy usable after publication rolls back

crates/grimoire-brain/src/bounded_store/filing.rs:888 — reconcile_media_with_sync

Failure case — If a file takes the planned readable path after planning, the hash link can succeed before the readable link fails. Rollback removes that last link. The review keeps the same staged descriptor, so pressing Save again cannot publish it even if the new plan picks a free name. In a standalone probe on Linux 6.18.60 with tmpfs, the first link from an O_TMPFILE succeeded. After unlinking its only name, the same linkat operation returned ENOENT. Retain a private staging link until the review ends, with cleanup on cancellation and restart, or require a fresh stage after rollback removes the last link. A failure before the first link should still allow a normal retry.

First regression — crates/grimoire-brain/src/bounded_store/filing.rs · rc36_cr249_024 — Make the staged copy usable after publication rolls back. Exercise if a file takes the planned readable path after planning, the hash link can succeed before the readable link fails.

Change — Make the staged copy usable after publication rolls back. Retain a private staging link until the review ends, with cleanup on cancellation and restart, or require a fresh stage after rollback removes the last link.

## Boundaries and checks

Test absent, detached, identical and changed inodes plus rollback and immediate retry. No successful receipt before verifying actual readable bytes.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

