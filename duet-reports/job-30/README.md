# DUET REPORT — Job 30: the long runs once more

Start point: `claude/rc37-draft` at `b3c5de9b`.
Failing-tests / model-correction branch: `duet/long-runs-2`.
This report: `duet/report-30`. My half is `play_exports` and `play_writer`
2,400,000–4,000,000; the other session's half is in `part-2.md`.

## My half: 1 real app fault (its test still pending)

| # | Test | What the writer sees | RC36 |
|---|---|---|---|
| 1 | *(pending — see "The Rub family")* | After rubbing/undoing back over a bullet, the `•` shows as a literal mark instead of the line becoming a bullet again, and a bold span ends in the wrong place. Seeds 2602199, 3903375. | to check |

Everything else found in my ranges is **not** a real app fault:

- `play_exports`, three rounds: all the export **check** being too strict, not
  the app. Two fixed and pushed earlier, one more (`280437`) fixed now —
  commits below. The book is correct in every case; no words lost.
- `play_writer`, six rounds (families Over/Paste/Outside): the **model**
  over-marks — it keeps a literal `*`/`•`/`#` or an extra bold/italic where the
  app's page is clean. Classified with a per-letter proof (in the working
  notes); the model fix is located but not yet safely implementable (see
  below). Not app faults.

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

Swept rounds **180,000 – 340,000** (160,000 rounds), 8 threads, `WROS_PLAY_ALL=1`
(every fault kind counted, the run does not stop at the first). **340,000 –
1,000,000 is still to run** (about 3.3 hours at this machine's rate).

- Three faulty rounds in all, at seeds 185458 & 186481 (in 180,000–200,000),
  280437 (in 280,000–340,000), plus 183980 (the `apart` case). All are the
  **check** being too strict; none is an app fault; no words lost.
- After the three checker corrections below, 180,000–200,000 and 280,000–340,000
  both re-swept **clean (0 faulty rounds)**.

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
  doesn't justify — i.e. the model expects stars/marks on the page the app
  correctly avoids. These are model faults, not app faults. The fix is where the
  model builds its raw for a split/paste boundary (it orphans a marker, which
  then reads back as a literal star); that serialisation underpins the 59
  star-related `play_writer_faults` tests, so a wrong edit risks that suite. I
  could not find a safe, targeted fix this turn, so per the "take it back and
  list it as not settled" instruction these are **not settled**, with the
  per-letter proof and keys kept in the working notes. I own `model.rs`/`page.rs`
  and will carry the fix there.
- **App fault — 2602199, 3903375 (Rub).** Here it is the other way round: after
  rubbing/undoing back over a bullet the app shows the `•` as a literal mark
  (`[•]` in the dump) instead of the line becoming a bullet again, and a bold
  span ends in the wrong place; the model has the clean bullet. This is report
  25's fault-5 family, which was an app fault. No words are lost (for 2602199
  the `.` is present in both). A small failing test and the RC36 check are
  **pending a faithful minimal repro** — the shortest property sequence is ~18
  keys with undo/paste/cut, and a careless translation isn't faithful (an
  earlier hand-repro of 2602199 diverged), so it is not yet distilled.

## Where the runs stopped (my share of the split)

- `play_writer` 2,400,000 – 4,000,000: **done**. Nine faulty rounds, verdicts
  above; no lost writing.
- `play_exports` 180,000 – 340,000: **done**; three checker false alarms, all
  three fixed and pushed; both affected slices re-swept clean. **340,000 –
  1,000,000 still to run.**
- The app player, `play_writer` page 150,000–400,000, and all of `stop.py` are
  the other session's half (`part-2.md`).

## Commits on `duet/long-runs-2`

```
a046b58  Don't strip any title that sits inside a short paragraph
b9a95f4  Don't strip a number-only chapter title out of a body word
18c8c0d  Let a word stand where its letter is the one before it
b3c5de9  (start point)
```

All three are checker corrections (test-side only); no app code changed. The
model corrections for the six over-marking seeds are classified and located but
not yet committed (not settled). The Rub app-fault test is pending a faithful
repro. Author `Claude <noreply@anthropic.com>`.
