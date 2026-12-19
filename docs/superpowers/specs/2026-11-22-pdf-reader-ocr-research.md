# PDF reader and OCR for WrOS

The research draft and four underlying notes support PDFium for the page reader and Tesseract for local OCR. This synthesis records the choices, their limits and what the HP Stream must still prove. It also feeds the [reader design](2026-11-22-brain-library-review-design.md#reader-stage-4). No timings below were measured on that laptop.

## Rendering and extraction

| Option | What it gives WrOS | Decision |
|---|---|---|
| PDFium via pdfium-render | Character Unicode, boxes, positions, rotation and mapping-error information, plus page rasterization and selection rectangles | Use in a small helper with pinned Rust bindings and a matching Nix library. |
| hayro | Permissively licensed Rust renderer. Text extraction requires more work and has unresolved Unicode cases in the researched release. | Benchmark as a fallback candidate. |
| pdf_oxide | Permissively licensed character extraction and reading-order options | Compare extraction results. |
| Poppler utilities | Mature raster and text output | Run as separate benchmark/debug processes only. |

Prefer PDFium because selection, reflow and durable highlights need characters tied to page coordinates. A bounded helper owns PDFium and communicates over a narrow pipe protocol. Give it memory, output and per-page time limits, and restart it after failure. Pass the exact Nix library path and smoke-test the symbols in the packaged build. A cargo build alone cannot prove the dynamic library matches the binding. [PDFium text API](https://pdfium.googlesource.com/pdfium/+/refs/heads/main/public/fpdf_text.h) · [pdfium-render](https://github.com/ajrcarey/pdfium-render) · [hayro](https://github.com/LaurenzV/hayro) · [pdf_oxide](https://github.com/yfedoseev/pdf_oxide)

Composite the page bitmap, selection and menus before native DRM presentation. Cover resize, VT recovery, keyboard pan/zoom and a text fallback. A 1,366 × 1,768 page takes about 9.7 MB RGBA or 2.4 MB grayscale before caches and renderer overhead. Budget RAM and disk in bytes, prefetch nearby pages, and render visible tiles at high zoom. Keep console, wgpu and Cage/Foot usable as text first. Measure Foot sixel before adding that path. Limit linked code to compatible licences. Keep Poppler as a debug subprocess, with MuPDF permitted only as a separate research cross-check under the same licensing rule.

## Text and durable highlights

Keep a versioned canonical text layer in PDFium character order, excluding out-of-crop characters and recording generated characters separately. Normalize Unicode, whitespace and soft hyphens with an offset-to-character-and-box map. Where a visual word gap needs a synthesized separator, record its adjacent characters. Keep reading order as a separate projection. Prefer valid structure tags, then geometry-based lines, blocks and column cuts. Repeated margin text can be skipped during reflow. Preserve footnotes and use placeholders that jump to figures, tables and equations. Exercise ligatures, multi-column papers, CID fonts, vertical Chinese and wide glyphs. [PDFMiner layout analysis](https://pdfminersix.readthedocs.io/en/latest/topic/converting_pdf_to_text.html) · [PDFium text API](https://pdfium.googlesource.com/pdfium/+/refs/heads/main/public/fpdf_text.h)

Persist a document fingerprint, page index and printed label, page size and rotation, rectangles in unrotated PDF space, normalized exact quote with surrounding context, and page-relative code-point range. Record anchor, normalization and text-layer versions. Use SHA-256 for exact identity. Optional trailer IDs, page count, geometry, text hashes and image hashes help classify changed files. Keep large comparison manifests and caches outside Loro. Anchors retain the small identifying signals needed to detect a missing or ambiguous target. [W3C selectors](https://www.w3.org/TR/annotation-model/) · [Hypothesis PDF anchoring](https://github.com/hypothesis/client/blob/main/src/annotator/anchoring/pdf.ts)

Keep the stored rectangles for an unchanged file. Where geometry and visual evidence confirm the same pages with a changed OCR layer, re-read the quote from the old rectangles and flag material mismatch. Where content or pagination changes, look for a unique match using quote, context and page alignment. Require both a minimum score and a margin over competing matches. Show uncertain matches as orphaned with the old quote and a way to reattach. Store successful changes as a new anchor revision. Region highlights on scans are usable before OCR. WrOS never needs to rewrite the original PDF to attach them.

## OCR and Chinese

Use Tesseract CLI with pinned language models. Start with English and Simplified/Traditional Chinese, including vertical models for appropriate pages. Isolate the parser, cap jobs and give each worker one thread. Prefer one low-priority worker. Permit two while idle on AC only if thermal and foreground latency checks pass. Promote the current page and the next three. Persist a page only after its sidecar is complete and validated, and resume by checking which sidecars are missing. Cancel or pause promptly and keep the original file intact. [Tesseract CLI and language selection](https://tesseract-ocr.github.io/tessdoc/Command-Line-Usage.html)

Store per-page hOCR or TSV, normalized boxes and a manifest keyed by PDF hash, page, DPI, languages and engine/model versions. Sidecars, layout, tiles and queue state are rebuildable. Keep them local in the content-hash-keyed cache. Store the selected quote, rectangles, layer ID and annotation itself in Loro. A Windows PC can supply sidecars in the same validated format. Verify document identity, pixel-to-PDF transform and bounds on import. Higher-quality OCR that cannot be regenerated may be kept as an explicit export by the owner.

The draft's 1–2.5 hour estimate for a 300-page English scan is an extrapolation. Actual throughput, heat and language accuracy are open. Compare standard tessdata with fast and best models. Test PP-OCRv5 mobile through ONNX Runtime only after proving the installed binary runs on the HP Stream's CPU and fits the memory budget. Keep PC offload available for difficult Chinese scans. Test ocrs as an English-only comparison. [PaddleOCR models](https://www.paddleocr.ai/latest/en/version3.x/algorithm/PP-OCRv5/PP-OCRv5.html) · [ONNX Runtime builds](https://onnxruntime.ai/docs/build/inferencing.html) · [ocrs](https://github.com/robertknight/ocrs)

## HP Stream measurement record

Use LaTeX papers, Word PDFs, JBIG2 and CCITT scans, Chinese CID-font PDFs, and hand-checked horizontal and vertical English/Chinese pages. Record the exact files or content hashes, package versions, settings, elapsed time, peak RSS and relevant output checks. Run cold and warm cases on the actual eMMC. Stage 3 prepares the kit and records the measured values. Hardware results are pending.

| # | Measure on the HP Stream |
|---|---|
| 1 | CPU SKU, instruction flags, RAM and storage. |
| 2 | PDFium library build and matching Rust feature, successful binding and a packaged render/extract smoke test. (sandbox evidence below; laptop pending) |
| 3 | Cold helper start, dynamic library load and first-page time. |
| 4 | Warm fit-width PDFium, hayro and Poppler CLI render time and RSS, including grayscale and RGBA where offered. |
| 5 | Extractor time and correctness on accents, ligatures, columns, Chinese CID fonts and vertical text for PDFium, hayro and pdf_oxide. (sandbox evidence below; laptop pending) |
| 6 | Native composition, blit and page flip latency during scroll with highlights and overlays. |
| 7 | Tesseract seconds per page, whole-job peak RSS and character error rate at 200/300 dpi, for English and Simplified/Traditional Chinese, fast/best and vertical where relevant, with one and two workers. |
| 8 | Sustained 30-minute OCR, CPU temperature, clock and foreground input latency. |
| 9 | ONNX Runtime instruction compatibility, PP-OCRv5 mobile time and peak RSS, with accuracy alongside Tesseract. |
| 10 | ocrs English page time, peak RSS and accuracy. |
| 11 | Unifont wide Hanzi layout, selection and wrapping in reflowed cells. |
| 12 | Foot sixel fit-width encode/presentation time and memory. |

## Sandbox evidence (December 2026)

Measured on December 8 and 9, 2026 in a 2-vCPU, 7 GiB RAM x86_64 Linux sandbox, not on the HP Stream. Library timings are medians of 5 warm in-process runs after 1 warmup in a fresh process per case (`VmHWM`); CLI and cold-start rows are medians of 5 fresh processes measured through `pdf-bakeoff measure-cli` (`wait4`). Versions: WrOS pinned `nixpkgs` (`dd3cfcaf`) `pkgs.pdfium` `8110` (`158.0.8110.1`), `pdfium-render 0.9.7`, `hayro 0.10.0`, `pdf_oxide 0.3.78`, Poppler `26.11.0`, and pinned Rust `1.100.1`. Fixtures and ground truth live in [pdf-fixtures/](pdf-fixtures/README.md); the standalone benchmark harness and recorded JSON results live in [tools/pdf-bakeoff/](../../../tools/pdf-bakeoff/README.md).

Following review of the harness, measurement fixes updated the numbers below: dropping the warmup raster before the timed render loop lowered PDFium and `hayro` peak RSS by one page (~4–10 MiB at 1366 px and ~40 MiB at 2732 px), restricting `hayro`'s vertical-column rule to vertical writing runs (and consecutive single-glyph upright CJK columns such as fixture 05) keeps stacked horizontal Latin lines separated while holding fixture 05 `CER_norm` at `0.0000` (stacked horizontal CJK lines of one glyph each at the same x can still be joined; rc37's extractor must decide visual writing direction from structure tags or glyph layout, not from font writing mode alone, since fixture 05 places upright glyphs vertically with a horizontal-mode font, and must not use this benchmark heuristic), measuring Poppler through `pdf-bakeoff measure-cli` removed the Python driver from `wait4` (~1 MiB lower Poppler RSS), and PDFium cold-start per process was added alongside the labeled Poppler CLI rows with `-` as the cold render output path so cold timing excludes raster writes. None of these changes alter the recommendation or implementation rules.

### Packaging (row 2)

| Component | Version | Licence | Closure / build notes |
|---|---|---|---|
| `pkgs.pdfium` (nixpkgs) | `8110` (`158.0.8110.1`) | Apache-2.0 AND BSD-3-Clause AND MIT | Built from source (`pdf_enable_v8 = false`), cached on `cache.nixos.org`. `4.9 MiB` NAR (`libpdfium.so` is `5.1 MB`), `138.1 MiB` total closure (33 shared desktop/system paths). |
| `pdfium-render` | `0.9.7` | MIT OR Apache-2.0 | Builds on Rust `1.100.1`. Use `default-features = false, features = ["pdfium_7881", "thread_safe"]`. Dynamic smoke test against the Nix store `libpdfium.so` passed (`520` chars and boxes on fixture 01). |
| `hayro` | `0.10.0` | Apache-2.0 OR MIT | Pure Rust, builds on Rust `1.100.1` with no extra system libraries. Renderer only; no built-in text extraction or reading order. |
| `pdf_oxide` | `0.3.78` | MIT OR Apache-2.0 | Pure Rust (default features), builds on Rust `1.100.1` with no extra system libraries. Text and character boxes only; no page renderer. |

### Text extraction (row 5)

Character error rate (`CER_norm`) is Levenshtein distance over ground-truth length after collapsing whitespace runs. PDFium soft-hyphen `U+0002` markers were counted raw against it.

| Engine | 01 LaTeX 1-col | 02 LaTeX 2-col | 03 LibreOffice | 04 ZH-Hans CID | 05 ZH-Hant Vert | 06 Rotated 90 | Char boxes | Median / RSS |
|---|---|---|---|---|---|---|---|---|
| PDFium (`text.chars()`, warm) | `0.0078` | `0.0019` | `0.0000` | `0.0077` | `0.0000` | `0.0000` | Yes (`loose_bounds`) | `0.50–2.37 ms` / `15.5–16.7 MiB` |
| PDFium (`text.chars()`, cold process) | `0.0078` | `0.0019` | `0.0000` | `0.0077` | `0.0000` | `0.0000` | Yes (`loose_bounds`) | `6.71–9.66 ms` / `16.1–18.9 MiB` (includes start-up) |
| PDFium (`text.all()`, warm) | `0.0078` | `0.0019` | `0.0000` | `0.0077` | `0.0159` | `0.1187` | Yes | `0.53–2.44 ms` / `15.5–16.3 MiB` |
| `pdf_oxide` (warm) | `0.0039` | `0.0000` | `0.0000` | `0.0308` | `0.0317` | `0.7156` | Yes (`extract_chars`) | `0.40–1.88 ms` / `10.5–11.9 MiB` |
| `hayro` (custom device, warm) | `0.0977` | `0.0998` | `0.1585` | `0.6538` | `0.0000` | `0.0750` | Low-level glyph affine | `0.17–1.25 ms` / `8.5–8.9 MiB` |
| `pdftotext` (Poppler CLI, includes start-up) | `0.0078` | `0.0490` | `0.0000` | `0.0077` | `1.6190` | `0.0000` | CLI `-bbox` only | `8.89–10.29 ms` / `17.3–17.8 MiB` |

PDFium with `text.chars()` was the only engine to handle all six fixtures cleanly: ligatures (`fi`, `fl`, `ffi`) expanded to letters, accents stayed intact, two columns stayed separated, vertical Traditional Chinese kept top-to-bottom right-to-left order, and the 90-degree rotated page extracted without loss. Even in a fresh process per page (including `libpdfium.so` load), PDFium `text.chars()` (`6.71–9.66 ms`) matched or beat `pdftotext` (`8.89–10.29 ms`). `pdf_oxide` scrambled the rotated page (`0.7156` CER) and dropped spaces at CJK/Latin transitions. `pdftotext` merged the two column headings and read vertical Chinese horizontally across columns.

### Rendering and robustness

Page 1 rendered at fit-width `1366 px` across all six fixtures and at `2732 px` (2x zoom) on fixture 01, plus three damaged copies of fixture 01 (truncated to half, corrupted `startxref` offset, deleted `/Contents` stream) with a 10-second timeout per subprocess.

| Engine / mode | 1366 px median | 1366 px peak RSS | 2732 px (01) | Quality vs `pdftoppm -gray` | Damaged PDFs (3 cases) |
|---|---|---|---|---|---|
| PDFium RGBA (`BGRA` reversed, warm) | `5.46–12.99 ms` (`5.5–12.9 ms` CJK) | `26.2–36.8 MiB` | `58.70 ms` / `97.3 MiB` | MAD `0.597–0.934`, `0.485–0.848%` > 32 | Clean error / recovered / blank white; 0 crashes |
| PDFium RGBA (cold process, includes start-up, no disk write) | `14.01–23.92 ms` | `26.3–36.9 MiB` | `64.09 ms` / `97.3 MiB` | Same raster as warm PDFium RGBA | Same as above |
| PDFium native gray (`Gray`, warm) | `2.15–5.63 ms` (broken) | `18.6–24.0 MiB` | `SIGTRAP` crash (signal 5) | Blank text (draws vector rules only) | Not usable |
| `hayro` RGBA (only mode, warm) | `5.78–13.40 ms` (`10.2–13.4 ms` CJK) | `19.6–30.7 MiB` | `63.09 ms` / `91.7 MiB` | MAD `0.320–0.704`, `0.353–0.688%` > 32 | Clean error / recovered / blank white; 0 crashes |
| `pdftoppm` gray (CLI, includes start-up, ref) | `13.93–19.37 ms` | `20.1–22.7 MiB` | `33.39 ms` / `37.8 MiB` | Reference (`1366x1932`, `1366x966`) | Clean error / recovered / blank white; 0 crashes |

Side-by-side visual checks on fixtures 01, 04, 05 and 06 showed crisp Latin, CJK, vertical Traditional Chinese and rotated text in both PDFium RGBA and `hayro` RGBA, with sub-1% edge-hinting differences from `pdftoppm`. Neither engine saves enough RAM (`~5–6 MiB` apart at both 1x and 2x zoom) to justify splitting extraction and rendering across two engines.

### Implementation rules for rc37

1. Pin `pdfium-render = { version = "0.9.7", default-features = false, features = ["pdfium_7881", "thread_safe"] }`. `default-features = false` is required because the default `pdfium_latest` feature (`pdfium_8179` in `0.9.7`) conflicts with `pdfium_7881` at compile time (`E0428` duplicate `FPDF_OBJECT_*` definitions). Disabling `thread_safe` segfaults `doc.pages().get(0)` against nixpkgs `pdfium-8110`; `pdfium_7881` is the highest flag `<= 8110`.
2. Extract text via `page.text()?.chars()`, never `page.text()?.all()`. In `0.9.7`, `.all()` passes rotated `page_size()` to `FPDFText_GetBoundedText` in unrotated coordinates and clips rotated pages. Avoid mixing raw `FPDFText_GetText` with per-character logic, because `FPDFText_GetText` emits `U+FFFE` at line-break hyphens where `text.chars()` (`FPDFText_GetUnicode`) emits `U+0002`.
3. Do not unconditionally strip `U+0002` (STX). On `07-hard-hyphen-break.pdf`, PDFium emits the same `U+0002` (with `is_hyphen() == true`, `is_generated() == false`, a hyphen glyph box at the right margin, and no line break) for both soft-hyphenated words (`interna-` / `tionalization`) and real hyphenated compounds broken at a line end (`well-` / `known`); only mid-line hyphens (`self-contained`, `read-only`) remain `U+002D` with `is_hyphen() == false`. Stripping `U+0002` turns `well-known` into `wellknown`. Keep the marker (or `is_hyphen()` flag), its glyph box, and the line-break boundary in the canonical text layer so rc37 can decide how search, copy, and reflow treat line-break hyphens.
4. Never use `PdfBitmapFormat::Gray` on `pdfium-8110`. Render into `PdfBitmapFormat::BGRA` (with `set_reverse_byte_order(true)` for RGBA and optional `use_grayscale_rendering(true)`), then downsample to 1-byte grayscale in Rust if storing a compact cache.
5. Tile or viewport-clip at 2x+ zoom. Full-page `2732x3864` RGBA peaks near `97 MiB` RSS; rendering only the visible `1366x768` viewport tile keeps zoom memory low on the HP Stream.

### Still open for the HP Stream

Rows 1, 3, 4 (on-device hardware timings), and 6 through 12 remain open and require the HP Stream laptop. Rows 2 and 5 still need confirmation on the packaged laptop image, including cold helper startup on eMMC.

Build basic extraction first for selection and the console. The first complete PDF milestone adds native page images, marks and the full anchor schema. Add resumable OCR and geometry re-anchoring next. Add full reflow, then qualify text-based re-anchoring across file revisions and any optional display or OCR engine.
