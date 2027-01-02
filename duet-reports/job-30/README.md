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

### A third variant of the same checker slip, not yet fixed

Sweeping on (280,000–340,000) turned up one more round of the same kind, seed
`280437`. The two corrections above don't cover it: here the leftover is the
letter `à`, from the short paragraph `éà`, with a list number `1.` and the title
`Scene Two` in the same stretch, which together confuse the short-paragraph and
title stripping. The re-imported book has every word and the private note is
correctly left out, so again **no writing is lost** — it is a third false alarm
of the checker. A fix wants the same care as the second one (the first attempt
there regressed nine rounds), so it is left for a focused follow-up rather than
rushed.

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

**Classification (keys, the scene file's Markdown, and the page for each are in
the working notes).** Judged by whether a writer would be surprised:

- `2442890` and `2634554`: the app's page is clean — `2.` stays plain (it was
  typed plain), `w2` stays plain (it was never bold) — and the model is the one
  carrying a marker it shouldn't. So these read as the **model over-marking**,
  not app faults. The correct fix is where the model carries a style across a
  paste/split boundary (its paste/replace code, not `newline()`); it is located
  and written up but **not yet implemented** — it edits the shared
  `model.rs`/`page.rs`, so it wants to be right, not rushed.
- `2602199` (Rub): checked for a lost sign first — the `.` is present in both
  the app and the model, so **no writing is lost**. It is the same family as
  report 25's fault 5, which was an app fault; left for the focused follow-up
  with a faithful minimal repro.
- The remaining Paste/Outside/Over seeds are the same families as the above.

## Where the runs stopped (my share of the split)

- `play_writer` 2,400,000 – 4,000,000: **done** (families above; no lost
  writing).
- `play_exports` 180,000 – 340,000: done; clean but for the three checker false
  alarms (two fixed, one — `280437` — left for follow-up). **340,000 –
  1,000,000 not reached** (about 3.3 hours at this machine's rate, not
  reachable in one turn).
- The app player, `play_writer` page 150,000–400,000, and all of `stop.py` are
  the other session's half (its write-up is `part-2.md`).

## Commits on `duet/long-runs-2`

```
b9a95f4  Don't strip a number-only chapter title out of a body word
18c8c0d  Let a word stand where its letter is the one before it
b3c5de9  (start point)
```

Both are checker corrections (test-side only); no app code changed. The model
corrections for `2442890`/`2634554` are classified and located but not yet
committed. Author `Claude <noreply@anthropic.com>`.
