# WrOS, Neon round 19: rc29's segmented progress bar, scaled to the screen (#183)

## 0. Tools and source

Same sandbox and setup as round 18
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-18.md, section 0 and
section 1's rules). Start from a fresh clone:

```sh
git clone --branch neon/base-r19 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros19
cd wros19 && git log -1 --format=%H   # must print e1db4ae2b08547446f9ce19a7e08b4342f2c1945
```

Read `CLAUDE.md`, `AGENTS.md` (the routine for each RC and how work is shared) and
`docs/UPSTREAM.md` first. Your round 18 work is not in this base: don't carry it over. Codex
checks this round's result, then Claude reviews it.

Off limits this round (others are working there): Plymouth and start-up (`nixos/plymouth/`,
`nixos/scripts/`), the lock and the greeter (`crates/wros-greeter`, `crates/wros-wayland`,
`crates/wros-shell/src/logo.rs`), the update engine, `Cargo.toml`, `Cargo.lock`, `flake.*` and
`nixos/pkgs/`.

## 1. The issue (owner, 2026-11-28, on rc32)

> The project progress bar on the lower bottom bar is too big. rc30's layout made it a long bar
> that uses all the free width (design: `docs/superpowers/specs/2026-11-25-rc30-interface-layout-design.md`,
> "Lower bottom bar"), and rc32's widget rework (`213e3a47`, `src/app/overlays/bar/progress.rs`)
> changed how it's drawn. The owner preferred rc29's design.
>
> Wanted:
> - rc29's look: the segmented bar as `v0.1.0-rc29` drew it (see `git show v0.1.0-rc29:src/ui.rs`,
>   the focus/status line's ten segments).
> - A width that scales with the screen instead of filling the free space: a share of the screen
>   width (proposal: about 12% of the columns), never fewer than rc29's ten segments and never
>   more than a cap (proposal: 24), so it reads the same on the Stream and on a big monitor.
> - The total over the target, today's words and the sprint stay where they are.
>
> Tests: the bar's cell count at 80, 120 and 240 columns; the console and glyph renderings; focus
> mode unchanged.

The base has the tags (`git fetch --tags` if your clone lacks `v0.1.0-rc29`).

## 2. Do

1. Draw the bar as rc29's segments, with the width rule above (12% of the columns, at least 10,
   at most 24 segments). Keep the words, target, today's words and the sprint where they are. Use
   the same characters rc29 used, in the theme's colours. Under sway the app draws glyphs as
   pixels; on the text console it falls back as the rest of the bar does: check both.
2. Tests (beside the code, or in `src/ui_tests.rs` / `src/shell_ui_tests.rs` where the bar is
   rendered): the segment count at 80, 120 and 240 columns; filled segments for 0 %, a middle value,
   100 % and over the target; focus mode unchanged; the console rendering.
3. Help: if `assets/help/` describes the bar's look, update it. CHANGELOG: under
   `## 0.1.0~rc36` (create it above rc35), "The project progress bar is rc29's segmented bar
   again, sized to your screen (#183)."

## 3. Checks

`cargo fmt --all -- --check`, clippy `-D warnings`, the Rust tests in parts (at least the app's
bar and UI tests in full), unpiped.

## What to return

One ZIP, `WrOS-Neon-result-r19.zip`, offered as a download in this chat: `patches/0001-….patch`
(format as in round 18's "What to return"), `NEON_TESTS.txt` (VM tests to run, or "none"), and
`NEON_REPORT.md` (files changed, tests and what each proves, what you ran with results, what you
couldn't verify, a before/after rendering of the bottom bar at 80 and 120 columns as text).
