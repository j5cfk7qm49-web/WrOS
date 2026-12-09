# WrOS, Neon round 48: two last points on PR #217

Back to `neon/pdf-evidence` (PR #217). Your round 46 patch is applied as `7a555e98`; start from there. CI is green. CodeRabbit's re-review
left two points, both small. Check each yourself first, as before.

1. **Cold render timing includes the raster write (`run_render_bakeoff.py` ~144).** Each cold
   trial writes the whole raster (42,225,792 bytes at 2732 px) before the process exits, while
   warm timing excludes the write and `pdftoppm` writes to null. You noted this in round 46.
   Pass `-` as the cold command's output path (`write_render_output()` already accepts it),
   keep the warm render's saved raster for the quality comparison, and re-measure the cold
   rows.
2. **The vertical-text fix can join horizontal lines (`src/main.rs` ~97).** Two glyphs with the
   same x on baselines 12 pt apart (`dx=0`, `dy=12`, size 10) now come out as `AA` instead of
   `A\nA`. Limit the exception to vertical writing: use the glyph run's writing mode or
   orientation if hayro exposes it, otherwise the text matrix's rotation. Add a small test for
   both cases (stacked horizontal lines keep their break, fixture 05 stays at CER 0) and
   re-score the fixtures.

Update the changed numbers in the research doc's evidence section, `tools/pdf-bakeoff/README.md`
and the two results JSON files. Say in the report whether any rule or the recommendation
changes.

## Checks and return

`bash ../neon-prompts/neon-check.sh . gates`. `git format-patch 7a555e98`, and `WrOS-Neon-result-r48.zip` with the patch, `NEON_REPORT.md` (one section per
point: measured, changed, old and new numbers) and `neon-checks/gates.log`. Offer it as a
download here and paste `NEON_REPORT.md` in the chat.
