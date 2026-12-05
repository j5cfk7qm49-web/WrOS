# WrOS, Neon round 28: a chapter's XHTML as WrOS's logical text

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/epubbuild` (the design plus your rounds 26
and 27):

```sh
git clone --branch rc36/epubbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros28
cd wros28 && git log -1 --format=%H   # check it includes "EPUB package reader (Neon r27, unverified)"
```

Read `CLAUDE.md`, `AGENTS.md`, and the design's "From EPUB to terminal cells", its content table,
the limits table, and "Files WrOS can safely read". Codex reviews this line by line before the
reader is built on it; then Claude reviews it.

## 1. Do

Extend the `grimoire_core::epub` module (your round 27) with the **logical text model**: no layout,
no screen, no file system. Given the opened package and a spine item, read that XHTML entry through
the same preflighted archive (keep one `SafeArchive` inside a reader struct, as your round 27 notes
suggest) and build a **versioned logical text stream** for the chapter:

- blocks: headings (with level), paragraphs, ordered and unordered lists (nesting and numbers kept),
  block quotes, verse and preformatted text (line and stanza breaks, indents from nesting or leading
  whitespace), tables (caption, rows as labelled fields using header associations, spans within the
  table budget), figures (a figure ID, the checked local image reference, caption as live text, the
  alternative text), and notes (targets marked by EPUB semantics or DPUB-ARIA, including WrOS's own
  exported notes);
- runs inside blocks: plain, strong, emphasis, links (only links resolved inside the same EPUB are
  navigable; record the target anchor), note references;
- a stable anchor for every block and run start, mapped back to the XHTML node, so a reading position
  and bookmarks survive re-layout and the next WrOS version (put a version number on the stream);
- publisher CSS and inline styles ignored entirely; `<script>`, forms, `iframe`, `object`, `embed`
  and remote resources ignored, never fetched;
- fixed-layout detection from package and item flags (with item-level overrides), and the
  "single picture page" case marked for the reader.

Apply every XHTML limit from the table: 2 MiB per decompressed XHTML item, 64 nesting levels,
64 attributes per element, 100,000 XML events, 4 MiB of normalized text and run data per item, 8,192
links and identifiers combined, 1,024 table cells, and the cumulative decoded-bytes budget across a
book. Normalize text to NFC; keep bidi text as logical order (layout resolves it later). Use only
crates `grimoire-core` already has.

## 2. Tests

Build chapters in the tests: each block kind; nested lists with numbers; verse with stanza breaks
and indents; a table with header associations and a span; a figure with caption and alt; EPUB 3
`epub:type="noteref"`/`footnote` and DPUB-ARIA notes, and a WrOS-exported EPUB's notes (see
`docs/EPUB_FOOTNOTES.md`); links inside and outside the book; scripts and remote images ignored;
anchors stable when the same chapter is parsed twice; right-to-left text kept in logical order; and
one test per limit at and just over its value.

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-core --locked epub`, `python3 tools/upstream-crates.py --check`, unpiped.

## What to return

`WrOS-Neon-result-r28.zip` offered as a download here: patches, `NEON_REPORT.md` (the model's types,
each rule and limit with its test, what you ran with results, candid risks). Also paste the report in
the chat.
