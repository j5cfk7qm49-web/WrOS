# WrOS, Neon round 36: Works Cited uses MLA 9's three hyphens

Same sandbox and rules as round 18. Fresh clone of `rc36/neonverify` (PR #210):

```sh
git clone --branch rc36/neonverify --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros36
cd wros36 && git log --oneline -1   # "Pin Works Cited for a repeated author; correct a lock entry"
```

Read `CLAUDE.md` and `AGENTS.md`. Codex checks your work; Claude reviews it.

## The owner's decision (2026-12-04): "Yeah align with mla 9 ofc"

WrOS's bundled MLA style (`assets/csl/modern-language-association.csl`, line ~1162) sets
`subsequent-author-substitute="&#8212;&#8212;&#8212;"` (three em dashes), so a repeated author in
Works Cited prints as `———.`. MLA 9 uses **three hyphens followed by a period**: `---.`

Do:
1. Change the style to `subsequent-author-substitute="---"` (three ASCII hyphens; the period comes
   from the style's normal punctuation: check the rendered output really is `---. Title`). Keep the
   change to that one attribute. Add a short XML comment saying it follows MLA 9.
2. Update the test Codex added, `works_cited_uses_three_em_dashes_for_a_repeated_author` in
   `crates/grimoire-core/src/citations/mla.rs`: rename it (`…uses_three_hyphens…`) and expect
   `---. Shore Walks`. Add a second case: three works by the same author (second and third both use
   `---.`), and one by a different author in between, which resets the substitution.
3. Check every export that prints Works Cited (Word, Typst/PDF, Markdown, EPUB, in
   `crates/grimoire-core/src/export/`) gets the same `---.`, and that Word and Typst don't turn the
   hyphens into an en or em dash (smart punctuation): add a test per export if one renders Works
   Cited text.
4. Help and CHANGELOG: change the lines Codex added (`assets/help/18-compile.md` and the rc36 section
   of `CHANGELOG.md`) to say three hyphens (`---.`), as MLA 9 does. Plain words, no em dashes.

Checks: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test -p grimoire-core --locked` (citations, mla, export in full), unpiped. If a crate is
missing offline, say so; Claude runs the full suite on GitHub.

Return `WrOS-Neon-result-r36.zip` offered as a download here (patches and `NEON_REPORT.md`), and
paste the report in the chat.
