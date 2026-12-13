# Round 110 report: EPUB Brain marks, Shift-E/Shift-R, PDF quotes make no cards

Branch `neon/epub-marks-r110`, cut from `sprint/epub-capture` at 27e7e3f as the
brief says. No PR, no merge. Logs are in `neon-r110/logs/`.

## What was built

1. **Marks in the EPUB reader.** The open book reads `epub_references` for its
   own edition and exact hash, and reads them again whenever the Brain store
   version changes (`ReadEpub::refresh_destination`, called on every read poll).
   A mark is drawn only where Open source would land: the exact saved words, or
   one unique quote-and-context match (`capture::place_mark`, built on the
   existing `resolve`). Marked text is underlined in the accent colour, and a
   `▌` bar in the margin marks its line, so the console has a non-colour cue.
   A place note marks its first grapheme. The status line says
   `1 Brain mark (m)`, `N not found here (m)`, or `N Brain marks in this book (m)`.
   Deleting the note hides the mark and restoring it brings it back; moving the
   note keeps it. A mark whose span no longer validates is not drawn; `m` opens
   **Brain marks**, which lists every saved note in reading order with its saved
   quote and note, says when one is not found exactly once, and goes to it
   with Enter (through the existing Open source path, so an unsure one opens the
   Recover panel and never guesses). `o` in the list, or with the caret or
   selection on a mark, opens the note selected in Outline under
   "Notes on <title>" (the work's backlinks).
2. **Shift-E / Shift-R on an EPUB note in Outline.** Outline now tries the EPUB
   record first for O, E and R, then the PDF one. Shift-E opens **Edit Brain
   note** (`EpubCaptureForm::for_existing`), which keeps target, locator and
   capture id and saves with `update_epub_capture`. Shift-R opens the book at
   the saved passage as a preview: the old mark shows, nothing is selected,
   and the old target stays until Enter (Esc keeps it). Retarget now refuses a
   selection it can't save with "This selection can't be saved as a highlight.
   Select other words, or press Esc to clear it and save the place only.", and
   waits while a selection is still being extended.
3. **PDF quotes never make cards.** `save_pdf_capture` and `update_pdf_capture`
   pass `derive_cards: false`. No change to the PDF record format or version.

## Tests (each seen failing first, then passing)

- `grimoire-brain` `tests/epub_capture.rs`:
  `a_pdf_quote_with_card_syntax_makes_no_card_either` (red: 1 card, green: 0).
- `src/ui_tests/epub_capture.rs`:
  - `saved_epub_marks_follow_their_note_and_open_it_in_outline`: mark after
    reopening at 80x24, underline and margin bar, only the saved paragraph of two
    identical ones, `m` list, `o` to Outline, move keeps it, delete hides it,
    restore shows it.
  - `a_mark_that_no_longer_fits_its_words_is_not_drawn_and_offers_its_quote`:
    changed projection with an ambiguous context draws no mark, status and list
    say so and show the quote, Enter goes to the Recover panel.
  - `shift_e_edits_an_epub_note_without_moving_its_target`.
  - `shift_r_previews_the_old_target_and_keeps_it_until_enter`.
  The four were run against the base with my code stashed: all four failed.
- `src/app/read/reader.rs`:
  `a_new_target_refuses_a_selection_it_cannot_save_and_keeps_the_old_one`
  (red with the old message, green with the refusal).
- The existing `epub_capture_opens_its_source_and_every_unsure_case_asks_the_writer`
  still passes.

## Checks (toolchain cargo/rustc 1.97.0 in the cloud sandbox, not the flake's)

- `cargo fmt --all -- --check`: clean.
- `cargo clippy -p grimoire-brain -p grimoire-tui --all-targets --locked -- -D warnings`:
  fails, but only in files this round doesn't touch: `tests/epub_pictures.rs`
  (13 `unwrap_used`), `tests/pdf_reader.rs` (12 `unwrap_used`) and
  `src/display/backend.rs:279` (`collapsible_match`). Likely lints of this newer
  toolchain; please confirm with the flake's pinned one. None in my files
  (see `clippy-keep-going.log`).
- `cargo test -p grimoire-brain --locked`: pass. With `--features runtime`: pass.
- `cargo test -p grimoire-tui --locked`: 1164 passed, 24 failed in the binary,
  plus 2 in `colour_process`. All are the known sandbox ones: 7 lexicon, 10 prose,
  2 unreadable-file as root, 5 `compositor_warmth`, and in `colour_process`
  `preview_expires_…` plus `oversized_or_unrelated_commands_cannot_write_curves_or_request_power_actions`.
  That last one isn't on the brief's list, but it fails the same way at
  `tests/support/gamma.rs:38` (a missing file), so it looks like the same
  sandbox cause. The flaky PDF tile test passed this run.
- `WROS_PDFIUM_LIB` was not set, so PDFium-gated tests didn't run.

## Files touched

`src/app/read/reader.rs`, `src/app/read/reader/marks.rs` (new),
`src/app/read/reader/capture.rs`, `src/app/read/epub.rs`,
`src/app/read/epub_capture.rs`, `src/app/outline.rs`,
`crates/grimoire-brain/src/bounded_store.rs` (PDF capture paths only),
`crates/grimoire-brain/tests/epub_capture.rs`, `src/ui_tests/epub_capture.rs`,
`assets/help/40-read-an-epub.md`, `assets/help/24-every-key.md`, `CHANGELOG.md`.
`src/app/read/pdf/capture.rs` needed no change: the app saves PDF captures only
through the two store calls above.

## Notes for the integrator

- `outline.rs` is a bit more than a small hook: an `epub_edit` slot on
  `Outline` (field and two inits), paste and key routing to it, a draw branch,
  the O/E/R routing that tries EPUB then PDF, and three `CommonplaceDesk`
  helpers (`epub_edit`, `reload_outline`, `show_linked_note`) so the EPUB code
  can stay in `epub_capture.rs`. No connection UI or query code was touched.
- Not in my file list, so left for you: one line in `assets/help/42-read-a-pdf.md`
  saying a PDF quote never makes study cards, even when it looks like card
  syntax; and `python3 -I tools/generate-keyboard-reference.py` for the new
  EPUB keys (`m`, `o`, Shift-E, Shift-R).
- `sprint/epub-capture` moved to b4e837f after my base (help 42 and the keyboard
  reference only). No overlap with these files.
- "Removing a placement" is tested with `move_note`, since this base has no
  multi-placement yet. Marks follow `epub_references`, so once placements land,
  a note with any visible placement should keep its row and its mark.
- Record formats, versions and the projection schema are unchanged, so rc35
  reads what this writes as before. Nothing in rounds 108 or 111's areas was
  touched.
