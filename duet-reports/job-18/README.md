DUET REPORT 18

# Reading scanned books on the laptop (RC38)

**My pick: build RC38 on Tesseract, and make PP-OCRv5 mobile an extra that the writer can download for Chinese books.** Tesseract is small, quick and nearly right on ordinary English print. On Chinese that is worn or set like an old book it fails, and PP-OCRv5 doesn't.

I read 45 pages (37 real scans, 8 Chinese pages that I made) and scored 22 of them against a true text. **[pages.md](pages.md)** lists them with links and why each is free to use.

## What I measured

Errors per hundred characters, then seconds for a page on **one thread**. **All speeds are from my cloud machine (Xeon, 2.1 GHz) with AVX hidden, not from the HP Stream, which will be slower.**

| Pages | Tesseract fast | standard | best | PP-OCRv5 mobile |
|---|---|---|---|---|
| Clean print, Latin letters (9) | 2.9 / 1.8 s | 1.8 / 3.0 s | 1.7 / 4.9 s | 2.9 / 11.9 s |
| Fraktur of 1784 (2) | 9.6 / 2.1 s | the same file | 7.5 / 3.3 s | 42.6 / 9.0 s |
| Faded, or ink showing through (2) | 7.5 / 0.3 s | 7.9 / 0.5 s | 4.8 / 0.6 s | 10.5 / 4.5 s |
| Phone photo with bent lines (1) | 26.6 / 2.2 s | 27.3 / 3.9 s | 25.1 / 5.2 s | 45.5 / 8.5 s |
| Chinese, clean (5) | 5.7 / 1.3 s | 4.7 / 1.5 s | 6.0 / 3.8 s | **1.7** / 6.4 s |
| Chinese, bad (2) | nothing usable | nothing usable | nothing usable | **3.6** / 6.5 s |
| the same, second way of reading | 27.0 / 1.3 s | 15.0 / 1.5 s | not tried | |
| Chinese like a woodblock print (1) | nothing | nothing | nothing | 24.8 / 5.2 s |
| **Highest memory** | 96 MB | 223 MB | 169 MB | 735 MB |

- **Second way of reading:** Tesseract can judge dark and light for each part of the page (`thresholding_method=2`). It saves dark pages and spoils some good ones. Tesseract's own confidence tells the two apart: read again when it is low, and keep the surer text. That chose right on all but three of 44 readings.
- **PP-OCRv5:** 95 of 100 characters of the woodblock page are right, and its errors there are mostly the order of the small notes. Making pages smaller first (1,400 pixels on the long side) halves its time and takes 468 MB, but bad Chinese pages go from 3.6 to 14.2 errors.
- **PP-OCRv6 small** (June 2026) was a little better on clean pages and worse on vertical ones.
- **`ocrs`: not measured.** Its two model files are on a server that this machine can't reach. The program itself starts.

**Without AVX,** tested with QEMU's `-cpu Westmere`, where a small AVX program stops at once: Tesseract 5.5.4 reads a page, ONNX Runtime 1.27.1 (nixpkgs) and 1.32.0 (PyPI) load and run the PP-OCRv5 model, and `ocrs` 0.14.0 prints its help. Without AVX, Tesseract takes a third to a half longer, and PP-OCRv5 about twice as long.

## Running text

`scripts/page_text.py` uses only places and sizes, with no dictionary and no guessing model. I made its rules on these same pages, so expect a little less on others.

| Step | Result with Tesseract |
|---|---|
| Lines to paragraphs | works: 52 of 57 paragraphs start where they should |
| Words cut at the line end | works: of about 80 joined, one lost a hyphen it needed (`one-half`) |
| Columns | works, also for notes in two columns under one wide text |
| Vertical Chinese | works with PP-OCRv5, column by column from the right |
| Page headers and numbers | 18 to 20 of 27; a chapter title that ends in a number looks the same |
| Footnotes | all 10 pages that have them, but 5 or 6 other pages lost text to it: photos, old print, a contents page |
| Tables, contents, indexes | don't work: the words are there, the shape is gone |
| Pictures, bent lines of a photo | don't work: pictures give stray letters, and a bent page has to be flattened first |

**Safe without asking:** paragraphs, columns and cut words, with a mark where a hyphen went. **Not safe on one page alone:** headers and footnotes. A whole book helps, because a header comes back on every second page. Until then, set them apart and never drop them.

## The programs

| | Tesseract | `ocrs` | PP-OCRv5 on ONNX Runtime |
|---|---|---|---|
| Licence | Apache 2.0, models too | MIT or Apache; **models CC BY-SA 4.0** | Apache 2.0, runtime MIT |
| Alive | 5.5.4 in October 2026, 17 security fixes | 0.14.0 in November 2026, one author, "early preview" | PaddleOCR 3.7.0 in June 2026, a company's project |
| Size | 5 MB (89 MB with all it needs) | 52 MB, models not measured | 59 MB (310 MB with all nixpkgs adds) |
| Models | English 4, 23 or 15 MB; Chinese standard 109 MB for all four | Latin letters only | 22 MB for everything |
| nixpkgs | yes, with the standard models | yes, without models | runtime yes; models only inside `rapidocr` 3.9.2 |

17 security fixes in one release mean that Tesseract should run shut in, as the research paper already asks.

## How I'd build it

1. **Tesseract 5.5.4,** one page at a time, one thread, low priority. Fast models for Latin letters, standard ones for Chinese, and the second way of reading when confidence is low.
2. **Keep** each page's words, places and confidence beside the book, with the name of the program and model. Then a better reader can do single pages again.
3. **Mark** words with low confidence in the text, and offer the picture of the page beside them.
4. **PP-OCRv5** behind the same door, with pages up to 2,000 pixels, downloaded only when the writer picks Chinese.

## What would change my mind

- **On the laptop** PP-OCRv5 takes over a minute for a page, or leaves too little memory for writing. Then Chinese books go to a stronger computer.
- **On real Chinese scans** Tesseract's standard model stays under 5 errors. Then the extra isn't worth it. If PP-OCRv5 goes over 10, neither is ready. Its makers give it 72 of 100 for traditional and 58 for ancient text, on harder samples than mine.
- **`ocrs`** beats Tesseract's fast model on English.

## For the owner to choose

1. **Chinese:** an extra download (my pick), built in, or Tesseract alone for RC38?
2. **Headers and footnotes:** set apart but kept (my pick), or taken out?
3. **Unsure words:** marked faintly in the text (my pick), or only on request?

## Not checked

- The HP Stream: its speed, heat and battery.
- `ocrs`, for want of its models.
- **Real Chinese scans.** No collection of them was in reach, so I made eight pages and wore them. Real ones will be worse for both programs.
- The PP-OCRv5 files come from the PyPI package `onnxocr-ppocrv5` 0.0.25 and not from its makers. A build for WrOS should take the makers' own.
- The true text of eight English pages started from Tesseract's fast model and was corrected by eye. That may favour it slightly.
