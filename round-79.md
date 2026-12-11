# WrOS, Neon round 79: CodeRabbit's fifth round on the graphical desk (PR #242)

New branch `neon/desk-cr5` from `neon/base-r79` (fetch first). It is `rc36/desk-layout` at `4cfca220`.
This runs in a second chat while your other chat does round 78: they don't share files except the help noted below.

This is the fifth round of CodeRabbit findings on the graphical desk (up to four views arranged by
sway). Four earlier rounds were fixed in `77150e98`, `18beb36b`, `8002417d` and `4cfca220`. Their
briefs and reports are in the commit messages and tests of those commits (`git log -5`, tests named `desk_review_*`, `desk_round2_*` to `desk_round4_*`):
read the reports first for how the desk, screen-setup discovery and the narrow-view notice now
work, and the tests named there. Sway behaviour can be checked against the real pinned sway 1.12
in your sandbox (your round 76 ran headless sway).
Off limits: `src/app/overlays/bar/mod.rs`, `assets/help/27-the-menu.md`,
`assets/help/41-the-graphical-desk.md` (parallel View work), the lock and sign-in (`console_lock.rs`,
`lock.rs`, `crates/wros-wayland`, `nixos/scripts/wros-session-lock`), the installer, the updater,
anything run as root, `Cargo.lock`, `flake.lock`, CI workflows, new crates.

`4cfca220` is pushed; its VM run is in progress. CodeRabbit reviewed it and left thirteen more,
K1 to K13, in `round-79-findings.md` on the `neon/prompts` branch. K10 is Major (a dock layout replaced when the
edit's source view isn't on the dock). K6 asks for the no-follow (symlink) check when opening
layout records: treat that as a safety fix.

Same method: failing test first for real ones, smallest fix; reply with evidence for the rest.

- **K1 (Foot switching in *Every key*):** Foot is being dropped in rc36 (another branch removes the
  session). Don't add Foot wording; answer that, and fix only what's wrong for the graphical desk.
- **K2 (27-the-menu.md):** that file is still reserved for the parallel View work. Put the exact
  wording in your report instead.
- **K10:** if the connected setup's layout doesn't contain the source view, keep that layout
  unchanged and tell the writer (a short status message) instead of building a new pair. Don't add
  a new chooser box.

## Checks

As in round 77: your preinstalled toolchain for `cargo fmt`, clippy `-D warnings` on the `grimoire`
bin with tests, the targeted tests (all `desk_*` tests, `app::layout`, `ui_tests` help tests) and the
full `grimoire` bin suite where your sandbox allows; the host-runnable gates. Say which tests need
our Nix checks and didn't run.

## Return

`git format-patch` from `neon/base-r79`, and `WrOS-Neon-result-r79.zip` with the patches,
`NEON_REPORT.md` and the check logs. In the report, one row per finding, K1 to K13: **fixed**
(test name) or **answered** (reply text, ready to post, with its evidence). Offer the zip as a
download here and paste `NEON_REPORT.md` in the chat.
