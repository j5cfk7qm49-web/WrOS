# WrOS, Neon round 45: Quote into draft (EPUB reader, rc36)

A real feature this time. The EPUB reader is in draft PR #214
(https://github.com/j5cfk7qm49-web/WrOS/pull/214), branch `rc36/epub`, tip `95408e60`. Codex
built the reader, text selection and the locator logic. You build the last piece: the writer
selects words in a book, presses `q`, checks a preview, and the quote plus its citation land in
their draft as one Undo step.

Read `CLAUDE.md` and `AGENTS.md` first (the help rule matters here: every key and box goes in
the help in the same commit). Then read the design, which is the spec:
`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`, the section
"Quote into a draft and cite it" (items 1 to 5 and what follows), the "Selection and return" row
of the keys table, the "Quote and MLA 9" row of the checks table, and the mock-up with
`q Quote into draft` near the end.

## Branch

`git fetch origin rc36/epub`, then a local branch `neon/epub-quote` from `95408e60`. Codex may
push review fixes to `rc36/epub` meanwhile; don't merge them in, I'll rebase.

## What's already there (use it, don't rebuild it)

- Reader selection: `src/app/read/reader.rs` (`caret`, `selection`, `selection_key`, `v` starts
  a selection). Selection is a logical range of `LogicalPosition`s in one chapter.
- Locator suggestion: `crates/grimoire-core/src/epub/locator.rs`, `suggest_locator(package,
  chapter, start, end) -> SuggestedLocator` (`PrintedPage`, `Chapter`, `None`). Pure, tested.
- Marker text: `crates/grimoire-core/src/citations.rs`, `format_citation_with_locator(key,
  suppress_author, Option<&CiteLocator>)`. It writes `[@key, p. 42]`, or `[@key]` plus the
  `%%wros-locator v1 ...%%` note for chapters and literal labels. MLA export already reads both.
- Citing at the cursor: `src/app/overlays/sources/workflow.rs`. `Target` (in
  `sources/state.rs`) pins the Write pane, document, cursor and text fingerprint;
  `citation_target` revalidates it; `insert_citation` checks document claims and the disk
  snapshot, saves the source record to `sources.json`, then inserts. Reuse this path for the
  checks and the source record; add what the quote needs, don't fork a second copy.

## What to build

1. `q` in the reader with a selection opens **Quote into draft…**. Without a valid Write target,
   say so (put the writing cursor in Write first) and keep the selection. Up to 4 KiB of UTF-8,
   one spine item.
2. The preview box: the exact words in logical order (display wrapping and note badges
   stripped, meaningful breaks kept), the source (the edition's existing CSL-JSON record, shown
   before it's added or changed), the target project and document, inline quotation marks or a
   block quote, and the locator: the suggested type and value, which the writer can switch
   between Printed page / Chapter / No locator, edit or clear. Keep the "author named in my
   sentence" option (suppress author).
3. Confirm revalidates everything, saves the source record first, then inserts the quote and
   marker as **one** editor Undo step. On source-save failure the draft stays untouched. Escape
   literal Markdown in the quote, including anything that looks like a citation marker.
4. Help: add the quote preview to `40-read-an-epub.md` (Codex created it; check), `q` in
   `24-every-key.md` with a real `EVERY_KEY` row, the box in `help_context`, and any menu row
   in `27-the-menu.md`. CHANGELOG entry.

## Tests (the checks table's "Quote and MLA 9" row is the list)

Unit or UI tests for: a printed page, a range, a chapter, no locator, preview edit and clear,
author suppression, literal Markdown and fake-marker escaping, a stale target, a stale source,
source-save failure leaves the draft untouched, and one Undo removing quote and marker while the
source record stays. Then export through the MLA path and assert `(Rao 42)`, `(Rao, ch. 3)` and
`(Rao)`. Render the preview at 80x24 and 120x35. Don't add the GitHub VM test; I'll extend
`epub-reader` after review.

## Off limits

The reader, locator and citations logic beyond small hooks; the lock, start-up, updater and
anything under `nixos/`; `Cargo.lock` (no new crates). If the design and the code disagree, or
something needs a product decision, stop and say so in the report instead of choosing.

## Checks

`bash ../neon-prompts/neon-check.sh . rust` then `app` and `gates`, with GC between, as in your
NEON_SETUP. Report each result; if a known chroot-only failure appears, name it.

## Return

`git format-patch 95408e60`, and `WrOS-Neon-result-r45.zip` with the patches, `NEON_REPORT.md`
(what you built, file by file, each test and what it proves, check results, open questions) and
the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
