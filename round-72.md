# WrOS, Neon round 72: read HTML named entities in EPUB chapters

New branch `neon/epub-entities` from `development` (fetch it first; its tip, d93849d4, includes the merged EPUB reader, #214).

## The problem

`crates/grimoire-core/src/epub/xml.rs` resolves only XML's five predefined entities and numeric
character references (`resolve_general_ref`, `unescape_text`). Any other named reference in a
chapter, such as `&nbsp;`, `&mdash;`, `&hellip;`, `&eacute;` or `&copy;`, fails with "unsupported
XML entity reference", and `parse_xhtml_chapter` (`chapter.rs:895-911`) returns `Damaged` for the
whole chapter. Many EPUB 2 books declare an XHTML 1.0/1.1 DOCTYPE and use these names.

- In the reader, every such chapter fails to open.
- At import, `crates/grimoire-brain/src/library/epub.rs:155-180` and
  `bounded_store/epub.rs:732` need only one readable chapter. A book that uses `&nbsp;` in every
  chapter can't be added at all.

The security rules stay as they are: no DTD is read, no internal subset, no `<!ENTITY`, and no
expansion beyond a fixed table. Those checks in `BoundedXml::next_event` don't change.

## What to do

1. Add a fixed, compiled-in table of the HTML named character references, the XHTML 1.0 set
   (`xhtml-lat1`, `xhtml-symbol`, `xhtml-special`: the 253 names). Each name maps to one `char`.
   Don't take the HTML5 list; it adds names that map to two code points and names without a
   semicolon. Check the table against the W3C entity files, and say in the report where it came
   from. A crate is fine if it's small, maintained, has no build script and is a fixed table; say
   which and why. Otherwise put the table in its own file under `crates/grimoire-core/src/epub/`.
2. Use it only for chapter content (XHTML spine items): text, and attribute values that chapters
   read (`alt`, `title`, `href`). Package documents (container, OPF, NCX, nav, encryption,
   rights) keep strict XML. Look at how `chapter.rs` calls `resolve_general_ref`, `unescape_text`
   and `attr_local`, and add a chapter-only path rather than changing the shared functions.
3. `quick_xml::escape::unescape` handles text with references inline. Make sure the chapter path
   also resolves the table's names inside `Event::Text` and inside attribute values, not only in
   `Event::GeneralRef`. Check which quick-xml 0.41 actually produces.
4. Unknown names still fail the chapter, so a typo'd or hostile reference doesn't silently vanish.
5. Resolved characters go through the same text normalisation as everything else.
   `normalize_inline_text` already drops control characters and unsafe bidi, so `&#x1b;`-style
   tricks stay blocked. Add a test that `&nbsp;` becomes U+00A0 (or whatever the normaliser does
   with no-break spaces now; keep that behaviour) and that `&rlo;`, if it's in the table, is
   dropped by the normaliser.
6. Tests in `hostile_tests.rs` or `chapter.rs`'s tests:
   - a chapter with `&nbsp;`, `&mdash;` and `&eacute;` in text and in an `alt` attribute parses;
   - `&notarealname;` still fails;
   - an OPF with `&nbsp;` still fails (packages stay strict);
   - an internal-subset DOCTYPE still fails.
7. Help: probably none, since nothing a writer presses changes. If `assets/help/40-read-an-epub.md`
   lists what makes a chapter unreadable, update it. `CHANGELOG.md`'s EPUB entry can gain "Older
   EPUB 2 books with HTML character names open" if it fits the entry's style.

## Off limits

Everything outside `crates/grimoire-core/src/epub/`, `crates/grimoire-core/Cargo.toml` and
`Cargo.lock` (only if you add a crate), `CHANGELOG.md` and the EPUB help topic.

## Checks

`cargo test --locked -p grimoire-core epub`, then `gates`, then `cargo clippy` on grimoire-core
with `-D warnings`.

## Return

`git format-patch` from the `development` commit you branched from, and `WrOS-Neon-result-r72.zip`
with the patch, `NEON_REPORT.md` (table source and count, the chapter-only path, the tests) and the
check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
