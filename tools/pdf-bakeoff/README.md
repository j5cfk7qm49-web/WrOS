# PDF bake-off tool (rc37)

Standalone benchmark and probe harness used to produce the sandbox measurements in `docs/superpowers/specs/2026-11-22-pdf-reader-ocr-research.md`. It has its own empty `[workspace]` table in `Cargo.toml` so it stays outside WrOS's root Cargo workspace and CI Rust checks.

## Prerequisites (pinned nixpkgs)

From WrOS's pinned `nixpkgs` (`dd3cfcafd3168dacca0c76edcb40f60247041ade` in `flake.lock`):

- `pdfium` (`8110` / `158.0.8110.1`)
- `poppler-utils` (`26.11.0`, provides `pdftotext` and `pdftoppm`)
- `rust-default` (`1.100.1`, from WrOS's `nix develop` shell)
- Python 3 with `numpy` and `pillow` (only needed for `run_render_bakeoff.py` quality metrics and comparison PNGs)

## Build

```sh
cd tools/pdf-bakeoff
cargo test
cargo build --release
```

## Run

Point `PDFIUM_LIB` at the Nix store `libpdfium.so` (or another `pdfium-8110` shared library):

```sh
NIXPKGS="github:NixOS/nixpkgs/dd3cfcafd3168dacca0c76edcb40f60247041ade"
PDFIUM_DIR=$(nix build --no-link --print-out-paths "${NIXPKGS}#pdfium")
POPPLER_DIR=$(nix build --no-link --print-out-paths "${NIXPKGS}#poppler-utils")
export PDFIUM_LIB="${PDFIUM_DIR}/lib/libpdfium.so"
export PATH="${POPPLER_DIR}/bin:${PATH}"
```

For extraction, pass fixture names without paths or extensions to `--only`. Keep engine directories and outputs free of links and separate from the reference files. The runner checks all selected fixtures before launching an engine.

Both Python runners default to a fresh private (`0700`) temporary directory created via `tempfile.mkdtemp()` and print its path at the end. If `--out` is passed and already exists, the runner refuses symlinks, non-directories, directories not owned by the current user, or directories with group/other permission bits set.

1. Dynamic-library smoke test:

```sh
./target/release/pdf-bakeoff smoke ../../docs/superpowers/specs/pdf-fixtures/01-latex-single.pdf
```

2. Round 41 text extraction bake-off (outputs `results.json` in a fresh `pdf-bakeoff-extract-*` temp dir by default; measures Poppler CLI and PDFium cold-start per process through `pdf-bakeoff measure-cli`):

```sh
python3 run_bakeoff.py
```

3. Round 42 page rendering, quality comparison, and damaged-PDF robustness bake-off (outputs `render_results.json` and comparison PNGs in a fresh `pdf-bakeoff-render-*` temp dir by default; cold-start trials pass `-` as the output path so timing excludes raster writes, while warm trials save the rasters used for quality comparison):

```sh
python3 run_render_bakeoff.py
```

4. Hyphen and marker probe (`text.chars()` vs raw `FPDFText_GetText`):

```sh
./target/release/pdf-bakeoff probe-hyphens ../../docs/superpowers/specs/pdf-fixtures/07-hard-hyphen-break.pdf
```

## Damaged PDFs (generated on the fly)

`run_render_bakeoff.py` synthesizes three damaged copies of `01-latex-single.pdf` inside its output directory (`damaged/`) rather than committing broken PDFs to the repository:

1. `01-truncated-half.pdf`: original bytes sliced to `len(orig) // 2`.
2. `01-broken-xref.pdf`: `startxref` offset overwritten with an invalid same-length offset (`099999`).
3. `01-deleted-contents.pdf`: the page `/Contents` stream object (`3 0 obj ... endobj`) overwritten with ASCII spaces so other object offsets stay intact.

## Recorded results

- `results/round41-extraction.json`: December 2026 sandbox extraction metrics across fixtures 01 through 06 (including PDFium cold-start per process).
- `results/round42-render.json`: December 2026 sandbox render timings, RSS, PDFium cold-start per process, grayscale quality vs `pdftoppm`, and damaged-PDF outcomes.
