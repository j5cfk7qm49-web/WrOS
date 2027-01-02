# DUET REPORT — Job 30: the long runs once more

Start point: `claude/rc37-draft` at `b3c5de9b`.
Failing-tests / model-correction branch: `duet/long-runs-2`.
This report: `duet/report-30`. My half is `play_exports` and `play_writer`
2,400,000–4,000,000; the other session's half is in `part-2.md`.

## 7 real faults across the whole job

All 7 real faults, each with a failing test on `b3c5de9b`, are in **`part-2.md`**
(its table and "Where each one is"); 3 of them are in RC36 too. My own half
(`play_exports` to 400,000 and `play_writer` 2,400,000–4,000,000) turned up **no
app fault of its own**: the Rub family I first flagged (2602199, 3903375) is now
settled as **fault 5** in `part-2.md` — an app fault with a failing test written
by the other session. Everything else found in my ranges is **not** a real app
fault:

- `play_exports`: every faulty round is the export **check** being too strict,
  not the app; the exported files are correct and no words are lost. Six checker
  variants fixed and pushed (commits below); one (the footnote-marker slip,
  702607 / 363152) left **not settled**.
- `play_writer` and the app player: the six `play_writer` model-over-marking
  seeds and the four player-model seeds are **not** app faults (the model keeps a
  `*`/`•`/`#` the app's page correctly drops). `writer/model.rs` and
  `writer/page.rs` and these ten seeds are the other session's now — see
  `part-2.md` ("slips of the model"); the classification and per-letter proof
  are in the working notes.

On the "recurrence" point: `play_writer_faults.rs` is green (59/59) on
`b3c5de9b`, so the bold/italic tests distilled from reports 20 and 25 **pass**
there, while the new keys above still fail the property run — so these are new
variants, not the old tests resurfacing.

## What this job is

Run the long property runs again on the RC37 draft, now that the model is
stricter than when these runs were first played, and for each fault decide:

- a real app bug → a small failing test, or
- the checker (the test's own model of what is right) is now too strict → a
  correction to the checker, each in its own commit.

Report where the runs stopped. No fixes to the app, no PRs, no merges.

## Test run first: `play_exports`

`crates/grimoire-core/tests/play_exports.rs` — `every_word_goes_out_and_comes_back`.
Each round builds a small project, exports it to Word (docx), EPUB, Markdown and
Typst, reads each one back, and checks that every word is still there, in order,
and that no two words ran into each other.

### Coverage this session

I swept rounds **180,000 – 400,000**, 8 threads, `WROS_PLAY_ALL=1` (every fault
kind counted, the run does not stop at the first). The other session played
**400,000 – 1,000,000** (see `part-2.md`), so between us `play_exports` is played
from 180,000 to 1,000,000.

- Faulty rounds in my range, all the **check** being too strict, none an app
  fault, no words lost: 183980 (`apart`); 185458, 186481 and 280437 (title strip,
  180,000–340,000); and 390552 and 363152 (in 340,000–400,000). 390552 is the
  spaced-dash slip; 363152 is the footnote-marker slip left not settled.
- After the corrections below, 180,000–200,000, 280,000–340,000 and 340,000–
  400,000 re-swept **clean but for 363152** (the not-settled footnote marker).

### The faults found, and how each was classified

All three fault kinds in this range turned out to be the **checker** being too
strict, not the app losing or doubling words. In every case the exported file
and the re-imported book were checked by hand and were correct. **No ordinary
loss of words was found.**

**1. "words run into each other in Word" — seed 183980.**
The private note `%%…%%` sits on its own line between a paragraph `o` and a
paragraph `on't3`. The docx was unpacked and read: the paragraphs `rock‑solid`,
`d d`, `o` and `on't3` are separate and correct, and the note is correctly left
out of the reader's book. Nothing is joined. Only the "no two words ran
together" check fired, on the phrase `d d`. It looked for the phrase with a
non-overlapping scan; because the paragraph before it ends in `d` ("solid"), the
flattened text holds the run `solid d d`, and the scan matched the first `d d`
(glued to "soli**d**") and never saw the clean, overlapping one just after. The
book is right.
→ checker correction `18c8c0d`: scan every start, overlapping ones included.

**2. "words come twice or from nowhere in Markdown brought back in" — seeds
185458 and 186481.**
The exported Markdown was grepped and re-read: the "extra" word is **not in the
exported file**; it only appears when the Markdown is brought back in. The cause
is in the checker. Before matching the short paragraphs that belong between two
longer ones, the check first removes every chapter/part title from that stretch
of text by plain substring replacement. A chapter named after its number — title
`3` — is a substring of the body word `w3`, so removing it turns `w3` into `w `,
the paragraph `w3` can no longer be matched, and the leftover `w` is reported as
a word from nowhere. Seed 186481 is the same with title `1` inside `w1`. The
re-imported book has every word, in order.
→ checker correction `b9a95f4`: a title made only of digits or punctuation can
never be a stray word here (the check only looks for letters), and it can sit
inside a body word, so leave such a title in place and strip only titles that
contain a letter.

### A note on getting the second correction right

A first attempt at correction 2 rewrote the check to strip titles and
paragraphs only at the front of the stretch. It passed the two target seeds but,
when the whole 180,000–200,000 slice was re-swept, it **turned nine other rounds
red** (180276, 180326, 184127, 187342, 187637, 190229, 191316, 192463, 197213),
all of which pass on the untouched `b3c5de9b`. That rewrite was too strict. It
was thrown away and replaced with the minimal change above, which leaves the
original algorithm alone and only skips number-only titles. The whole slice was
then re-swept and is clean. Lesson kept in the working notes: after any checker
change, re-sweep the whole slice, not just the known seeds.

### Checks that still pass

The checker's own unit tests `r13_short_paragraphs_count_once` and
`two_words_that_became_one_are_a_fault` both still pass after both corrections.

### A third variant, found and fixed

Sweeping on (280,000–340,000) turned up one more round of the same kind, seed
`280437`. The two corrections above didn't cover it: here a chapter is titled
with a single letter `é`, and `é` is a substring of the short paragraph `éà`, so
striking the title out turned `éà` into ` à` and the leftover `à` was reported
as a word from nowhere. The re-imported book has every word and the private note
is correctly left out — a third false alarm, no writing lost.
→ checker correction `a046b58`: skip stripping any title that sits inside one of
the short paragraphs expected in that stretch (there the title is part of the
word, not a stray). This generalises `b9a95f4` (the number-only case) and covers
`é` in `éà` too. Verified: 185458, 186481, 280437, 183980 all clean; the nine
rounds the earlier (discarded) rewrite regressed all pass; 180,000–200,000 and
280,000–340,000 re-swept clean; the checker's unit tests still pass.

### Four more checker slips (my 340,000–400,000 and the other session's 400,000–1,000,000)

Sweeping 340,000–400,000, and the slips the other session found above 670,000,
gave four more false alarms. In each the exported file was read and is correct;
no words are lost. Each fix is its own commit on `duet/long-runs-2`.

**4. "words are missing or in the wrong place in the EPUB" — 942653, and 553980,
607551, 632851.** The text has a letter, a star and a combining accent next to
each other (`o*̈`). `bare` composes first, then drops the star, leaving the o and
the accent side by side but still apart. The EPUB and Markdown text is bared once
before the footnote strip and once more inside `in_order`, and the second pass
composes them, while the expected words are bared once — so a clean round read as
a lost word.
→ checker correction `ae2f5bd`: compose at the end of `bare` so it is idempotent.
Verified 942653, 553980, 607551, 632851 clean; 940,000–945,000 re-swept clean;
unit tests pass.

**5. "words run into each other in Word" — 805482, and 390552 (my range).** A
spaced dash `- -` is split into two one-dash words; joining them and stripping
the spaces around each dash leaves `--`, while the page and `bare` show a single
dash, so the phrase read as two words run together.
→ checker correction `bf8446d`: collapse a run of dashes to one after the space
strip. Verified 805482 and 390552 clean; unit tests pass.

**6. "words come twice or from nowhere in Markdown brought back in" — 411116.**
Another variant of the title strip: two short paragraphs that stand one behind
the other (`w2` and `4.`) run together after baring (`w24.`), and a scene titled
`24.` sits across the join. The `a046b58` skip only looked inside one short
paragraph, so it struck the title out, broke a word, and the rest read as a word
from nowhere.
→ checker correction `9ef5a9a`: compare the title against the short paragraphs
joined, so a title that falls over the end of two is kept. Verified 411116 clean;
185458, 186481, 280437, 183980 still clean; unit tests pass.

### One checker slip left not settled

**"words come twice or from nowhere" — 702607 (EPUB) and 363152 (Word).** The
inline footnote **reference marker** (Word auto-numbers it as a superscript;
EPUB writes it as an `<a epub:type="noteref">` number) is left in the exported
body by `word_text` / `epub_text`, and baring glues it to the next word — the
marker `1` sits before the paragraph `122` and reads as a word from nowhere, and
for 702607 the marker `2` sits before its paragraph. The expected words carry no
marker (`prose` skips footnote letters). The exported files are correct and no
words are lost. A fix needs format-specific marker detection in two XML
extractors (skip a superscript `<w:t>` run; skip a `noteref` anchor), with a real
risk of dropping a legitimate superscript or number, so it is **not a small safe
change** — left not settled, with the keys above. The other session left it too.

A further pair, 447016 and 610651, are the same check firing because of the
other session's **fault 7** (a scene comes back with a title `1\` or `1.\`); per
`part-2.md` they should be gone once fault 7 is fixed, so they are not a checker
change.

## The second test: `play_writer`

`a_page_keeps_every_word_whatever_a_writer_does`. Swept my whole share,
**2,400,000 – 4,000,000** (8 threads, `WROS_PLAY_ALL=1`). Nine rounds had a
fault, in four families, and **none loses words**:

| Family | Seeds | What differs |
|---|---|---|
| `italics or bold changed · Over` | 2634554, 3294330 | after Enter over a selection, a word the writer never bolded is bold in the model |
| `words aren't what was written · Paste` | 2442890, 3434099, 3539467 | after a paste, an italic/bold span ends in a different place |
| `words aren't what was written · Outside` | 3040050 | same, after a paste from another program |
| `words aren't what was written · Rub` | 2602199, 3903375 | after Backspace/Delete, a bold span ends in a different place |

These are recurrences of the bold/italic page families in reports 20 and 25.
Report 25's paste fix (`68db620a`) is still in the draft's model, so they are
variants its `unclear()` doesn't cover.

**Classification.** Each was checked by dumping the model's `want` and the
app's `page` letter by letter (keys, scene-file Markdown and page are in the
working notes). Both sides are `read_afresh()` of their own raw, so a
difference means the two produced different raw; `read_afresh` itself is shared
and correct. Verdict per seed:

- **Model over-marks (app is right) — 2442890, 2634554, 3294330, 3040050,
  3434099, 3539467.** In each the app's page is clean and matches what the
  writer had (`2.` plain, `w2` never bold, `11` plain, a proper heading/bullet),
  while the model carries a literal `*`/`•`/`#` or an extra bold/italic the raw
  doesn't justify — the model expects marks the app correctly avoids. These are
  model faults, not app faults. `writer/model.rs` / `writer/page.rs` and these
  six seeds (with the four player-model seeds) are the other session's now; see
  `part-2.md` ("slips of the model"). The per-letter proof and keys are in the
  working notes.
- **App fault — 2602199, 3903375 (Rub): settled.** After rubbing/undoing back
  over a bullet the app shows the `•` as a literal mark instead of the line
  becoming a bullet again, and a bold span ends in the wrong place; the model has
  the clean bullet. This is now **fault 5 in `part-2.md`**, an app fault with a
  failing test written by the other session. No words are lost.

## Where the runs stopped (my share of the split)

- `play_writer` 2,400,000 – 4,000,000: **done**. Nine faulty rounds, verdicts
  above; no lost writing.
- `play_exports` 180,000 – 400,000: **done**; every faulty round a checker false
  alarm, six variants fixed and pushed, one (the footnote marker, 363152) left
  not settled; the affected slices re-swept clean but for 363152.
- `play_exports` 400,000 – 1,000,000, the app player, `play_writer` page
  150,000–400,000, `stop.py`, and the ten model-slip seeds are the other
  session's half (`part-2.md`).

## Commits on `duet/long-runs-2`

```
9ef5a9a  Keep a title that falls over the end of two short paragraphs
bf8446d  Collapse a run of dashes in spaced so a spaced dash matches one dash
ae2f5bd  Compose after baring so a letter and its accent match across two passes
a046b58  Don't strip any title that sits inside a short paragraph
b9a95f4  Don't strip a number-only chapter title out of a body word
18c8c0d  Let a word stand where its letter is the one before it
b3c5de9  (start point)
```

(The three newest are rebased on top of the other session's test commits.) All
six are checker corrections (test-side only); no app code changed. One checker
slip (the footnote marker, 702607 / 363152) is left not settled, and the model
and player slips are the other session's now (see `part-2.md`). Author
`Claude <noreply@anthropic.com>`.
