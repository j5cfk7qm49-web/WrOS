# WrOS, Neon round 46: second review of PR #217 (the bake-off tool)

Back to `neon/pdf-evidence` (PR #217), tip `fdf0379f` (your round 44 commit applied as is). CI is
green. CodeRabbit and Greptile reviewed `tools/pdf-bakeoff/` and found method problems. None of
them should change the recommendation, but they change numbers rc37 will lean on, so fix them
and re-measure. As before, check each claim yourself; if a measurement disagrees with a
reviewer, keep what you measured and say so.

## The points (six comments, five problems)

1. **Warmup raster kept alive (both reviewers, `src/main.rs` around lines 503-508).**
   `cmd_render` keeps `first.raw_bytes` alive through the timed loop, so peak RSS includes an
   extra page (about 40 MiB at 2732x3864). Keep only the scalar metadata from the warmup, write
   and drop its pixels before the timed loop.
2. **Poppler's RSS includes the Python driver (`run_bakeoff.py` ~75, render runner ~85).** On
   Linux, `wait4()`'s `ru_maxrss` can include the child's image before `execv()`, which is the
   Python process (and NumPy/Pillow in the render runner). Measure Poppler through a minimal
   already-exec'd launcher (for example `/usr/bin/time -v` or a tiny C or Rust launcher that
   reads its child's `VmHWM`), or prove with a test that the current number isn't inflated.
3. **Poppler time includes process start-up (research doc ~line 55).** The table compares a
   fresh `pdftotext`/`pdftoppm` process against warm in-process calls. Label the boundary in
   the doc's tables (for example "CLI, includes start-up"), and if it's cheap, also report
   PDFium cold-start per process so the comparison has a fair counterpart.
4. **hayro's vertical text is split into lines (`src/main.rs` ~96).** On fixture 05 adjacent
   vertical glyphs 14 pt apart trip the newline heuristic, inflating hayro's CER to 0.9206 even
   though its CJK order is exact. Make the line grouping vertical-aware (keep horizontal
   behaviour as is) and re-score.
5. **Predictable `/tmp` output directories (Greptile, `run_bakeoff.py` ~179 and the render
   runner).** Default to a fresh private directory (`tempfile.mkdtemp()`), or refuse an existing
   directory that isn't owned by the current user with mode 0700.

## Then

Re-run rounds 41 and 42 with the fixed tool, replace `results/round41-extraction.json` and
`results/round42-render.json`, and update every number in the research doc's evidence section
and in `tools/pdf-bakeoff/README.md` that changed. Say in the doc which numbers changed and why
in one or two sentences. If any rule or the recommendation changes, say so plainly in the report.

## Checks and return

`bash ../neon-prompts/neon-check.sh . gates`. `git format-patch fdf0379f`, and
`WrOS-Neon-result-r46.zip` with the patches, `NEON_REPORT.md` (one section per point: measured,
changed, old and new numbers) and `neon-checks/gates.log`. Offer it as a download here and
paste `NEON_REPORT.md` in the chat.
