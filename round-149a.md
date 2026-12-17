# WrOS, Neon round 149a: EPUB parsing

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r149`**:
`git fetch origin neon/sweep-r149 && git checkout -B neon/sweep-r149 origin/neon/sweep-r149`.
Stay inside the batch's file list (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r149a`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r149a.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r149..HEAD`. No credentials, and never ask for any.

## Batch A02-epub-parse · section A

**Codex Astra low for local logic and repository fixtures.** Ordinary. GitHub VMs — epub-reader.

Files — crates/grimoire-core/src/epub/archive.rs, crates/grimoire-core/src/epub/chapter.rs, crates/grimoire-core/src/epub/hostile_tests.rs, crates/grimoire-core/src/epub/package.rs, crates/grimoire-core/src/epub/xml.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Use tiny valid archives with adversarial comments and nested markup. Pair each accepted case with malformed input. Preserve XML and inflation limits.

Existing guards — attack_spine_self_reference_and_non_xhtml, limit_central_directory_bytes_under_and_over, limit_xhtml_item_bytes_under_and_over

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR214-007 · Minor · Do not reject a readable EPUB because of bytes in its ZIP comment

crates/grimoire-core/src/epub/archive.rs:226 — preflight_central_directory

Failure case — The scan at crates/grimoire-core/src/epub/archive.rs:244-259 accepts the last EOCD-shaped sequence whose comment length reaches EOF. If those bytes are inside the real ZIP comment, the central-directory check can reject that candidate without trying the actual record. Validate candidate structure before committing to the record. Keep candidate validation bounded and retain the split archive and ZIP64 checks.

First regression — crates/grimoire-core/src/epub/archive.rs · rc36_cr214_007 — Do not reject a readable EPUB because of bytes in its ZIP comment. Exercise the scan at crates/grimoire-core/src/epub/archive.rs:244-259 accepts the last EOCD-shaped sequence whose comment length reaches EOF.

Change — Do not reject a readable EPUB because of bytes in its ZIP comment. Validate candidate structure before committing to the record.

### A · CR214-016 · Minor · Do not mistake a central directory comment for a ZIP64 locator

crates/grimoire-core/src/epub/archive.rs:226 — preflight_central_directory

Failure case — A standard EPUB can fail to open when the last ZIP entry has a 20-byte comment that starts with the ZIP64 locator signature. At crates/grimoire-core/src/epub/archive.rs:264-269, the signature is enough to reject the archive, even if the directory ends at the EOCD and those bytes are part of the last entry’s comment. Check whether the candidate lies outside the validated classic directory before treating it as a locator. Keep rejecting ZIP64 sentinels and actual ZIP64 records.

First regression — crates/grimoire-core/src/epub/archive.rs · rc36_cr214_016 — Do not mistake a central directory comment for a ZIP64 locator. Exercise a standard EPUB can fail to open when the last ZIP entry has a 20-byte comment that starts with the ZIP64 locator signature.

Change — Do not mistake a central directory comment for a ZIP64 locator. Check whether the candidate lies outside the validated classic directory before treating it as a locator.

### A · CR214-018 · Minor · Keep table text when there are no data rows

crates/grimoire-core/src/epub/chapter.rs:1425 — finalize_table

Failure case — A table containing only <tr><th>High tide</th></tr> displays no text. finalize_table treats the row only as column labels and skips it. With no data rows, nothing renders those labels. Preserve the original cells as readable text when the table has only header rows. Keep using headers as labels when data rows exist.

First regression — crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_018 — Keep table text when there are no data rows. Exercise a table containing only <tr><th>High tide</th></tr> displays no text.

Change — Keep table text when there are no data rows. Preserve the original cells as readable text when the table has only header rows.

### A · CR214-019 · Minor · Expire row spans by physical row, even when a row is short

crates/grimoire-core/src/epub/chapter.rs:1538 — drain_rowspans

Failure case — If a cell in column 3 spans rows 1 and 2, and row 2 contains only a column-1 cell, the drain stops at column 2 and never ages the span. When row 3 reaches column 3, the expired cell is inserted again and displaces the actual column-3 value. Track span expiry by row index, independently of which columns the row visits.

First regression — crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_019 — Expire row spans by physical row, even when a row is short. Exercise if a cell in column 3 spans rows 1 and 2, and row 2 contains only a column-1 cell, the drain stops at column 2 and never ages the span.

Change — Expire row spans by physical row, even when a row is short. Track span expiry by row index, independently of which columns the row visits.

### A · CR214-017 · Minor · Keep the outer image and caption when figures are nested

crates/grimoire-core/src/epub/chapter.rs:354 — parse_in_archive_measured

Failure case — When a figure contains its own image and caption followed by another <figure>, the inner start replaces the outer state. The inner close consumes that state, so the outer close emits nothing. Keep figure state by opening depth so closing the child does not discard the parent. Preserve the current behavior for a standalone figure.

First regression — crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_017 — Keep the outer image and caption when figures are nested. Exercise when a figure contains its own image and caption followed by another <figure>, the inner start replaces the outer state.

Change — Keep the outer image and caption when figures are nested. Keep figure state by opening depth so closing the child does not discard the parent.

### A · CR214-008 · Minor · Keep ordered-list numbers when an item starts with a paragraph

crates/grimoire-core/src/epub/chapter.rs:354 — parse_in_archive_measured

Failure case — <ol start="3"><li><p>First</p></li></ol> displays “First” without 3.. The <li> creates a numbered block, but <p> flushes that block while it is empty and replaces it with a plain paragraph. Keep the list-item context through child paragraphs. Use the number for the first paragraph and preserve the item’s nesting for later paragraphs.

First regression — crates/grimoire-core/src/epub/chapter.rs · rc36_cr214_008 — Keep ordered-list numbers when an item starts with a paragraph. Exercise <ol start="3"><li><p>First</p></li></ol> displays “First” without 3.

Change — Keep ordered-list numbers when an item starts with a paragraph. Keep the list-item context through child paragraphs.

### A · CR214-020 · Trivial · Make the mixed-spine test detect a missing media-type check

crates/grimoire-core/src/epub/hostile_tests.rs:1512 — attack_spine_self_reference_and_non_xhtml

Failure case — The second entry contains text that is not XML. If someone removes the media-type check, the XML parser can still return Damaged, and this test will pass. Use a well-formed chapter body for the entry that declares the unsupported media type. Assert that the reader rejects the format, not the body.

First regression — crates/grimoire-core/src/epub/hostile_tests.rs · rc36_cr214_020 — Make the mixed-spine test detect a missing media-type check. Exercise the second entry contains text that is not XML.

Change — Make the mixed-spine test detect a missing media-type check. Use a well-formed chapter body for the entry that declares the unsupported media type.

### A · CR214-024 · Minor · Keep non-link group headings in Contents

crates/grimoire-core/src/epub/package.rs:832 — parse_epub3_nav

Failure case — An EPUB 3 Contents list can put a <span>Part I</span> above a nested list of chapter links. WrOS shows the indented links but drops “Part I” because crates/grimoire-core/src/epub/package.rs:858-864 captures only labels. Carry group labels through the package filter and render them as non-selectable headings. Otherwise, both the package filter and the reader will still drop them because they have no destination. Keep invalid link destinations out of the selectable rows.

First regression — crates/grimoire-core/src/epub/package.rs · rc36_cr214_024 — Keep non-link group headings in Contents. Exercise an EPUB 3 Contents list can put a <span>Part I</span> above a nested list of chapter links.

Change — Keep non-link group headings in Contents. Carry group labels through the package filter and render them as non-selectable headings.

### A · CR214-026 · Minor · Normalize each rights XML namespace once

crates/grimoire-core/src/epub/xml.rs:100 — namespace_is / rights parsing

Failure case — A slow rights document delays opening or importing the EPUB. crates/grimoire-core/src/epub/package.rs:609-625 checks the namespace of every start or empty element, even when the local name cannot signal DRM. The new comparison at crates/grimoire-core/src/epub/xml.rs:89-97 revalidates and unescapes the inherited URI each time. The document contains the URI once, but the parser can scan it once per element. Check the local name first and reuse the normalized value for the same namespace declaration. Keep numeric references working for ADEPT and font-obfuscation declarations.

First regression — crates/grimoire-core/src/epub/xml.rs · rc36_cr214_026 — Normalize each rights XML namespace once. Exercise a slow rights document delays opening or importing the EPUB.

Change — Normalize each rights XML namespace once. Check the local name first and reuse the normalized value for the same namespace declaration.

## Boundaries and checks

Use tiny valid archives with adversarial comments and nested markup. Pair each accepted case with malformed input. Preserve XML and inflation limits.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.
