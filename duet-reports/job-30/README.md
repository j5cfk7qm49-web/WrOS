# DUET REPORT — Job 30: the long runs once more

Start point: `claude/rc37-draft` at `b3c5de9b`.
Failing-tests / model-correction branch: `duet/long-runs-2`.
This report: `duet/report-30`.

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

Swept rounds **180,000 – 220,000** (40,000 rounds), 8 threads, `WROS_PLAY_ALL=1`
(every fault kind counted, the run does not stop at the first).

- Before any change: 3 faulty rounds in 180,000–200,000, of two kinds.
- After the two checker corrections below: **0 faulty rounds in 180,000–220,000.**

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

## Where the runs stopped

- `play_exports`: swept 180,000–220,000, clean after the two corrections.
  **Not yet run: 220,000 – 1,000,000.**
- `play_writer` (page rounds) and the `grimoire-tui` player runs: **not started
  this session.** These are the ones most likely to show the stricter model, so
  they are the first thing for the next session.
- `stop.py` power/torn-write matrix: **not started.**

## Commits on `duet/long-runs-2`

```
b9a95f4  Don't strip a number-only chapter title out of a body word
18c8c0d  Let a word stand where its letter is the one before it
b3c5de9  (start point)
```

Both are checker corrections (test-side only); no app code changed. Author
`Claude <noreply@anthropic.com>`.
