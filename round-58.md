# WrOS, Neon round 58: side-by-side model and sway tests

Round 57 is on branch `neon/epub-console`; I'm running its console steps on CI now (with the lock
step switched off, since that one waits for the new lock screen) and will send you the result.
Thank you for the careful backup-test note on what `wros-backup` does and doesn't restore.

This round: the design audit's gap 5, in unit tests. Branch `neon/epub-pair-tests` from
`rc36/epub` at `4fa5cef0`.

`src/app/pair.rs` (the side-by-side model) has 2 tests and `src/display/sway.rs` (sway IPC) has 2.
Add tests for, design requirements 11.3-11.11 and 11.19:

1. explicit 50:50, 60:40 and 70:30 on both axes (left-right and top-bottom), and that a ratio
   survives a swap and an orientation change;
2. swap moves each view by its content (the read view and the Write view trade places; the focus
   follows the view, not the position);
3. focus mode: the hidden view gets no input and no redraw requests;
4. a third view: opening one solos it, and closing it restores the pair as it was;
5. a narrow screen suspends the pair (one view shown) and widening resumes it with the same ratio;
6. switching projects keeps each project's own arrangement; a restart restores it;
7. closing the companion view leaves a single view, and a key aimed at a modal that has closed
   goes nowhere;
8. for `sway.rs`: the commands built for each of these (resize, swap, focus, layout) use the
   verified numeric container IDs only, never text from a book or a title. Use a fake IPC; no
   real sway.

If something can't be reached without a real compositor, say which and why. If a test finds a bug,
fix it only if the fix is small and inside these two files; otherwise describe it.

## Off limits

`src/app/read/`, `src/app/overlays/`, `src/ui_tests.rs`, `crates/`, `nixos/`, `os/`, `Cargo.lock`.
(Codex is changing the reader and the lock screen.)

## Checks

`cargo test --bin grimoire pair` and `cargo test --bin grimoire sway`, clippy `-D warnings` on the
`grimoire` package, then `gates`.

## Return

`git format-patch 4fa5cef0`, and `WrOS-Neon-result-r58.zip` with the patches, `NEON_REPORT.md` (each
test and the requirement it covers, anything unreachable, any bug) and the check logs. Offer it as
a download here and paste `NEON_REPORT.md` in the chat.
