# WrOS, Neon round 98: the Daylight Slate day theme, and a brighter dim colour

New branch `neon/day-theme` from `development` (fetch first). Deliver a zip named
`WrOS-Neon-result-r98`.

## Disk and sandbox (read first)

Sandboxes have small disks. Shallow-clone only `development` (`git clone --depth 1 --branch
development`), set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, build with `-j2`,
and test only the crates you change. Clean `target/debug/incremental` if space runs low. If the
`zip` command is missing, package with Python's `zipfile` without asking.

## Context

The owner chose the visual look for WrOS's next release (from Neon's own round 84 mock-ups): a
day theme called **Daylight Slate**, while boot and the lock screen stay dark. Separately, the
dark theme's `dim` colour `#5f7a63` measures only about 4.1:1 on `#0e1511`, under WCAG AA, and must
rise to **`#7c9980`**. Read `AGENTS.md` and `CLAUDE.md` first. Find where the theme colours live
(`src/theme.rs`, and the palette type it uses, probably in `crates/grimoire-core`), how Settings
chooses a theme, and how the graphical desk and the console draw it.

## What to build

1. **Dim colour:** change the dark theme's `dim` from `#5f7a63` to `#7c9980` everywhere it is
   defined (search all of `src/`, `crates/`, `nixos/` and `assets/`), and keep any contrast tests
   passing (add one that checks dim on the dark background is at least 4.5:1).
2. **Daylight Slate**, as a day theme writers can choose in Settings next to the current theme:

   | Role | Colour |
   |---|---|
   | Background (canvas) | `#f2f5f3` |
   | Surface / panels / Inspector | `#e6ece8` |
   | Selection | `#cfe2d4` |
   | Body text | `#141f18` |
   | Accent | `#14592c` |
   | Dim / metadata | `#43574b` |
   | Warning / error | `#ad2215` |
   | Sun / incomplete | `#7c4c00` |
   | Moon / relation | `#0c5b63` |
   | Text on accent (badges) | `#f2f5f3` |
   | Borders (pick from) | `#becbc3`, `#a4b5aa`, `#ccd7d0` |

   Map every role the existing dark theme has onto one of these; if the dark theme has a role this
   table lacks, pick the closest and say so in your report. Every text/background pair must reach
   WCAG AA (4.5:1); test it with the existing `contrast` function.
3. **Boot and the lock stay dark:** the day theme must not change Plymouth, the sign-in screen,
   the lock screen or the console before sign-in. Only the writing app (and the graphical desk
   chrome it draws) follows the chosen theme.
4. **Help:** `23-settings.md` says the day theme exists and how to choose it (CLAUDE.md's style:
   casual, warm, plain, no em dashes, menu paths with `›`). CHANGELOG.md gets one rc36 line.

Off limits: the lock, sign-in, installer, updater, anything run as root, `flake.lock`, CI
workflows, new crates. Don't restyle layouts; only colours and the theme choice.

## Checks and delivery

`cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings` (or per crate
if disk forbids, saying so), and `cargo test` for the crates you touched. A zip named
`WrOS-Neon-result-r98` with `patches/` (`git format-patch` from the `development` commit you
started on), `logs/`, a few screenshots or text renders of the app in Daylight Slate if you can
make them, and `NEON_REPORT.md`: what you built, the role mapping, contrast numbers, test counts,
and notes. No credentials, nothing pushed.
