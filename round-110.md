# WrOS, Neon round 110: EPUB Brain marks and retargeting from Outline

New branch `neon/epub-marks-r110` from `sprint/epub-capture` (fetch first; it is at `27e7e3f`: round
107's EPUB capture, cherry-picked onto `development` after the PDF reader #249 merged as `fce3134`).
Before you push, check that nobody else has pushed `neon/epub-marks-r110`; never force-push. Push that
branch when done; open no PR and merge
nothing (the coordinator assembles). Put the report in `neon-r110/NEON_REPORT.md` with `logs/`.

## Context

WrOS is in the RC36 development sprint. Read `AGENTS.md`, `CLAUDE.md`, the Brain design's
"Reading and Review" EPUB bullet (`docs/superpowers/specs/2026-12-11-brain-outliner-design.md` on
`sprint/brain-build` if missing here), "Source references for Brain" in
`docs/superpowers/specs/2026-12-11-pdf-reader-and-library-design.md`, and how the PDF reader shows
Brain marks and handles Shift-E and Shift-R from Outline. Round 107 added EPUB capture:
`crates/grimoire-brain/src/epub_reference.rs`, the `epub_references` projection,
`src/app/read/epub_capture.rs`, `src/app/read/reader/capture.rs`, and Shift-O Open source.

Other workers run at the same time on Brain files (round 108: `bounded_store/connections.rs`,
`schema.rs`, `queries.rs` and the Outline connection UI; round 111: `open_at`, `prime_view`,
`refresh_view`, `append` and `advance_projection` in `bounded_store.rs`); stay inside your files.
The PDF reader is now on `development` as merged, including its reattach change: reattach refuses a
selection it can't save. Match that behaviour for EPUB retargeting.

## Your work

1. **Marks in the EPUB reader.** Reader marks and Brain source links derive from the same capture
   and its lifecycle: show saved highlights and note points from `epub_references` for the open
   edition and exact hash, in the graphical session and in the console (text or another
   non-colour cue). Removing a placement leaves the mark; deleting the note hides it and restoring
   brings it back. A mark whose span no longer validates is not drawn in the wrong place; offer the
   saved quote instead. Selecting a mark offers to open its note in Outline.
2. **Shift-E and Shift-R on an EPUB note in Outline.** Today they take the PDF path. Make Shift-E
   open the EPUB capture form to edit labels and the note without moving the target, and Shift-R
   start an explicit, previewed retarget that keeps the old target until Enter, as Shift-O then `n`
   already does.
3. **Quoted text never makes cards** in the PDF capture either, if the PDF path still derives cards
   from card syntax in a quote: check `src/app/read/pdf/capture.rs` and the PDF save path, and fix
   it the same way as EPUB (`create_linked_note(.., derive_cards: false)` for the quote) without
   changing the PDF record format or version.

## Your files

`src/app/read/epub.rs`, `src/app/read/epub_capture.rs`, `src/app/read/reader.rs`,
`src/app/read/reader/*`, `src/app/read/pdf/capture.rs` (item 3 only),
`crates/grimoire-brain/src/epub_reference.rs`, the EPUB and PDF capture paths in
`crates/grimoire-brain/src/bounded_store.rs` (no other change there), `crates/grimoire-brain/tests/epub_capture.rs`,
`src/ui_tests/epub_capture.rs`, a small hook in `src/app/outline.rs` for Shift-E/Shift-R routing,
`assets/help/40-read-an-epub.md`, `assets/help/24-every-key.md` if a key changes, `CHANGELOG.md`.

## Tests

Red then green: a saved highlight shows as a mark after reopening at another width; delete hides
it, restore shows it, removing one placement keeps it; a changed text projection with no unique
match draws no mark and offers the quote; Shift-E edits labels without moving the target;
Shift-R previews and keeps the old target until Enter; a PDF quote containing `::` makes no card.

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/*`, the PDF
helper process and sandbox (`src/pdf_reader/worker.rs`, `protocol.rs`, `sandbox.rs`), the PDF and
EPUB record formats and versions, `flake.lock`, CI workflows, new crates, `Cargo.lock` unless
unavoidable, `crates/grimoire-brain/src/graph/`. Saved data must never be lost or silently
rewritten, and rc35 must still read what this writes.

## Checks and delivery

`cargo fmt --all`; `cargo clippy -p grimoire-brain -p grimoire-tui --all-targets --locked -- -D warnings`;
`cargo test -p grimoire-brain --locked` and again with `--features runtime`; `cargo test -p grimoire-tui --locked`
(known sandbox-only failures: 7 lexicon, 10 prose, 2 unreadable-file tests as root,
`colour_process::preview_expires_while_its_parent_is_stopped_and_pipe_loss_ends_the_colour_owner`
(also fails on plain development), 5 `compositor_warmth` tests without `wayland-scanner`, and
`app::read::pdf::page::tests::stale_and_retired_tile_replies...`, which can flake in parallel and
passes alone). PDFium-gated tests need `WROS_PDFIUM_LIB`; say
if it was missing. `NEON_REPORT.md`: what you built, tests, files touched, notes for the
integrator. No credentials. Do not call `mcp__hearthbot__` tools; push only your own `neon/*`
branch.
