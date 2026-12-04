# WrOS, Neon round 26: the EPUB file-name rules, as a tested function

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/epubbuild` (development plus the approved
EPUB design, including your round 25 naming):

```sh
git clone --branch rc36/epubbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros26
cd wros26 && git log -1 --format=%H   # must print c945bd14 (prefix)
```

Read `CLAUDE.md`, `AGENTS.md`, and the design's filing rules
(`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`, the "Filing" parts and
Decision 1) first. Codex builds the EPUB reader on this branch next and will check and use your
module; Claude reviews it.

## 1. Do

Add one new module, `crates/grimoire-core/src/epub_names.rs` (declared in
`crates/grimoire-core/src/lib.rs`), with **pure functions only** (no file system access):

- `pub fn author_folder(credits: &[AuthorName]) -> String`: surname first then given names joined by
  underscores (`Rao_Mira`); several authors gives the first plus `_et_al`; none usable gives
  `Unknown_author`. Define `AuthorName` with what the design needs (a sort name if known, structured
  family and given names, or one literal string).
- `pub fn title_stem(title: &str) -> String`: words joined by underscores, `Untitled` if empty.
- `pub fn candidates(stem: &str, year: Option<i32>, edition: Option<&str>) -> impl Iterator<Item = String>`:
  the collision sequence from the design (`Title.epub`, `Title_2019.epub`, `Title_2019_2nd_ed.epub`
  or `Title_2nd_ed.epub`, then `_2`, `_3` …), each staying within the length cap.
- The cleaning rules exactly as the design says: Unicode NFC; other scripts kept as written; remove
  punctuation, control and bidi formatting characters and every character in
  `~ ! @ # $ % ^ & * ( ) ` ; < > , : \ / ? " | ' [ ] { } =`; keep hyphens inside words; collapse
  repeated underscores; trim leading and trailing underscores and dots; prefix `_` to Windows device
  names (`CON`, `NUL`, `COM1`, … also with an extension or a superscript digit); at most 80
  characters per name, cut on a grapheme boundary, leaving room for the collision suffix; the
  fallbacks when a name is empty after cleaning.

Use only crates `grimoire-core` already has (`unicode-normalization`, `unicode-segmentation`). No
`Cargo.toml` or `Cargo.lock` changes.

## 2. Tests

Unit tests in the module: each removed character; hyphens kept inside words; repeated and edge
underscores; 80-character truncation on a grapheme boundary (an emoji with modifiers, a combining
accent, a CJK name); `_et_al`, `Unknown_author`, `Untitled`; every Windows device name form; the
collision sequence with and without a year and edition, staying within the cap; `村上_春樹`;
the design's own examples (`Rao_Mira`, `Along_the_Estuary`). Run `cargo fmt --all -- --check`,
`cargo clippy -p grimoire-core --all-targets --locked -- -D warnings`, `cargo test -p grimoire-core
--locked epub_names`.

## What to return

`WrOS-Neon-result-r26.zip` offered as a download here: `patches/0001-….patch`, `NEON_REPORT.md`
(the API, the rules and where each is tested, what you ran with results). Also paste the report in
the chat.
