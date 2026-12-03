# WrOS, Neon round 17: mock-ups for #184 (the bar's clickable sections)

## 0. Tools and source

Same sandbox as before. You may `pip install Pillow` (or use the distro package) for the preview
script.

```sh
git clone --branch neon/base-r17 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros
cd wros && git log -1 --format=%H   # must print 1d568eed6379ca65a816df3d3a00a93b714f0240
```

Round 16 is in: everything passed on GitHub CI after a few fixes (the sandboxed reader needed the
`disk` group with a closed device policy to reopen its stick, two tests and the VM test's first
check were adjusted, and a flaky backup PTY test was fixed). Thank you.

## 1. This round

Make mock-ups for GitHub issue #184: the bottom bar's volume, Wi-Fi, battery and clock sections
should look clickable. **Mock-ups only: no product code is committed in this task.** Three
people are making sets independently (you, and two others); the owner will compare them and
pick. Make yours your own best design.

## The issue (owner, 2026-11-28)

> The volume, Wi-Fi, battery and time sections on the bottom bar are hard to read, and it isn't
> clear that they can be clicked (each opens its panel). New writers won't find the panels.
>
> Wanted (rc34), mock-ups first:
> - Each section reads as a control: its own small button-like cell with a little padding and a
>   background a step away from the bar's, so it stands apart from the text beside it.
> - A hover state under the mouse, and the same highlight when the keyboard reaches it.
> - A small cue that it opens something (for example a ▴ after the value), and clearer icons and
>   numbers at the Stream's size.
> - Works in every theme, in the text console (where it falls back to brackets or reverse
>   video), and with the screen reader text unchanged.
>
> Show two or three mock-ups (as with the rc30 layout) before building. Help:
> `01-getting-started.md` should say the bar's sections can be clicked or reached from the
> keyboard, and what each opens.

## What exists

- The bar: `src/app/overlays/bar/info.rs` (`InfoBar`, its items and `gauges`), with the rest of
  `src/app/overlays/bar/` (`mod.rs`, `panel.rs`, `tiles.rs`). Each item opens a panel.
- The rc30 owner previews were painted **from the real interface's cells**:
  `GRIMOIRE_PREVIEW=/tmp/preview.json cargo test --locked owner_preview -- --ignored`, then
  `python3 tools/unifont-preview.py /tmp/preview.json <out-dir>` (needs Pillow). Find the
  `owner_preview` test and see what it renders. Earlier mock-ups and their write-up:
  `docs/superpowers/specs/2026-11-25-bevelled-tiles-direction.md` and
  `docs/superpowers/specs/img/bevelled-tiles/`.
- The laptop is an HP Stream 11 (1366x768). WrOS draws Unifont (8x16 cells) natively; the text
  console is the fallback.

## What to make

1. **Two or three distinct variants** of the bar sections (different ideas, not small tweaks).
2. For **each** variant, rendered from the real interface (put your variant in a throwaway local
   change to the bar code, run the preview pipeline, then throw the code change away):
   - the whole screen at **80x24 and 120x35**, in the native Unifont look;
   - the same in the **text console** look (brackets or reverse video, as the issue says);
   - the **default theme and one light theme**;
   - states: normal; **hover / keyboard focus** on one section; **low battery**.
   - a close-up crop of just the bar at 2x or 3x scale, so the detail is visible.
3. A write-up, `docs/superpowers/specs/2026-12-02-184-bar-controls-<you>.md` (`<you>` as given
   below): each variant's idea, why, its trade-offs, how hover and keyboard focus look, the
   console fallback, how the screen-reader text stays unchanged, and what the help
   (`assets/help/01-getting-started.md`) would say. End with the variant you recommend and why.

Put the images in `docs/superpowers/specs/img/184-bar-controls/<you>/` with clear names (for
example `a-native-120x35-default-hover.png`). Keep each PNG small (indexed colour is fine).

## Limits

- Commit only the PNGs and the write-up. The bar code, the test and everything else must be
  back to the base commit in what you return.
- Don't change Cargo.toml or Cargo.lock. Pillow may be installed for the preview script only.
- No em dashes in the write-up; plain, short sentences.

## Your name for paths

`<you>` is `neon`: `docs/superpowers/specs/img/184-bar-controls/neon/` and
`docs/superpowers/specs/2026-12-02-184-bar-controls-neon.md`.

## What to return

`WrOS-Neon-result-r17.zip` with:
- `patches/0001-184-bar-controls-neon-mockups.patch`: one patch adding only the PNGs and the
  write-up. PNGs are binary, so for this round put them **as files** in the ZIP under
  `images/` (same names as in the write-up) instead of inside the patch, and make the patch add
  only the write-up.
- `NEON_REPORT.md`: how you rendered them (the exact commands), what you could not render and
  why, and anything the owner should know.
