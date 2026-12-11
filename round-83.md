# WrOS, Neon round 83: three CodeRabbit findings on the graphical desk (PR #242)

New branch `neon/desk-cr9` from `neon/base-r83` (fetch first). It is `rc36/desk-layout` at `10d99c2b`.

Since your round 79, rounds 5 to 8 of CodeRabbit findings were fixed in `bdde7f91` (your patch),
`6f81b43e`, `206a9497`, `5c953945` and `10d99c2b`; desk-session and epub-reader VMs pass on
`10d99c2b`. Read `git log -6` and the `desk_round5_*` to `desk_round8_*` tests first.

CodeRabbit reviewed `10d99c2b` and left eight Minor findings, Q1 to Q8, in `round-83-findings.md` on
the `neon/prompts` branch. A separate refactor branch is rewriting the desk's state handling
(`src/display/desk.rs`, `src/app/outline.rs`, `src/app/read/epub.rs` and the state in
`src/app/layout.rs`), so **do only these three**, and leave the others alone:

- **Q1** (`assets/help/40-read-an-epub.md`): limit the automatic-retry promise to what the code does.
- **Q3** (`src/app/layout.rs` tests): make the graphical menu tests independent of the Foot session
  (Foot is being removed in rc36). Touch only the tests, not the `State` code.
- **Q8** (`src/display/sway.rs`): keep untouched divider proportions when a resize is clamped. Keep
  the fix local to the divider geometry; failing test first.

Q2 is help topic 41, still reserved for the parallel View work: put the exact wording in your report
instead. Q4 to Q7 go to the refactor: don't fix them, just say in one line each whether you agree
they are real.

Off limits as before: `src/app/overlays/bar/mod.rs`, help topics 27 and 41, the lock and sign-in
(`console_lock.rs`, `lock.rs`, `crates/wros-wayland`, `nixos/scripts/wros-session-lock`), the
installer, the updater, anything run as root, `Cargo.lock`, `flake.lock`, CI workflows, new crates.

## Checks

As before: `cargo fmt`, clippy `-D warnings` on the `grimoire` bin with tests, the targeted tests
(the `display::sway` tests, `app::layout`, the help tests, all `desk_*` tests) and the full `grimoire`
bin suite where your sandbox allows; the host-runnable gates. Say which tests didn't run.

## Return

`git format-patch` from `neon/base-r83`, and `WrOS-Neon-result-r83.zip` with the patches,
`NEON_REPORT.md` and the check logs. In the report, one row per finding Q1 to Q8: **fixed** (test
name), **wording** (Q2) or **refactor** (Q4 to Q7, with your one-line view). Offer the zip as a
download here and paste `NEON_REPORT.md` in the chat.
