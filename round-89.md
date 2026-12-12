# WrOS, Neon round 89: PDF reader session 6, File PDFs and audio readably

New branch `neon/pdf-filing` from `neon/base-pdf` (fetch first; it is at `d18092c3`). Deliver a zip named
`WrOS-Neon-result-r89`.

## Context

WrOS is in a development sprint: build the reading, writing and study features, fix only major
functional problems, and leave edge-case polish for later. The owner approved the PDF reader design:
`docs/superpowers/specs/2026-12-11-pdf-reader-and-library-design.md` (on your base branch). Read it,
`AGENTS.md` and `CLAUDE.md` (the help rule: every change a writer can see updates the in-app help in
the same commit) first.

Sessions 1 and 2 are on your base: the sandboxed PDFium helper (`src/pdf_reader/`,
`src/bin/wros-pdf-reader.rs`) and opening PDFs with page navigation in the terminal
(`src/app/read/pdf.rs`). **Five other Neon rounds are building sessions 3 to 8 at the same time from
this same base**, and Codex will merge all six afterwards. So stay inside your own files and keep
hooks into shared files small and clearly marked; that is what makes the merge easy.

## Your session: row 6 of the design's "Build order" table

Build it as the design describes, with the tests that row names.

- **Yours:** `crates/grimoire-brain/src/library.rs`, `library/epub.rs`, `bounded_store/epub.rs`, a new WrOS-owned shared filing module, and Library preview hooks in `src/app/read/` (new file `src/app/read/pdf/library.rs` if needed).
- **Leave alone (other rounds own them):** the reader screens in `src/app/read/pdf.rs` beyond a small hook, page rendering, metadata lookup, the import overlay.
- **Off limits for everyone:** the lock and sign-in, the installer, the updater, anything run as
  root, `flake.lock`, CI workflows. Do not add crates; `Cargo.lock` changes only if unavoidable,
  and say why.

If a shared help topic needs a line (`24-every-key.md`, `27-the-menu.md`, the PDF topic), add only
your lines, in their own paragraph or table rows.

## PDFium for tests

The packaged build uses nixpkgs `pkgs.pdfium` (build 8110). If you have no Nix, download the
matching Linux `pdfium-binaries` release (chromium/7881 or nearest) for local testing only, point
`WROS_PDFIUM_LIB` at its `libpdfium.so`, and do not change the packaging.

## Checks

`cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and
`cargo test --workspace --locked` (or at least the `grimoire-tui` and `grimoire-brain` suites if the
whole workspace cannot build in your sandbox; say which). Put logs in the zip.

## Deliver

A zip named `WrOS-Neon-result-r89` with `patches/` (`git format-patch` from `d18092c3`), `logs/`, and
`NEON_REPORT.md`: what you built, test counts, every shared file you touched and why, choices where
the design was silent, and anything the integrator must know. No credentials, nothing pushed.
