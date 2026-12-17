# WrOS, Neon round 151: reader and library queue

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r150`**:
`git fetch origin neon/sweep-r150 && git checkout -B neon/sweep-r150 origin/neon/sweep-r150`.
Stay inside the batches' file lists (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r151`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r151.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r150..HEAD`. No credentials, and never ask for any.



**This is a queue.** Read `queue.md` on this branch first (https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the batches below in order and take as many findings as you can this run; package when you're done or near your limit. Some findings may already be fixed: check first, and if so name the commit and test and change nothing.

**Building:** batches in `grimoire-core` or `grimoire-brain`: run that crate's tests (`cargo test -j2 -p <crate>`) and show each new test failing first. Batches in the app: don't link the `grimoire-tui` test binary; type-check with clippy and say what each new test should print when it fails on the old code. The coordinator runs those tests and the GitHub VM tests named in each batch.

Another Neon session works on `neon/sweep-r150` at the same time on PDF tests, the study screen and the PDF page (`src/ui_tests/pdf*.rs`, `tests/pdf_reader.rs`, `src/app/study.rs`, `src/app/read/pdf/page.rs`, `src/app/read/pdf/text.rs`). Don't touch those.

## Batch A08-drops · section A

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader import-book.

Files — crates/grimoire-brain/src/library_projection.rs, crates/grimoire-core/src/book_copy.rs, src/app/overlays/import.rs, src/app/overlays/import/inbox.rs, src/app/read/pdf/review.rs

Review together — Use authoritative hash lookup independent of title order. Bind receipt to checked bytes only after final choice. Exercise mixed pages, cancel, changed files, caps and mouse hit rectangles. Keep Drive protocol unchanged.

Existing guards — a_failed_replace_keeps_the_local_book_and_removes_the_incoming_copy, swapped_local_epub_after_pin_check_is_rejected_before_copying, merge_adds_new_files_parks_differing_scenes_and_keeps_local_state

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · MAJ-C-003 · Major · Exclude the USB identity during private copying, including Replace, without changing Drive semantics

src/app/overlays/import.rs:811 — start_import / drop_sync_identity

Failure case — For a USB Keep Both copy containing .grimoire/sync.json, copy_book publishes the synced copy before detaching it. Interrupt immediately after rename. The new project still points at the original Drive folder and shares its sync base.

First regression — src/app/overlays/import.rs · rc36_maj_c_003 — For a USB Keep Both copy containing .grimoire/sync.json, copy_book publishes the synced copy before detaching it. Interrupt immediately after rename. The new project still points at the original Drive folder and shares its sync base. Verify the following outcome. Exclude the USB identity during private copying, including Replace, without changing Drive semantics. Interrupt at publication and assert no visible USB copy inherits a foreign link. Preserve the prior local link on failed replacement.

Change — Exclude the USB identity during private copying, including Replace, without changing Drive semantics. Interrupt at publication and assert no visible USB copy inherits a foreign link. Preserve the prior local link on failed replacement.

### A · CR249-051 · Minor · Keep writers in Review drops when the file check stops

src/app/overlays/import.rs:1051 — tick_import

Failure case — If a writer presses Esc after choosing Review details…, the second check finishes through tick_media_import. It replaces the inbox with project-import Sources. Enter now chooses a project source instead of a drop. A worker error also discards the inbox and its retry flow. The drop workflow enters this handler at src/app/overlays/import/inbox.rs:1552-1556; the two results come from src/app/overlays/import/media.rs:83-89,101-104. Preserve the inbox and selected row until the second check succeeds. On cancellation, return to that row after cleanup. On error, show the inbox retry screen. Keep the standalone media-import behavior unchanged.

First regression — src/app/overlays/import.rs · rc36_cr249_051 — Keep writers in Review drops when the file check stops. Exercise if a writer presses Esc after choosing Review details…, the second check finishes through tick_media_import.

Change — Keep writers in Review drops when the file check stops. Preserve the inbox and selected row until the second check succeeds.

### A · CR249-066 · Minor · Tell writers how to refresh when a selected EPUB disappears

src/app/overlays/import/inbox.rs:1055 — stage_local_epub

Failure case — If a writer deletes or moves book.epub after the scan, the new staging path shows a raw OS error instead of the former refresh instruction. The error screen retains the stale entry, so lowercase r retries it. Map NotFound to a message that tells the writer to press uppercase R to rescan. Keep the descriptor pin check for files that still exist.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_066 — Tell writers how to refresh when a selected EPUB disappears. Exercise if a writer deletes or moves book.epub after the scan, the new staging path shows a raw OS error instead of the former refresh instruction.

Change — Tell writers how to refresh when a selected EPUB disappears. Map NotFound to a message that tells the writer to press uppercase R to rescan.

### A · CR249-055 · Minor · Find exact duplicates outside the first 120 Library editions

src/app/overlays/import/inbox.rs:1138 — find_edition_by_hash

Failure case — If a duplicate PDF belongs to the 121st edition in title order, the drop review omits Open existing copy in Library. find_editions("", 1000) still returns at most 120 editions. The later Save check still prevents an unintended duplicate, but the writer must go through metadata review to reach it. Use an exact attachment-hash lookup for this action. Keep the Save-time check for changes made after review opens.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_055 — Find exact duplicates outside the first 120 Library editions. Exercise if a duplicate PDF belongs to the 121st edition in title order, the drop review omits Open existing copy in Library.

Change — Find exact duplicates outside the first 120 Library editions. Use an exact attachment-hash lookup for this action.

### A · CR249-056 · Minor · Let Page Up and Page Down reach the inbox paging handler

src/app/overlays/import/inbox.rs:1236 — on_drop_inbox_key

Failure case — On a nonempty inbox page, list_nav(..., LIST) consumes both keys and moves the selection by ten rows. The paging arms in src/app/overlays/import/inbox.rs:1311-1338 do not run. The documented n and p keys still work. Handle the paging keys before row navigation when another page exists.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_056 — Let Page Up and Page Down reach the inbox paging handler. Exercise on a nonempty inbox page, list_nav(..., LIST) consumes both keys and moves the selection by ten rows.

Change — Let Page Up and Page Down reach the inbox paging handler. Handle the paging keys before row navigation when another page exists.

### A · CR249-057 · Minor · Return to the previous combined page

src/app/overlays/import/inbox.rs:1236 — on_drop_inbox_key

Failure case — With 51 laptop files and 101 Drive files, press n twice and wait for each listing. The offsets go from (0,0) to (50,50) to (50,100). Pressing p produces (0,50), not (50,50), so the last laptop file disappears from the page the writer expected to return to. The forward rule in src/app/overlays/import/inbox.rs:1311-1322 advances only a source with more rows; the backward rule subtracts from both. Restore the previous pair of offsets, or make each source's paging independent.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_057 — Return to the previous combined page. Exercise with 51 laptop files and 101 Drive files, press n twice and wait for each listing.

Change — Return to the previous combined page. Restore the previous pair of offsets, or make each source's paging independent.

### A · CR249-058 · Minor · Reuse the checked copy for metadata review

src/app/overlays/import/inbox.rs:1505 — confirm_drop_review

Failure case — With 800 MiB free, a 200 MiB local PDF passes the initial check and leaves about 600 MiB free. Review details… then fails because src/app/overlays/import/inbox.rs:1536-1543 retains the first copy while the next staging step requires another 200 MiB plus the 512 MiB reserve. The writer has enough space for one checked copy and the reserve. Stage directly into the review-ready form, or transfer ownership of the existing staged file. Preserve the hash, format checks, and reserve.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_058 — Reuse the checked copy for metadata review. Exercise with 800 MiB free, a 200 MiB local PDF passes the initial check and leaves about 600 MiB free.

Change — Reuse the checked copy for metadata review. Stage directly into the review-ready form, or transfer ownership of the existing staged file.

### A · RB249-004 · Minor · Library Drop rows cannot be clicked

src/app/overlays/import/inbox.rs:1580 — draw_drop_inbox

Failure case — The inbox accepts keyboard input only. A writer can open File › Review drops… with the mouse, but clicking a file row does nothing. The renderer draws rows as plain text, with no click targets. App::on_click also returns early for any overlay other than the spelling popup, so clicks never reach the inbox.

First regression — src/app/overlays/import/inbox.rs · rc36_rb249_004 — Library Drop rows cannot be clicked. Exercise the inbox accepts keyboard input only.

Change — Register clipped row hit targets and route inbox clicks before the generic overlay guard.

### A · CR249-067 · Trivial · Run the EPUB swap test through the inbox staging entry point

src/app/overlays/import/inbox.rs:1055 — stage_local_epub / stage_drop_entry_with_reserve

Failure case — Both new tests would still pass if the production EPUB arm stopped passing the pin. This test calls stage_local_epub directly, and the crate test calls stage_local_pinned directly. Call stage_drop_entry_with_reserve here so the test also covers the dispatch at Line 870. Keep the mismatch error and zero-progress assertions.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_067 — Run the EPUB swap test through the inbox staging entry point. Exercise both new tests would still pass if the production EPUB arm stopped passing the pin.

Change — Run the EPUB swap test through the inbox staging entry point. Call stage_drop_entry_with_reserve here so the test also covers the dispatch at Line 870.

### A · CR249-052 · Minor · Do not save a receipt file that the next scan rejects

src/app/overlays/import/inbox.rs:254 — save / load

Failure case — save can persist more than 1 MiB, while load discards the whole receipt file above that limit. An isolated JSON check with distinct 250-byte Linux filenames containing quotes produced 1,020,419 bytes for 1,500 receipts and 1,224,719 bytes for 1,800. Both counts are below the 2,000-record limit. The larger save makes all prior Already in Library badges disappear, and the next successful receipt save starts from an empty history. Apply the byte limit before persisting. Keep the newest receipts that fit.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_052 — Do not save a receipt file that the next scan rejects. Exercise save can persist more than 1 MiB, while load discards the whole receipt file above that limit.

Change — Do not save a receipt file that the next scan rejects. Apply the byte limit before persisting.

### A · CR249-053 · Minor · Clear the badge when a local file changes but keeps its modification time

src/app/overlays/import/inbox.rs:272 — match_entry

Failure case — If a tool overwrites a filed drop in place with different bytes of the same length and preserves its mtime, the receipt still matches. The scan collects ctime and device identity, but src/app/overlays/import/inbox.rs:267-275,306-311 does not compare them. The replacement displays Already in Library. Opening the row still hashes the new bytes, so the failure is limited to the badge. Store and compare the full local fingerprint. Treat older receipts without that fingerprint as unverified until the next successful check.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_053 — Clear the badge when a local file changes but keeps its modification time. Exercise if a tool overwrites a filed drop in place with different bytes of the same length and preserves its mtime, the receipt still matches.

Change — Clear the badge when a local file changes but keeps its modification time. Store and compare the full local fingerprint.

### A · CR249-054 · Minor · Bound the number of directory entries inspected, not just the number displayed

src/app/overlays/import/inbox.rs:399 — scan_local_inbox

Failure case — A folder with thousands of hidden files and one visible PDF can require a full directory traversal to show one row. src/app/overlays/import/inbox.rs:451-465 skips hidden names before testing the cap. Open, refresh, and page changes run this scan on the UI thread at Line 1188. Cap discovery work independently of the visible row count, or move directory discovery to a cancellable worker with a bounded result.

First regression — src/app/overlays/import/inbox.rs · rc36_cr249_054 — Bound the number of directory entries inspected, not just the number displayed. Exercise a folder with thousands of hidden files and one visible PDF can require a full directory traversal to show one row.

Change — Charge each inspected dirent before filtering and indicate truncation.

### A · CR249-035 · Minor · Record the Drop receipt after the duplicate choice, not before it

src/app/read/pdf/review.rs:646 — handle_pdf_review_key

Failure case — If a PDF is filed on edition A and the writer chooses edition B, Save opens a duplicate dialog without attaching the file. This branch still returns Ok, so the caller records the Drop receipt. If the writer presses Esc, B has no attachment, but the next scan can mark the source “Already in Library.” Return a distinct pending outcome and carry the Drop entry into the duplicate dialog. Record the receipt only after a successful save or an explicit choice to use the existing copy. Leave the receipt unchanged on Esc.

First regression — src/app/read/pdf/review.rs · rc36_cr249_035 — Record the Drop receipt after the duplicate choice, not before it. Exercise if a PDF is filed on edition A and the writer chooses edition B, Save opens a duplicate dialog without attaching the file.

Change — Record the Drop receipt after the duplicate choice, not before it. Record the receipt only after a successful save or an explicit choice to use the existing copy.

## Boundaries and checks

Use authoritative hash lookup independent of title order. Bind receipt to checked bytes only after final choice. Exercise mixed pages, cancel, changed files, caps and mouse hit rectangles. Keep Drive protocol unchanged.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

MAJ-C-003 additional case — Drive New and Keep Both also materialize directly at the visible path before identity cleanup. Stop after os/scripts/wros-backup:2138 publish_directory and a copied .grimoire/sync.json survives even without a valid marker. Use private staging for Drive New and Keep Both too. Validate the marker and remove or replace inherited links before no-clobber publication. Preserve valid New linking, no links for Keep Both, and leave racing destinations untouched. Also fake Drive materialization with a stale link, interrupt after publication by the helper and require no visible linked project. Check success with and without a current marker. No helper or protocol changes. Keep the cache from presenting private staging paths as completed imports.

## Batch C02-help-routing · section C

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — epub-reader.

Files — assets/help/27-the-menu.md, src/app/overlays/help.rs, src/app/overlays/menu.rs, src/app/read/epub_capture.rs

Also present upstream — assets/help/27-the-menu.md, src/app/overlays/help.rs, src/app/overlays/menu.rs. Minimal fixes only in shared files.

Review together — Exercise menu and palette, cancel and failure with a dirty reader. F1 must follow the frontmost quote or source form. Use existing accessors or add a read-only predicate.

Existing guards — each_place_opens_the_help_on_its_own_topic, every_menu_row_is_in_the_menu_help, every_key_in_every_key_does_something

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### C · RB249-001 · Minor · Open PDF help from the PDF citation and quote previews

src/app/overlays/help.rs:36 — help_context

Failure case — Pressing F1 in Cite this page… opens Read an EPUB. The PDF preview uses the same Page::Quote variant as EPUB, and this match sends both previews to the EPUB topic. Route PDF previews to read-a-pdf, which is now registered at src/help.rs:35-35. Keep the existing route for EPUB.

First regression — src/app/overlays/help.rs · rc36_rb249_001 — Open PDF help from the PDF citation and quote previews. Exercise pressing F1 in Cite this page… opens Read an EPUB.

Change — Open PDF help from the PDF citation and quote previews. Route PDF previews to read-a-pdf, which is now registered at src/help.rs:35-35.

### C · RB249-002 · Minor · Describe the PDF quote action in the View menu

src/app/overlays/menu.rs:7 — about_row

Failure case — When a writer selects Quote into draft… while reading a PDF, the status line says the command previews an EPUB passage and contextual help opens Read an EPUB. The updated reference already describes both formats. Use a format-neutral description and choose the help topic for the open reader.

First regression — src/app/overlays/menu.rs · rc36_rb249_002 — Describe the PDF quote action in the View menu. Exercise when a writer selects Quote into draft… while reading a PDF, the status line says the command previews an EPUB passage and contextual help opens Read an EPUB.

Change — Describe the PDF quote action in the View menu. Use a format-neutral description and choose the help topic for the open reader.

### A · CR251-007 · Minor · Open EPUB help from the Outline edit form

src/app/read/epub_capture.rs:295 — edit_epub_source / help_context

Failure case — With Edit Brain note open on Outline, F1 does not open read-an-epub. help_context routes to that topic only on the Read desk. The Shift-E form lives on Outline, so F1 opens the topic for the current focus instead, which does not explain the note, quote, or Shift-R retarget. Add a help_context branch for an open epub_edit form that returns "read-an-epub". Gate it with target_os = "linux" as the existing EPUB branch is. help_context takes &self, but epub_edit() takes &mut self and the field is private to outline.rs. Add a read-only check in outline.rs. CLAUDE.md requires a new box to have an entry in help_context.

First regression — src/app/read/epub_capture.rs · rc36_cr251_007 — Open EPUB help from the Outline edit form. Exercise with Edit Brain note open on Outline, F1 does not open read-an-epub.

Change — Open EPUB help from the Outline edit form. Add a help_context branch for an open epub_edit form that returns "read-an-epub".

### B · CR253-007 · Minor · Show export help when the export prompt is active

src/app/overlays/help.rs:36 — help_context

Failure case — If a writer opens this prompt from Connections and presses F1, WrOS opens Connections help. The prompt preserves the underlying panel, and help_context checks that panel before selecting Outline notes. Prioritize the active export modal in help_context and return outline-notes. Keep the existing Connections topic when no export modal is active.

First regression — src/app/overlays/help.rs · rc36_cr253_007 — Show export help when the export prompt is active. Exercise if a writer opens this prompt from Connections and presses F1, WrOS opens Connections help.

Change — Check the export modal before Connections in help_context.

### C · CR253-021 · Minor · Update the File menu help for Read

assets/help/27-the-menu.md — File menu

Failure case — Writers in Read no longer find Compile to Markdown or MLA 9 paper details… in File, but assets/help/27-the-menu.md:27-29 still lists both without that exception. Tell readers to use Ctrl-K or switch views. Also add the Outline beside Write route to the Export Markdown… entry in the menu and feature topics.

First regression — Manual check rc36_cr253_021 in assets/help/27-the-menu.md against the live action — Update the File menu help for Read.

Change — Document Read omissions for Compile and MLA, Ctrl-K alternatives and side Outline export.

### A · CR249-020 · Minor · Tell writers to return to Library before reviewing drops

assets/help/27-the-menu.md — document or test block

Failure case — “While in read” includes an open PDF or EPUB, but the action rejects both and says “Return to Library before reviewing drops.”. Say “from Library in read.” Also say that WrOS checks the Drive folder only when Google Drive is connected.

First regression — Manual check rc36_cr249_020 in assets/help/27-the-menu.md against the live action — Tell writers to return to Library before reviewing drops.

Change — Tell writers to return to Library before reviewing drops. Say “from Library in read.” Also say that WrOS checks the Drive folder only when Google Drive is connected.

## Boundaries and checks

Exercise menu and palette, cancel and failure with a dirty reader. F1 must follow the frontmost quote or source form. Use existing accessors or add a read-only predicate.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Your projects (26) and Writing (03). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. Assigned help — assets/help/27-the-menu.md. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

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

