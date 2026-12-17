# WrOS, Neon round 151c: last drop findings and the image-only label

Your round 151b is applied and pushed, thanks: MAJ-C-003 in particular reads well (sync link checked
in the hidden stage, no-replace rename). **Start from the current `origin/neon/sweep-r150`.**

Work down this queue (read `queue.md`; take as much as you can, package before you run low):

1. **The image-only label, the owner's call.** In the PDF import review (`src/catalogue/review.rs`,
   `src/app/read/pdf/review.rs`), the first three pages give an immediate *Image-only PDF · N pages ·
   no selectable text* label while the background check reads the rest. The owner wants the label to
   say the check is still going until it finishes: show **"Image-only so far · checking the rest…"**
   (or similar, short, no em dash) while the scan runs, the final *Image-only PDF* label only when the
   whole file was checked with no text, and the existing *text check did not finish* wording when the
   scan stopped early. A page with text still switches it to a normal PDF straight away. Add a test
   for each of the three states. Update `assets/help/42-read-a-pdf.md` where it describes the label
   (help rule: casual, plain, short sentences, no em dashes).
2. `CR249-058`, `RB249-004`, and the `CR249-035` follow-up you listed as left over in round 151b
   (their text is in `round-151.md` on this branch, under A08-drops). For RB249-004 (mouse hit
   targets), keep it to the drop inbox's own drawing and click code.

Your files: `src/catalogue/review.rs`, `src/app/read/pdf/review.rs`, `src/app/read/pdf/library.rs`,
`src/app/overlays/import/inbox.rs`, `src/app/overlays/import.rs`, `assets/help/42-read-a-pdf.md`.
Other Neon sessions have the Brain crate's `bounded_store/`, the editor and history files, and
`crates/grimoire-core/src/project.rs` and `timeline/`. Don't touch those.

**Saved formats:** add, remove or rename no field in any file WrOS saves. If a fix needs that, stop on
that finding and say so.

Building, tests, commit subjects and the report table follow `round-151.md`. Deliver
`WrOS-Neon-result-r151c.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r150..HEAD`; target dir `/tmp/target-r151c`. No credentials.
