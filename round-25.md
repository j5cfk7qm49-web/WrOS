# WrOS, Neon round 25: EPUB file names in the reader design

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of the design's branch:

```sh
git clone --branch rc36/epubdesign --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros25
cd wros25 && git log -1 --format=%H   # must print fece27da (prefix) or later
```

Read `CLAUDE.md` and `AGENTS.md` first. **Writing only:** change only
`docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`. No code. Codex checks your
work, then Claude reviews it.

## 1. The owner's decision (2026-12-04)

The design files each EPUB as `Books/<Author>/<Title>.epub` with names like `Rao, Mira`. The owner
asked whether commas and spaces would cause problems, and approved this naming after a look at
file-naming practice (archives' guidance: no spaces, underscores or hyphens, no special characters,
a period only before the extension; Calibre also cleans names and shortens long ones):

- **Path:** `Books/Rao_Mira/Along_the_Estuary.epub`.
- **Author folder:** surname first, then given names, joined by underscores. Several authors: the
  first author plus `_et_al` (`Rao_Mira_et_al`). No author: `Unknown_author`.
- **Title:** words joined by underscores; remove punctuation and every character in
  `~ ! @ # $ % ^ & * ( ) ` ; < > , : \ / ? " | ' [ ] { } =` and control characters; keep hyphens inside
  words; collapse repeated underscores; trim leading and trailing underscores and dots; at most 80
  characters per name (cut on a character boundary, never inside a grapheme). Empty after cleaning:
  `Untitled`.
- **Collisions:** the second book with the same name gets its year (`Along_the_Estuary_2019`), then its
  edition or a short number if that is still taken.
- **Other scripts:** letters stay as written (Unicode NFC), not romanised: `村上_春樹`. Only
  punctuation and reserved characters are removed.
- Correcting a book's details renames the file atomically, as before; the content-hash link and
  everything else in the design stay as they are.

## 2. Do

Replace every `Rao, Mira`-style example and the naming rules in the design (the owner summary,
the filing section, the Decisions section, the tests, the mock-ups) with the rules above. Add tests
to the test plan: each removed character, 80-character truncation on a grapheme boundary, the
`_et_al` and `Unknown_author` and `Untitled` cases, a collision with and without a year, a CJK name,
and a rename after a correction. Keep the design's wording style (plain, short sentences, no em
dashes).

## What to return

`WrOS-Neon-result-r25.zip` offered as a download here: `patches/0001-….patch`, `NEON_REPORT.md`
(what you changed, section by section). Also paste the report in the chat.
