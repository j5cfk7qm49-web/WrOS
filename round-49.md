# WrOS, Neon round 49: hostile EPUBs against the reader's limits

Round 48 is applied to PR #217. Thank you; the note about fixture 05's writing mode was a good
catch.

New work. WrOS opens EPUBs that writers download from anywhere, so the EPUB code in
`crates/grimoire-core/src/epub/` must treat every file as hostile. `limits.rs` lists the limits:
archive and entry counts, central directory size, path length, per-file and whole-book inflated
sizes, spine items, XML depth and attributes, and so on. Your job is to prove each limit holds
and that bad input fails cleanly: a typed error and no panic, no hang, no unbounded memory.

Branch `neon/epub-hostile` from `rc36/epub` at `80ebf7ef`.

## Do

1. **One test per limit in `limits.rs`.** For each constant, build the smallest EPUB in the test
   (pure Rust, like the stored-ZIP builder in `src/ui_tests.rs`'s `write_test_epub`, or a small
   helper in the tests module) that goes just over the limit, and one just under. Assert the over
   case returns the documented typed error, and the under case works.
2. **Classic attacks, each its own test:** a ZIP bomb (small compressed, huge declared and
   actual inflated size); a declared size that lies (says small, inflates big); path traversal
   and absolute paths (`../`, `/etc/x`, `C:\`, backslashes, NUL, overlong UTF-8); duplicate
   entry names, including case-only and Unicode-normalisation twins; a `mimetype` that is
   missing, compressed or wrong; `container.xml` pointing outside the archive or at a missing
   OPF; XML with DOCTYPE/entity expansion (billion laughs), deep nesting and huge attributes;
   a spine cycle or a spine item pointing at itself or a non-XHTML file; NCX/nav links to
   `javascript:`, `file:`, `data:` and remote URLs; an encrypted entry (`encryption.xml`)
   with each recognised DRM scheme.
3. **A bounded mutation pass:** take two or three valid fixture EPUBs, flip, truncate and splice
   bytes with a fixed-seed generator (no new crates; write a tiny xorshift), say 2,000 cases in
   total and under 30 s, and assert that opening and reading every chapter never panics.
   Use `std::panic::catch_unwind` to name the case that panicked.
4. **Fix what you find,** but only small, local fixes inside `crates/grimoire-core/src/epub/`
   with a test each. If a fix needs a design decision or touches anything outside `epub/`, stop
   and describe it in the report instead.

## Off limits

`src/` (the app), `nixos/`, `os/`, `Cargo.lock` (no new crates), and the limit values
themselves: if a limit looks wrong, say why in the report rather than changing it.

## Checks

`bash ../neon-prompts/neon-check.sh . rust` (or at least `cargo test -p grimoire-core epub`
plus clippy with `-D warnings` if the full suite doesn't fit), then `gates`. Report each result.

## Return

`git format-patch 80ebf7ef`, and `WrOS-Neon-result-r49.zip` with the patches, `NEON_REPORT.md`
(each test and what it proves; anything that failed before your fix, with the input; anything
you didn't fix and why) and the check logs. Offer it as a download here and paste
`NEON_REPORT.md` in the chat.
