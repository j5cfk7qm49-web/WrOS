# WrOS, Neon round 138: one "Export Commonplace…" row (PR #254)

Base: branch `astra/r122` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `ad145740`
or later. Work on a local branch `neon/export-menu-r138`.

## What and why

PR #254 adds **Export WrOS library…** (a portable bundle of Commonplace) as a new File menu row.
With every optional File row showing (Export Markdown, Settle conflicts, Move writing history out,
MLA 9 paper details) that makes 13 rows, and bar menus hold at most 12, so
`ui_tests::every_menu_row_is_in_the_menu_help` fails ("File menu has 13 rows (most 12)").

The owner decided: **replace the File row "Export Markdown…" with one row "Export Commonplace…"**.
It opens a small two-choice box:

- **Markdown files**: starts the existing Export Markdown flow (the destination box that
  `Action::ExportBrainMarkdown` opens today), unchanged.
- **WrOS library bundle**: starts the existing Export WrOS library flow (the box
  `Action::ExportWrosLibrary` opens today), unchanged.

`Up`/`Down` move, `Enter` chooses, `Esc` closes the box and exports nothing. If the code base
already has a small chooser or list box (look in `src/app/overlays/`), reuse it rather than
building a new kind of box.

Details:

1. In `src/app/overlays/bar/mod.rs` (`Title::File`), the new row shows under exactly the
   condition "Export Markdown…" has today (Outline, read or Study showing, or the Commonplace side
   pane visible). Remove both the old "Export Markdown…" row and the separate
   "Export WrOS library…" row. The File menu must then never exceed 12 rows.
2. `Ctrl-K` (Find anything) keeps its two existing actions, **Export Markdown…** and
   **Export WrOS library…**, going straight to their boxes. Add **Export Commonplace…** there too
   only if every menu action must also be a palette action in this code base (check
   `src/palette.rs` and the tests).
3. `F1` in the new box opens the `outline-notes` topic (`help_context` in
   `src/app/overlays/help.rs`).
4. Nothing about either export changes: same defaults, same folders, same checks, same files
   written. No saved-format change of any kind.

## Help and docs (required, same commits)

This repo's `CLAUDE.md` rule applies: what the app can do, the help says. Plain, warm, short
sentences, no em dashes, menu paths with `›`.

- `assets/help/27-the-menu.md`, File group: replace the two entries (lines near 24 and 29) with
  one **Export Commonplace…** entry that says when it shows and what each choice does.
- `assets/help/43-outline-notes.md` (near lines 93 and 101) and `assets/help/22-on-disk.md`
  (near lines 93 and 97): change *File › Export Markdown…* to
  *File › Export Commonplace… › Markdown files*, and *File › Export WrOS library…* to
  *File › Export Commonplace… › WrOS library bundle*. Keep the `Ctrl-K` routes.
- `assets/help/24-every-key.md` and `docs/keyboard-reference.html`: add the new box's keys if the
  other boxes list theirs.
- Then `grep -rn "File › Export Markdown\|File › Export WrOS library" assets/help docs crates/grimoire-core/assets`
  must find nothing.

## Tests

- `every_menu_row_is_in_the_menu_help` passes (13 rows → at most 12 in its all-on state).
- New UI test `file_export_commonplace_offers_both_exports`: open File, choose
  **Export Commonplace…**, see both choices; choosing **Markdown files** opens the Export Markdown
  destination box, and choosing **WrOS library bundle** opens the Export WrOS library box.
- New UI test `export_commonplace_esc_closes_without_exporting`: `Esc` in the box closes it and
  writes nothing.
- `F1` in the box opens *Outline notes* (extend the existing help-context test if one lists
  boxes).
- All the help tests named in `CLAUDE.md` pass.

## Your files

`src/app/overlays/bar/mod.rs`, `src/app/overlays/menu.rs`, `src/app/overlays/mod.rs`,
`src/app/overlays/help.rs`, `src/app.rs` (the overlay and action enums only),
`src/app/outline/export_bundle.rs` and the Markdown export entry point only if the chooser needs to
call them, `src/palette.rs` only if item 2 requires it, `src/ui_tests.rs`, and the help/docs files
above. If the build truly needs another file, list it with the reason.

## Rules that always hold

- Never relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`, and the export logic itself
  (`crates/grimoire-brain/src/graph/markdown*`, the bundle writer).

## Checks

`cargo fmt --all --check` (check only); `cargo clippy -p grimoire-tui --all-targets -- -D warnings`;
`cargo test -p grimoire-tui --bin grimoire` (the whole bin, it holds the help tests);
`python3 -I tools/check-wros.py`.

`NEON_REPORT.md` opens with what changed for a writer (two or three sentences), then a table of
files changed and why, then each test and what it proves, then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b astra/r122`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build
with `-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/export-menu-r138` in small commits that each keep the build green. Then make
`WrOS-Neon-result-r138.zip` holding `NEON_REPORT.md` and the output of
`git format-patch astra/r122..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
