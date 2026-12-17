# WrOS, Neon round 147b: citations and source keys

This is the second wave of the rc36 minor-bug sweep. The batch below was written by Astra (a separate
reviewer) after a full scan of WrOS. It says "Codex Astra" in places: the owner has since given
these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub VMs or
pushes: the coordinator does that.

**Start from the current `origin/neon/sweep-r147`**:
`git fetch origin neon/sweep-r147 && git checkout -B neon/sweep-r147 origin/neon/sweep-r147`.
Other Neon sessions work on the same branch at the same time, on other files, so stay inside the
batch's file list (plus the help topic a fix needs).

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies, no change to anything saved on disk.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`.**

**Building:** the sandbox disk is shared with other Neon sessions. `grimoire-core` is small, so do run its tests: `cargo test -j2 -p grimoire-core` with `CARGO_TARGET_DIR=/tmp/target-r147b`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix. Then type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings` (no test binary link), `cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete your target dir before you package.

Deliver `WrOS-Neon-result-r147b.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, failure before the fix (as run, or as expected if you couldn't link), checks run) and
`git format-patch origin/neon/sweep-r147..HEAD`. No credentials, and never ask for any.

## Batch A17-references


**Codex Astra low for local logic and repository fixtures.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-core/src/citations.rs, crates/grimoire-core/src/citations/mla.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Exercise MLA with editor only, suppressed and normal author, page and no page. Reject embedded controls before trimming while retaining valid comma lists.

Existing guards — authorless_citation_keeps_its_title_when_author_is_suppressed, a_locator_stays_with_its_own_citation_when_an_earlier_one_holds_a_private_note, literal_page_labels_round_trip_even_with_markdown_punctuation

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### A · CR210-002 · Minor · Editor-only sources lose their title when the author is suppressed

crates/grimoire-core/src/citations/mla.rs:127 — suppress_names

Failure case — For a book with a title and an editor but no author, MLA puts the editor in the author slot, and the title is not rendered there (assets/csl/modern-language-association.csl:255-270). When Author named in my sentence is selected, the suppression path removes the editor name. No title replaces it. If the source has no year, the citation is dropped entirely. The changelog says citations keep the title of an unattributed source, so this case contradicts the documented behavior. Fix the suppressed path so that an editor-only source still shows its title, with and without a page. Add a test beside authorless_citation_keeps_its_title_when_author_is_suppressed that uses a book with a title and an editor and no author.

First regression — crates/grimoire-core/src/citations/mla.rs · rc36_cr210_002 — Editor-only sources lose their title when the author is suppressed. Exercise for a book with a title and an editor but no author, MLA puts the editor in the author slot, and the title is not rendered there (assets/csl/modern-language-association.csl:255-270).

Change — Supply the title when suppression removes an editor-only attribution and preserve locator punctuation.

### C · CR214-015 · Minor · Reject multiline page labels before formatting a citation

crates/grimoire-core/src/citations.rs:294 — format_citation_with_locator / markers

Failure case — format_citation_with_locator accepts Page("1,\n2") and returns a marker that markers rejects. valid_page trims each list item, but the scanner stops at the embedded newline. Validate the label before choosing legacy page syntax. Keep "1, 2" valid. The quote preview already rejects control characters, so this failure is limited to callers of the core formatter.

First regression — crates/grimoire-core/src/citations.rs · rc36_cr214_015 — Reject multiline page labels before formatting a citation. Exercise format_citation_with_locator accepts Page("1,\n2") and returns a marker that markers rejects.

Change — Reject multiline page labels before formatting a citation. Validate the label before choosing legacy page syntax.

## Boundaries and checks

Exercise MLA with editor only, suppressed and normal author, page and no page. Reject embedded controls before trimming while retaining valid comma lists.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Read an EPUB (40), Read a PDF (42) and Library entry points in Every key (24). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

## Batch A10-import-keys


**Codex Astra medium.** Ordinary. Needs key stability across two import flows. GitHub VMs — none. Offline unit coverage.

Files — crates/grimoire-core/src/sources.rs

Review together — Cover holes, preexisting source-2, explicit later IDs, invalid records and colliding sanitized IDs. Preserve notes and identical-record handling. Keep imports_bibtex_macros_and_creators_and_reports_unmapped_fields green. Leave edition matching and suggested_key alone.

Help — Performance only. Check Library and project Sources wording. No key, menu or saved format changes.

### RISK-A-001 · Major · real

src/app/read.rs:589 ReadDesk::save_prompt and overlays/sources/input.rs:497 call sources.rs:377 import_preview synchronously. A CSL-JSON array of 20,000 distinct short book titles with type book and no id fits under 4 MiB. Every key starts at source and retries suffixes from 2. About 200 million map probes and repeated string allocations block input before preview.

First regression — crates/grimoire-core/src/sources.rs · preview_probes_scale_with_unnamed_records — instrument candidate probes under cfg(test), import the 20,000-record fixture above and assert fewer than 100,000 probes and source through source-20000 in input order.

Change — Track the next unused suffix per normalized stem locally during preview. Always check the bare key and skip occupied candidates. Advance only over occupied or successfully inserted keys.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Performance only. Check Library and project Sources wording. No key, menu or saved format changes. Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors2.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

