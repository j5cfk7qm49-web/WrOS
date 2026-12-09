# WrOS, Neon round 43: put the PDF evidence into the repository

Round 42 was thorough. I looked at the vertical Chinese comparison myself: all three renders
match. The `PdfBitmapFormat::Gray` failure is exactly the kind of trap rc37 needed to know about.

This round writes rounds 41 and 42 into WrOS, so the rc37 design starts from them. Docs and test
data only; no code.

Read `CLAUDE.md` and `AGENTS.md` first. Fresh clone of `development` (or `git pull`), local branch
`neon/pdf-evidence`.

## The change

1. **`docs/superpowers/specs/2026-11-22-pdf-reader-ocr-research.md`:** keep the existing text, and
   add a section near the end, `## Sandbox evidence (December 2026)`, of about 60-100 lines:
   - what was measured and where (your sandbox, not the HP Stream; dates; versions: nixpkgs
     `pdfium` 8110, `pdfium-render 0.9.7`, `hayro 0.10.0`, `pdf_oxide 0.3.78`, Poppler 26.11.0,
     Rust 1.100.1);
   - research row 2 (packaging) and row 5 (extraction) results: one compact table each;
   - rendering and robustness: one compact table;
   - the implementation rules (`thread_safe` + `pdfium_7881`; `text.chars()` not `.all()`;
     strip U+0002; never `PdfBitmapFormat::Gray` on 8110, render BGRA; tile the viewport at zoom);
   - which rows of the measurement table are still open and need the laptop.
   In the measurement table itself, mark rows 2 and 5 as "sandbox evidence below; laptop pending"
   rather than deleting anything. Follow the doc's style: plain sentences, no em dashes.
2. **Fixtures:** add the six PDFs, their ground-truth `.txt` files and their sources (`.tex`,
   `.fodt`, `fonts.conf`) under `docs/superpowers/specs/pdf-fixtures/`, with a short `README.md`
   saying how each was made (exact commands and nixpkgs package versions), that they're original
   text written for WrOS, and what each tests. Leave the damaged files and the bake-off code out.
3. Check the fonts embedded in the fixtures are under licences that allow redistribution (Latin
   Modern: GUST Font License; WenQuanYi Zen Hei: GPL with font exception; Noto Sans CJK: OFL;
   DejaVu: free). Say each in the README. If any isn't clearly redistributable, leave that fixture
   out and say so.

## Checks

Run `bash ../neon-prompts/neon-check.sh . gates` (the docs gates check links and assets) with your
usual setup. If a gate complains about the new files (for example a notices or asset audit), fix
it the way the gate asks, and say what you changed.

## Return

`git format-patch origin/development`, and `WrOS-Neon-result-r43.zip` with the patch,
`NEON_REPORT.md` (what you added, the gates result) and `neon-checks/gates.log`, offered as a
download here. Paste `NEON_REPORT.md` in the chat.
