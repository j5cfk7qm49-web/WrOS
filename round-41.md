# WrOS, Neon round 41: PDF text extraction bake-off (for rc37)

Round 40 landed: your two commits are PR #216 ("Make the Rust checks fit small build machines"),
the shipped drvPaths matched yours exactly when I checked them in NixOS-WSL, and GitHub CI is
running it now. Thank you.

rc37 is the PDF reader for PDFs with text. Read `docs/superpowers/specs/2026-11-22-pdf-reader-ocr-research.md`
(on `development`) first: it picks PDFium (through `pdfium-render`) for the reader, with hayro and
pdf_oxide as candidates to compare, and its measurement table is still empty. Rows 2 and 5 don't
need the owner's laptop. This round fills them in, so the rc37 design starts from evidence.

This is research. Don't change the WrOS repository. Work in a scratch folder of your own
(`~/pdf-bakeoff`), with a throwaway Cargo project. Keep to your Nix setup from `NEON_SETUP.md`;
garbage-collect first if you need room (round 40 showed the store can't hold everything at once).

## 1. Packaging (research row 2)

- On the NixOS branch WrOS uses (the `nixpkgs` input in `flake.lock` on `development`), is there a
  PDFium library package? Name it, its version, licence and closure size (`nix path-info -S`).
  If nixpkgs has none, say what the alternatives are (for example prebuilt `pdfium-binaries`
  fetched with a hash) and what each would mean for an offline, reproducible build.
- The newest `pdfium-render` that works with that PDFium (which feature flag matches its version).
- The newest releases of `hayro` and `pdf_oxide`: versions, licences, and whether they build with
  the Rust WrOS pins (1.100.1) without unusual system libraries.
- Write a 30-line smoke test that loads PDFium dynamically from the exact Nix store path and
  extracts page 1's text, and say whether it ran.

## 2. Test PDFs

Make the fixtures yourself, so their licence is clear and they can live in WrOS's tests later.
Use tools from nixpkgs (a small TeX Live scheme with `xeCJK` or `ctex`, LibreOffice headless, or
Typst; pick whatever fits your disk). Keep each under 200 KB and write down how you made it:

1. A one-column LaTeX paper with accents (é, ñ, ü), ligatures (fi, fl, ffi), a soft-hyphenated
   line break, and two footnotes.
2. A two-column paper (LaTeX `twocolumn`) where the right column's first line must not merge
   with the left column's.
3. A Word-style document from LibreOffice (a heading, a bulleted list, a table with three columns).
4. Simplified Chinese horizontal text in a CID font, mixed with a few English words.
5. Traditional Chinese vertical text (top to bottom, right to left), if your tools can make it;
   if not, say so and skip it.
6. A rotated page (90°) with ordinary English text.

For each fixture, write the exact expected text (the ground truth) by hand in a `.txt`.

## 3. Bake-off (research row 5)

For PDFium (via pdfium-render), hayro and pdf_oxide, and `pdftotext` from Poppler as a reference:
extract each fixture's text, and score it against the ground truth. Report per tool and fixture:
character error rate (edit distance / length), whether ligatures came out as letters, whether
columns stayed apart, reading order for vertical text, whether the soft hyphen was joined, and
whether each character's box/position is available from the API (needed for highlights). Also
time and peak RSS per fixture (warm, 5 runs, median), noting this is your sandbox, not the laptop.

## Return

`WrOS-Neon-result-r41.zip` with `NEON_REPORT.md` (sections 1–3 with tables, and a short
recommendation: does the evidence still favour PDFium, and what would change your mind), the
fixtures with their ground truth and how each was made, and the bake-off code. Offer it as a
download here and paste `NEON_REPORT.md` in the chat.
