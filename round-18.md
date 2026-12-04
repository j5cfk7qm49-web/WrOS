# WrOS, Neon round 18: the sign-in look (#193) and the rc36 dependency facts

## 0. Tools and source

You are Neon, one of the agents working on WrOS, an offline writing appliance on NixOS. Claude
coordinates; Codex and you take tasks. Use your Linux code sandbox with network access. If Rust
isn't there, install the stable toolchain with rustup (the repo pins Rust 1.100; use 1.100.x), and
install what the Rust tests need from the distro (for example `pkg-config`, `libxkbcommon-dev`,
`libwayland-dev`, `libseat-dev`, `libpam0g-dev`). Run the Rust tests in parts and say which you
ran. Never ask for or use any password, token or key, and push nothing: return files.

```sh
git clone --branch neon/base-r18 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
cd wros && git log -1 --format=%H   # must print e1db4ae2b08547446f9ce19a7e08b4342f2c1945
```

Read `CLAUDE.md`, `AGENTS.md` (the routine for each RC and how work is shared) and
`docs/UPSTREAM.md` first. `docs/ROADMAP.md` says what rc36 holds.

Round 17's mock-ups went to the owner with the others. Thank you. Since then WrOS has released
rc34 (Plymouth start screen, the sway desk) and rc35 (fixes from the owner's laptop trial). This
round has two parts. Codex will check your work, then Claude reviews it.

## 1. Rules

Read section 1 of
https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-13.md and follow it,
except its scope and dependency lines and the `wros.wayland.enable` rule (sway is the default now). No `Cargo.toml`,
`Cargo.lock`, `flake.nix`, `flake.lock` or `nixos/pkgs/` changes. Don't touch Plymouth
(`nixos/plymouth/`, `nixos/scripts/wros-plymouth-plan`, `wros-initrd-append`), the lock, or the
update engine: others are working there this week.

## 2. Part A: the sign-in look, option C (#193)

The owner, on rc34's sign-in screen: "pretty ugly". rc34 draws the owner's 2x2 W r O S logo with
each box filled in its tile colour (`TileLogo` in `crates/wros-shell/src/logo.rs`, used by
`render_header` in `crates/wros-greeter/src/lib.rs` with `Some(3)` for sign-in, `None` for the
lock). The owner picked **Sign-in C · Same row** from Codex's mock-ups: one row of four coloured
outline tiles, W r O S, each with its bar below it, beside the clock and above the sign-in form.
The letters and outlines take the tile colours (`wros_shell::tile_colours::tile_colours`); the
inside of each tile is the panel's background, not a solid fill. The pictures are in this
branch's folder, at 1366x768:

- https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-18/signin-grimoire-c.png
  (the owner's dark theme, the one to match);
- https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-18/signin-light-c.png
  (a light theme);
- https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/round-18/signin-grimoire-a.png
  (another option, for contrast only: don't build it).

Do:
1. Draw sign-in as option C. The tiles use the same pixel tile glyphs the app's bar uses (the
   private-use tile glyphs in `crates/wros-graphics`), so the sway presenter draws them as pixel
   tiles; the text console falls back to plain bracketed letters as it does now. Keep the clock
   and the form where they are. The bars under the tiles are full at sign-in (start-up is done).
2. Leave the lock screen's header alone (`None` path), and leave `FILLED_INK` if anything else
   still uses it; remove only what becomes unused.
3. Tests: update the `TileLogo` unit tests to assert the outline row (colours per tile, no
   solid fill, bars full) at the sizes the greeter draws, and the existing greeter render tests at
   80x24 and 120x35. Name the VM test that screenshots sign-in (`wayland-greeter`, and
   `boot-seams` prints a sign-in frame) for Codex and Claude to run; you can't run VMs.
4. Help: if `assets/help/` describes the sign-in logo, update it. CHANGELOG: add a line under a
   `## 0.1.0~rc36` heading (create it above rc35): "Sign-in shows the W r O S tiles as a light
   row of outlines in your theme's colours (#193)."

## 3. Part B: the dependency facts for rc36 (report only, no patch)

The rc36 roadmap row says "newest everything". The owner must decide the major steps, and needs
facts. Use crates.io, docs.rs, GitHub release notes and changelogs. For each of these, give the
version WrOS pins now (read `Cargo.toml` and `Cargo.lock`), the newest release, and what the step
breaks: API changes WrOS's code would hit (name the files that use the crate), stored formats,
and anything a writer would see (due dates, grammar suggestions, citations, Markdown, motion):
- `fsrs` (spaced review scheduling: does replaying the same review history give the same due
  dates?);
- `harper-core`, `harper-brill`, `harper-pos-utils` (grammar checks; they move together);
- `loro` and its family (`loro-*`, `generic-btree`): **can loro 1.18 read documents and updates
  written by the newest loro?** WrOS rc35 uses 1.18, and **Go back** to rc35 must still open Brain
  files the new version wrote. Quote the project's own compatibility statement, and if you can,
  test it (a small Rust program writing with the new version, reading with 1.18);
- `biblatex`, `hayagriva` (citations, MLA 9 output), `pulldown-cmark` (Markdown), `tachyonfx`
  (motion effects).
Also: the newest NixOS release, whether it is newer than 26.05, and its support end date.
Give the work for each step in hours or days, and your recommendation, marked as yours.

## 4. Checks

`cargo fmt --all -- --check`, clippy `-D warnings`, the Rust tests (in parts, at least
`wros-shell` and `wros-greeter` in full), unpiped.

## What to return

One ZIP, `WrOS-Neon-result-r18.zip`, offered as a download in this chat, containing:

1. **`patches/0001-<slug>.patch` …** (Part A): small patches in order, each a unified diff with
   `a/` and `b/` paths from the repository root, made against the base commit plus the earlier
   patches, applying with `git apply --3way`. Begin each with one line `Subject: <what changed>`
   and a blank line. Text only, new files as full new-file diffs.
2. **`NEON_TESTS.txt`**: the VM tests to run, one per line.
3. **`NEON_REPORT.md`**: Part A: files changed, each test added and what it proves, exactly what
   you ran with each result, what you couldn't verify, candid risks. Part B: the dependency facts,
   each with its source linked.

Don't return the whole tree, and nothing from outside the repository.
