# WrOS, Neon round 31: lay out a chapter for a given width

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/epubbuild` (the design plus your rounds 26
to 30):

```sh
git clone --branch rc36/epubbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros31
cd wros31 && git log --oneline -3   # top: "… (Neon r30, unverified)"
```

Read `CLAUDE.md`, `AGENTS.md`, and the design's "From EPUB to terminal cells" (the content table
and the paragraph after it: measure, reflow, footer). Codex reviews this before the reader screen is
built on it; then Claude reviews it.

## 1. Do

Add the **layout projection** to `grimoire_core::epub` (pure: no terminal, no Ratatui widgets, no
file system): from your round 28 logical stream and a width in cells, produce display lines, each a
list of styled spans with cell positions, plus:

- the **reading measure**: at most 76 cells when the width allows, otherwise the full width;
- prose wrapped at word opportunities; headings bold on their own lines; paragraph spacing; list and
  block-quote indents with list numbers; verse and preformatted lines kept, with bounded indents and
  the design's rule for over-long lines; tables as caption then rows of labelled fields; figures as a
  reserved box (the reader fills it with pixels or the caption later), keeping the figure ID;
- **graphemes never split**, and widths from the same `unicode-width` policy the Unifont renderer
  uses (find it in the app or `wros-graphics`; reuse it rather than copying): wide CJK takes two
  cells, breaks between CJK graphemes at sensible punctuation;
- **bidirectional text** resolved per paragraph and per line with `unicode-bidi` (0.3.18, already
  in the lock: promote it to a direct dependency of `grimoire-core`, nothing else new);
- a **reverse map** from (line, cell) back to the logical anchor and offset, for clicks, selection
  and search hits, and from a logical position to its line, so a **resize reflows around the first
  visible logical position**;
- links underlined and note references marked, keeping their targets.

Keep it fast and bounded: lay out lazily by block or chapter window, not the whole book, and respect
the design's memory budget for the reader model and layout (16 MiB).

## 2. Tests

Width 80 and 120 (the measure caps at 76), and 40 (narrow); a long paragraph; a word longer than
the measure; CJK with punctuation; an emoji with modifiers and a combining accent never split; Arabic
or Hebrew mixed with Latin and digits; nested lists; verse with indents; a table; a figure box;
the reverse map round-trips (every cell back to its logical offset and forward again); reflow from
80 to 40 keeps the same first visible logical position.

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-core --locked epub`, `python3 tools/upstream-crates.py --check`, unpiped.

## What to return

`WrOS-Neon-result-r31.zip` offered as a download here: patches (with `Cargo.lock`), `NEON_REPORT.md`
(the API, each rule and its test, the width policy you reused and where it lives, what you ran with
results, candid risks). Also paste the report in the chat.
