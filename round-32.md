# WrOS, Neon round 32: quote locators that rc35 can still read

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/epubbuild` (the design plus your rounds 26
to 31):

```sh
git clone --branch rc36/epubbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros32
cd wros32 && git log --oneline -1   # "EPUB layout projection (Neon r31, unverified)"
```

Read `CLAUDE.md`, `AGENTS.md`, and the design's "Quote into a draft and cite it", items 3 and 5
(the locator suggestion and the `%%wros-locator v1 …%%` note). Codex reviews this before the Quote
into draft box is built on it; then Claude reviews it.

## 1. Do

Two pure pieces, no UI:

1. **Locator suggestion** in `grimoire_core::epub` (item 3): given the package's page list (your
   round 27), the navigation, the chapter's logical stream (round 28) and a selection's first and
   last anchors, return `PrintedPage(label or range) | Chapter(number as published, Roman numerals
   included) | None`, exactly by item 3's rules: page labels covering both ends (a range when
   trustworthy labels bound both ends on different pages; an isolated `pagebreak` can serve as a
   target); blank if a usable list doesn't identify the selection; Chapter only with no usable page
   list and only when the publisher numbers the chapter in Contents or its heading and the number
   covers the whole selection; otherwise None. Never compute pages from screens, spine indexes or CFI.
2. **The marker note and MLA output** in the existing citation code (`crates/grimoire-core/src/
   citations/` and `export/mla.rs`; read how markers like `[@rao2023, p. 42]` are parsed now), by
   item 5: write an ordinary marker followed immediately by `%%wros-locator v1 ch. 3%%` or
   `%%wros-locator v1 page "α′"%%` (a JSON-quoted label, at most 64 UTF-8 bytes decoded, percent
   signs as `%`); rc36's MLA path reads the note **before** ordinary note stripping and passes a
   typed Chapter or Page locator to the formatter, giving `(Rao, ch. 3)` and `(Rao α′)`; validate the
   exact grammar and that the note sits right after one locator-free marker in citation-eligible
   prose; unrecognised notes keep today's handling; literal percent signs in note delimiters are
   encoded so quote text survives. **rc35 compatibility:** the same manuscript compiled by rc35's
   rules (strip the note) gives the ordinary `(Rao)` citation and the same Works Cited: add a test that
   runs today's stripping path on the new text.

Ordinary printed pages keep today's form, `[@rao2023, p. 42]` → `(Rao 42)`, with no note.

## 2. Tests

The locator rules: a page list covering both ends; a range; an isolated pagebreak; a list that
doesn't identify the selection (blank); no list with a numbered chapter (Arabic and Roman); no list,
unnumbered chapter (None); a selection spanning two chapters. The note: each grammar form and each
invalid one (wrong version, unquoted label, 65-byte label, note not adjacent, two markers, inside a
code span); percent signs; MLA output for Chapter and Page and None; the rc35-style stripping test.

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-core --locked` (citations, mla, epub in full), unpiped.

## What to return

`WrOS-Neon-result-r32.zip` offered as a download here: patches, `NEON_REPORT.md` (the API, each rule
with its test, the rc35 compatibility test, what you ran with results, candid risks). Also paste the
report in the chat.
