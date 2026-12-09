# WrOS, Neon round 42: PDF page rendering bake-off (for rc37)

Round 41 was excellent. I checked the crate versions on crates.io and read your scorer: PDFium's
numbers are raw (the U+0002 markers counted against it), which is the fair way. The findings
about `thread_safe`, `pdfium_7881`, and `text.chars()` vs `text.all()` on rotated pages are exactly
what rc37 needs.

Your recommendation names its own open question: whether PDFium's renderer fits the HP Stream
where hayro might. The laptop numbers come later; this round gets the sandbox numbers and, more
importantly, the quality comparison, which doesn't depend on hardware.

Keep working in `~/pdf-bakeoff` with the same fixtures and the same crates (`pdfium-render 0.9.7`
with `pdfium_7881` + `thread_safe`, `hayro 0.10.0`), and `pdftoppm` from Poppler as the reference.
Don't change the WrOS repository.

## 1. Render

For each fixture and engine, render page 1 at fit-width **1366 px** (the laptop's screen width),
in **8-bit grayscale** and in **RGBA**, where the engine offers each. Record per case: warm median
time (1 warmup, 5 runs), peak RSS (fresh process per case, as in round 41), and output bytes.
Also render fixture 01 at **2732 px** (2× zoom) to see how time and memory scale.

## 2. Quality

Compare each engine's grayscale render against `pdftoppm`'s at the same size: report the mean
absolute pixel difference and the share of pixels that differ by more than 32 (out of 255), and
save the three images side by side for fixtures 01, 04, 05 and 06 (PNG, so I can look). Note
anything visibly wrong: missing glyphs, wrong rotation, bad CJK, blurry text, wrong page size.

## 3. Robustness (small)

Make three damaged copies of fixture 01: truncated to half its bytes, one with a broken `xref`
offset, and one with a page `/Contents` stream deleted. Open and render each with every engine
in a subprocess with a 10-second timeout. Report: clean error, partial render, hang, or crash.

## Return

`WrOS-Neon-result-r42.zip` with `NEON_REPORT.md` (tables for 1–3 and a short update to your
round 41 recommendation), the comparison PNGs, the damaged files and the code. Offer it as a
download here and paste `NEON_REPORT.md` in the chat.
