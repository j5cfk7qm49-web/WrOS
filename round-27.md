# WrOS, Neon round 27: read an EPUB's package safely

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/epubbuild` (the approved design plus your
round 26 module):

```sh
git clone --branch rc36/epubbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros27
cd wros27 && git log -1 --format=%H   # must print 06de6ad1 (prefix)
```

Read `CLAUDE.md`, `AGENTS.md`, and the design
(`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`) first, especially
"Files WrOS can safely read", its limits table, and the crates table. **This code reads files anyone
could have made: treat every byte as hostile.** Codex reviews it line by line before the reader is
built on it, then Claude reviews it.

## 1. Do

Add the first part of the WrOS-owned EPUB core module the design describes, in `grimoire-core`
(for example `crates/grimoire-core/src/epub/mod.rs` plus `package.rs` and `limits.rs`; keep
`epub_names.rs` where it is). From a byte source (a `Read + Seek` you are given; no file system
access, no network), it:

1. Opens the ZIP with **every ZIP limit** from the table: 128 MiB of archive bytes (enforced on the
   stream, not just the advertised size), 8,192 entries, a 4 MiB central directory **bounded before
   the ZIP library allocates its index**, 512 UTF-8 bytes per normalized path, no split archives,
   no ZIP64 in this size range, no encrypted entries; rejects duplicate normalized names, absolute
   paths, `..`, and backslash paths. Checks the `mimetype` entry as EPUB requires.
2. Reads `META-INF/container.xml`, the OPF package document (metadata: titles, creators with roles
   and sort names (`file-as`), language, date, publisher, identifiers; manifest; spine), and the EPUB
   3 navigation document or EPUB 2 NCX, each within the package-file limits (512 KiB each, 2,048
   spine items, the summed uncompressed-size cap). Collects the EPUB 3 `page-list` if present (the
   quote locators need it later).
3. Detects DRM and encryption the way the design says: inspect `META-INF/encryption.xml` and rights
   metadata without loading protected resources; accept IDPF and Adobe font obfuscation only for
   declared font resources; refuse unknown encryption on any resource.
4. Returns a typed result: a `Package` (metadata, manifest, spine, navigation, page list) or one of
   distinct errors the app can turn into the design's messages: protected by DRM, damaged, over a
   limit (which one), not an EPUB.

Use the crates and versions the design's crates table names (`zip` 8.6.0 with its Rust Deflate
backend, `flate2` 1.1.10, `quick-xml` 0.41.0 promoted from transitive). Pull-parse XML with event
and depth caps so limits apply before anything is built. Add them to `crates/grimoire-core/Cargo.toml`
and `Cargo.lock` only (`python3 tools/upstream-crates.py --check` must still pass; list every new or
changed lock entry). No XHTML text model yet: that is the next step.

## 2. Tests

Build EPUBs inside the tests (no fixture files from the internet): a minimal valid EPUB 3 and EPUB 2;
metadata with several creators and `file-as`; a page-list; and one test per refusal: each ZIP limit at
and just over its value, a zip bomb (tiny compressed, huge declared and actual size), a lying
declared size, encrypted entry, split archive, duplicate names after normalization, `..` and
absolute and backslash paths, missing or wrong `mimetype`, missing container, OPF over 512 KiB, too
many spine items, deep XML nesting and too many XML events, DRM in `encryption.xml`, font
obfuscation on a font (accepted) and on a chapter (refused), unknown encryption (refused).

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-core --locked epub`, `python3 tools/upstream-crates.py --check`, unpiped.

## What to return

`WrOS-Neon-result-r27.zip` offered as a download here: patches including `Cargo.lock`,
`NEON_REPORT.md` (the API, each limit and the test that proves it, the DRM rules, what you ran with
results, candid risks). Also paste the report in the chat.
