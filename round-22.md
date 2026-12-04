# WrOS, Neon round 22: the low-risk crate updates for rc36

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `neon/base-r22`:

```sh
git clone --branch neon/base-r22 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros22
cd wros22 && git log -1 --format=%H   # must print e6eeff398ffdee0c9bff295302298ced858c553a
```

Read `CLAUDE.md`, `AGENTS.md` and `docs/UPSTREAM.md` first. Codex checks your work, then Claude
reviews it. This round, `Cargo.toml` and `Cargo.lock` changes **are** allowed, exactly as below.
Still off limits: `flake.nix`, `flake.lock`, `nixos/`, `crates/crossterm-upstream/`, and the crates
that stay for others: `fsrs` and the three `harper-*` crates (Codex moves those next).

## 1. The owner's decisions (2026-12-04), from your round 18 facts

The owner approved: **loro 1.20.0** with its whole family and `generic-btree 0.10.9`;
**biblatex 0.12.0 + hayagriva 0.10.1** together; **pulldown-cmark 0.13.6**; **tachyonfx 0.25.2**.
These are WrOS's own crates (none is in upstream Grimoire's `Cargo.lock`), so the WrOS rule
applies: newest version.

## 2. Do, one patch per item

1. **loro**: move `loro` and every `loro-*` crate and `generic-btree` together (exact pins as now, at
   the new versions). Turn your round 18 cross-version test into a permanent test if it fits in the
   repo's tests without a second loro version (it may not: then describe how Codex can rerun it, and
   keep the standalone programs in the report). Run all `grimoire-brain` tests (convergence, recovery,
   bounded_store; benchmark if it runs in reasonable time).
2. **biblatex + hayagriva** (with `citationberg` as hayagriva needs): fix the `Person` field changes in
   `crates/grimoire-core/src/sources.rs` and anything in `citations/mla.rs` and `export/mla.rs`. Run
   the MLA and sources tests. Where an expected Works Cited output changes (sorting, `---.` for repeated
   authors, disambiguation), update the test's expected text and list every such change, old and new,
   in the report: Codex and the owner will read them.
3. **pulldown-cmark 0.13.6** and **tachyonfx 0.25.2**: bump, run the tests that use them.
4. **Compatible updates for everything else WrOS adds**: `cargo update` limited to packages that are
   not in upstream Grimoire's lock (`python3 tools/upstream-crates.py --check` must still pass; it lists
   the protected ones) and not fsrs or harper. List every version change.

CHANGELOG under `## 0.1.0~rc36` (create it above rc35 if missing): one line for what a writer notices,
for example "Works Cited lists repeated authors with three hyphens, as MLA 9 does." Nothing for changes
a writer can't see.

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and
the Rust tests in parts (at least `grimoire-brain`, `grimoire-core` and the app's citation, export and
motion tests), unpiped. `python3 tools/upstream-crates.py --check`.

## What to return

`WrOS-Neon-result-r22.zip` offered as a download here, as in round 18 (patches, `NEON_TESTS.txt`,
`NEON_REPORT.md`). **Also paste in the chat:** NEON_REPORT.md, and every patch **except the
`Cargo.lock` hunks** as text, plus the exact `cargo update -p … --precise …` commands you ran, in
order, so Codex can recreate `Cargo.lock` from them.
