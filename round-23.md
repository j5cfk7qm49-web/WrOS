# WrOS, Neon round 23: harper 3.2, keeping the grammar rules a writer switched off

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `neon/base-r23` (development plus your round 22
patches, applied as you sent them):

```sh
git clone --branch neon/base-r23 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros23
cd wros23 && git log -1 --format=%H   # must print 932229d73bfaa886343eb95bf3a4ab94dd68c408
```

Read `CLAUDE.md`, `AGENTS.md` and `docs/UPSTREAM.md` first. Codex checks your work, then Claude
reviews it. `Cargo.toml` and `Cargo.lock` changes are allowed for the three harper crates only.
Off limits: `fsrs` (Codex moves it), `flake.*`, `nixos/`, `crates/crossterm-upstream/`.

## 1. The owner's decision (2026-12-04)

From your round 18 facts, the owner chose: **"Take it, keep my muted rules."** Move `harper-core`,
`harper-brill` and `harper-pos-utils` from `=2.13.0` to `=3.2.0` together (or `3.3.0` if it is on
crates.io now; say which). Nothing a writer switched off may come back.

## 2. Do

1. **Bump** the three crates in `crates/grimoire-core/Cargo.toml` and `Cargo.lock`
   (`python3 tools/upstream-crates.py --check` must still pass). Fix the code in
   `crates/grimoire-core/src/diagnostics/harper.rs` for API changes (PR #2630 replaced `WordId` with
   `CanonicalWord`; check `LintKind` variants and rule names such as `SpellCheck` and `AnA`).
2. **Keep muted rules.** `harper.rs` (around line 107) keeps a project's disabled rules keyed by
   `key.engine == "harper-core" && key.version == HARPER_VERSION`. When `HARPER_VERSION` changes, carry
   every rule muted under 2.13.0 over to the new version: same name, kept; renamed in 3.x, mapped to its
   new name (list each mapping with its source: the harper changelog or the rule's code); removed in
   3.x, dropped quietly. **Rollback:** rc35 (harper 2.13.0) must still see its own muted rules after the
   writer has used rc36. Prefer keeping the old records and adding new ones beside them over rewriting
   the old ones. Find where these records are stored and how rc35 reads them, and say what you chose.
3. **Tests:** a project with rules muted under 2.13.0 opens on 3.x with the same rules (and the
   renamed ones) still muted; a rule muted on 3.x is stored so rc35 can read its 2.13.0 records
   unchanged; the existing grammar tests still mean what they say (where expected findings change
   because harper improved, list each, old and new).
4. **Help and CHANGELOG:** if the help names a grammar rule that changed, fix it. CHANGELOG under
   `## 0.1.0~rc36`: "Grammar checks catch more, with fewer false alarms. Rules you switched off stay
   off."

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, the
`grimoire-core` tests (diagnostics and harper in full) and the app's grammar tests, unpiped.

## What to return

`WrOS-Neon-result-r23.zip` offered as a download here (patches including `Cargo.lock`,
`NEON_TESTS.txt`, `NEON_REPORT.md` with the rule mappings, the storage choice for rollback, and every
changed test expectation).
