# The pages

45 pages: 37 real ones and 8 that I made. No scan is in this branch; the links lead to them, and `scripts/prepare_pages.py` turns the files into the pages that were read. The true text of 22 pages is in `truth/`.

**Why they are free to use:** every real page was printed before 1930, so it is in the public domain in the United States. The authors named here also died more than 70 years ago. Three of the collections add a free licence of their own.

## Real pages

| Page | What it shows | Work | File |
|---|---|---|---|
| en-01, 02, 03, 04, 22, 23 | clean print; footnotes; Greek; 22 is a table of readings | L. Campbell, *Sophocles* II, 1881 | [A], `cu31924087948174_` 0010, 0036, 0038, 0041, 0023, 0014 |
| en-05, 06, 07, 08, 24 | worn print; footnotes in two columns; 08 is an index in two columns | H. Furneaux, *The Annals of Tacitus* I, 1896 | [A], `annalsoftacitusp00taci_` 0010, 0044, 0035, 0697, 0014 |
| la-04 | Latin, notes in two columns, line numbers | the same | [A], `annalsoftacitusp00taci_0358` |
| en-09, 10, 11 | footnotes, notes in the margin; 11 is a table of contents | R. C. Jebb, *Sophocles: the Ajax*, 1896 | [A], `sophoclesplaysa05campgoog_` 0018, 0035, 0012 |
| en-25 | start of a chapter, footnotes, Greek | the same | [B], `sophoclesplaysa05campgoog_0014` |
| de-06 | clean German print | F. W. Schneidewin, *Sophokles* I, 1853 | [B], `sophokle1v3soph_0011` |
| la-05 | Latin | C. A. Lobeck, *Sophoclis Aiax*, 1835 | [B], `bsb10234118_0012` |
| en-12, 13 | clean, and the same book at half the size | R. Lovelace, *Lucasta*, ed. W. C. Hazlitt, 1864 | [C], `prog/lucasta.047.jpg`, `lucasta.150.jpg` |
| en-17 | blackletter, dark photo | *The Three English Brothers* (Sherley), 1607 | [C], `prog/brothers.150.jpg` |
| en-20 | a picture with two lines under it | F. H. Burnett, *The Cozy Lion*, 1907 | [C], `prog/lion-page.00010.jpg` |
| la-01 | two columns, very small old type | C. a Lapide, *Commentaria*, 17th century | [C], `prog/lapide.052.100.jpg` |
| la-02 | two columns, red and black, big first letters | a breviary, 16th or 17th century | [C], `prog/breviar.38.150.jpg` |
| la-03 | long s | Zanotti, *Opuscula*, 18th century | [C], `prog/zanotti-78.jpg` |
| fr-01 | bent page, dark photo, long s | F. R. de La Guérinière, *École de cavalerie*, 18th century | [C], `prog/cavalerie.29.jpg` |
| en-14 | grey paper, big heading | K. Marx, F. Engels, *Manifesto of the Communist Party*, an old English printing | [D], `communist_manifesto`, 0015 |
| en-15, 16 | phone photos of an open book, bent lines; 15 is upright only after turning | F. M. Farmer, *Boston Cooking-School Cook Book* | [D], `page_dewarp`, a and b |
| en-18 | 17th-century verse, ink through the paper | from the DIBCO 2011 set, *PR3* | [D], `DIBCO11-machine_printed` |
| en-19 | faded ink, cut off at the right | the same set, *PR8* | [D], `DIBCO11-machine_printed` |
| en-21 | a title with a picture | *Indian Ferns*, 19th century | [D], `indian-ferns` |
| de-01, 05 | Fraktur, old umlauts | I. Kant, *Was ist Aufklärung?*, 1784 | [D], `kant_aufklaerung_1784`, 0020 and 0017 |
| de-02 | worn Fraktur | *Pembrock, Punctirkunst*, 1766, Public Domain Mark of the Staatsbibliothek zu Berlin | [D], `pembroke_werke_1766`, 0010 |
| de-03 | newspaper, two columns | *Der Herold*, 1839 | [D], `scribo-test` |
| de-04 | Fraktur verse | *Die Grenzboten*, 19th century | [D], `grenzboten-test` |

- **[A]** <https://github.com/AjaxMultiCommentary/GT-commentaries-layout>, `data/images`, CC BY 4.0
- **[B]** <https://github.com/AjaxMultiCommentary/GT-commentaries-OCR>, `data/*/imgs`, CC BY 4.0
- **[C]** <https://github.com/DanBloomberg/leptonica>, `prog`, a free licence like BSD
- **[D]** <https://github.com/OCR-D/assets>, `data`

Where a year or a title isn't exact, the page doesn't give it, and I went by the type and the collection's own name for it.

## Chinese pages that I made

No real Chinese scan was in reach from this machine, so these eight are set in book fonts and then worn: turned, bent, darkened at one side, blurred, spotted, with the next page showing through. **They are kinder than real scans.** `scripts/make_chinese.py` makes them again.

| Page | What it shows | Text |
|---|---|---|
| zh-01, 02 | simplified, clean and bad | Lu Xun, *Kong Yiji*, 1919 (died 1936) |
| zh-03 | simplified, two columns and a footnote | the same |
| zh-04 | traditional | Tao Yuanming, *Peach Blossom Spring*, about 421 |
| zh-05, 06 | traditional, vertical, clean and bad | the same |
| zh-07 | traditional, vertical, with rules and small notes in double lines, like a woodblock print | *Analects*, book 1, with short notes that I wrote |
| zh-08 | simplified with English words and numbers | my own two sentences |

## Where the true text comes from

- **Chinese:** the text that the pages were made from.
- **de-01, 05:** the checked text of the OCR-D project.
- **en-10, 25, de-06, la-05:** the checked lines of [B], put in order and compared with the page. I corrected them where the page says something else (*Entwickelung des Ganges*, *Urheber*).
- **The other eight:** I started from one reader's text and corrected it against the page, line by line. A mistake of mine would favour that reader, Tesseract's fast model, a little.

## Scripts

`prepare_pages.py` and `make_chinese.py` make the pages, `run_tesseract.py` and `run_paddle.py` read them, and `groups.py`, `score.py` and `score_text.py` compare. `second_try.py` tests the choice by confidence. `no_avx.c` hides AVX from a program, so the speed is honest.
