# PDF reader test fixtures

Seven small (< 200 KB) PDFs, their hand-written ground-truth `.txt` files, and their source files under `sources/`. All text in these fixtures is original and written for WrOS tests.

## Fixtures

| Fixture | Size | What it tests |
|---|---|---|
| `01-latex-single.pdf` | 120.5 KB | One-column LaTeX with accents (`café`, `résumé`, `über`, `niño`), ligatures (`fi`, `fl`, `ffi`), two soft-hyphenated line breaks (`microtypography`, `narrow`), and two footnotes. |
| `02-latex-twocolumn.pdf` | 53.3 KB | Two-column LaTeX (`twocolumn`) where the right column's first line must not merge with the left column's heading or text. |
| `03-libreoffice-word.pdf` | 27.0 KB | Word-style document with a heading, a 3-item bulleted list, and a 3-column table. |
| `04-zh-hans-cid.pdf` | 19.1 KB | Simplified Chinese horizontal text in a CID TrueType font (`Identity-H`), mixed with English words and digits. |
| `05-zh-hant-vertical.pdf` | 22.6 KB | Traditional Chinese vertical text (3 columns, top to bottom, right to left). |
| `06-rotated-90.pdf` | 53.2 KB | Single A4 page rotated 90 degrees clockwise via the PDF `/Rotate` entry, with ordinary English text. |
| `07-hard-hyphen-break.pdf` | 52.1 KB | One-column LaTeX with a real hyphenated compound breaking at the end of a line (`well-` / `known`), mid-line real hyphens (`self-contained`, `read-only`), and a soft-hyphenated line break (`interna-` / `tionalization`). |

## How each was built

All fixtures were generated using packages from WrOS's pinned `nixpkgs` (`dd3cfcafd3168dacca0c76edcb40f60247041ade` in `flake.lock`):

- `texliveSmall` (`2025-r78234-final-env`, `pdflatex` / `xelatex`)
- `libreoffice` (`26.8.3.1`)
- `wqy_zenhei` (`0.9.45`)
- `noto-fonts-cjk-sans` (`2.004`)
- `dejavu_fonts` (bundled with LibreOffice)

Commands (run from `docs/superpowers/specs/pdf-fixtures/`):

```sh
pdflatex -interaction=nonstopmode -output-directory=. sources/01-latex-single.tex
pdflatex -interaction=nonstopmode -output-directory=. sources/02-latex-twocolumn.tex
libreoffice --headless --convert-to pdf --outdir . sources/03-libreoffice-word.fodt
FONTCONFIG_FILE=sources/fonts.conf xelatex -interaction=nonstopmode -output-directory=. sources/04-zh-hans-cid.tex
FONTCONFIG_FILE=sources/fonts.conf libreoffice --headless --convert-to pdf --outdir . sources/05-zh-hant-vertical.fodt
pdflatex -interaction=nonstopmode -output-directory=. sources/06-rotated-90.tex
pdflatex -interaction=nonstopmode -output-directory=. sources/07-hard-hyphen-break.tex
```

For `04-zh-hans-cid.tex` (which selects `WenQuanYi Zen Hei` by Fontconfig family name) and `05-zh-hant-vertical.fodt`, `sources/fonts.conf` is the single place that points Fontconfig at the nixpkgs `wqy_zenhei` and `noto-fonts-cjk-sans` font directories (update the Nix store paths in `sources/fonts.conf` if rebuilding against a newer `nixpkgs`).

## Embedded fonts and licences

Verified with `pdffonts` (`poppler-utils 26.11.0`); every embedded font allows redistribution:

| Fixture(s) | Embedded font(s) | Licence |
|---|---|---|
| `01`, `02`, `06`, `07` | `LMRoman{6,8,9,10,12}` (Latin Modern) | GUST Font License (GFL) |
| `03` | `DejaVuSans` | DejaVu Fonts License (Bitstream Vera / Arev, permissive free licence) |
| `04` | `WenQuanYiZenHei` (CID TrueType, `Identity-H`) | GPL-2.0-or-later with font embedding exception |
| `05` | `NotoSansCJKtc-Regular` (Noto Sans CJK TC) | SIL Open Font License 1.1 (OFL-1.1) |
