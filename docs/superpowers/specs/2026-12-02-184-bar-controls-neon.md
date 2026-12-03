# Bottom bar clickable controls (#184), Neon mock-ups

Status: **mock-ups for owner review, 2026-12-02.** No product code is changed yet.

Today the bottom bar (`InfoBar` in `src/app/overlays/bar/info.rs`) draws Wi-Fi, volume, battery and the clock in `t.dim` on the same `t.border` band as the bar itself. On the HP Stream 11 (1366x768, 8x16 Unifont cells), the numbers blend into the band and give no hint that clicking any of them opens a panel.

Baseline (current bar, 3x close-up): `img/184-bar-controls/neon/current-closeup-default-3x.png` (normal and 11% low battery), full screen `img/184-bar-controls/neon/current-native-120x35-default.png`.

All three variants below were rendered from the real `InfoBar` widget through `owner_preview` and `tools/unifont-preview.py`. Because all 19 built-in presets in `crates/wros-shell/src/grimoire_theme.rs` are dark, the light-theme shots use a Custom light palette ("Paper", `#f6f1e7` ground, `#dfd6c5` bar band, `#8c5a2b` accent) to check contrast on light backgrounds.

## Variant A: Recessed pills

**Idea.** Put each control in its own recessed cell set into the bar band, with one space of padding on each side, a one-cell bar-band gap between controls, and a quiet `▴` after each value to show that a panel opens upward. Icons (`♪`, `▮`) use `t.accent`, values use `t.text`, and `▴` uses `t.dim`. The pill surface steps 22 RGB units darker than the bar band on dark themes (and 20 units darker on light themes) so it stays distinct even on themes where `t.sel == t.border` (Dracula, One Dark, Monokai).

**Hover and keyboard focus.** The whole pill fills with `t.accent` and switches to bold high-contrast ink (near-black on bright accents, near-white on dark accents), matching `light_panel_row` in `panel.rs`. Both mouse hover and keyboard focus use the exact same highlight.

**Low battery.** Below 15% (discharging), the battery pill blends 28% `t.warn` into the pill surface and draws the icon, percentage and `▴` in bold `t.warn`.

**Text console fallback.** Square brackets around each control: `[Wi-Fi 2/3] [Vol 70%] [Bat 76%] [14:07]`. Brackets sit in `t.dim` and values in `t.text`. Hover or keyboard focus applies `REVERSED | BOLD` to the whole bracketed control. Low battery switches the battery control to bold `t.warn`.

**Trade-offs.**
- Matches the top bar's recessed `W r O S` view tiles, so the whole chrome speaks one visual language.
- Fits all four controls at 80x24 (38 cells total, leaving 40+ cells for the left info text).
- Less visual separation between icon and number than Variant B.

**Images.**
- 3x close-ups: `img/184-bar-controls/neon/a-closeup-default-3x.png`, `img/184-bar-controls/neon/a-closeup-light-3x.png`, `img/184-bar-controls/neon/a-closeup-console-3x.png`
- Native 120x35 (default): `img/184-bar-controls/neon/a-native-120x35-default-normal.png`, `img/184-bar-controls/neon/a-native-120x35-default-hover.png`, `img/184-bar-controls/neon/a-native-120x35-default-lowbat.png`
- Native 80x24 (default): `img/184-bar-controls/neon/a-native-80x24-default-normal.png`, `img/184-bar-controls/neon/a-native-80x24-default-hover.png`
- Native light (Paper): `img/184-bar-controls/neon/a-native-120x35-light-normal.png`, `img/184-bar-controls/neon/a-native-120x35-light-hover.png`, `img/184-bar-controls/neon/a-native-120x35-light-lowbat.png`, `img/184-bar-controls/neon/a-native-80x24-light-normal.png`
- Text console: `img/184-bar-controls/neon/a-console-120x35-normal.png`, `img/184-bar-controls/neon/a-console-120x35-hover.png`, `img/184-bar-controls/neon/a-console-120x35-lowbat.png`, `img/184-bar-controls/neon/a-console-80x24-normal.png`, `img/184-bar-controls/neon/a-console-80x24-hover.png`

## Variant B: Split keycaps (icon badge + value plate)

**Idea.** Treat each control as a two-part appliance keycap. The left half is an accent-tinted icon cap (`t.accent` blended into the bar band, bold `t.accent` glyph; the clock gains `◷`). The right half is a recessed value plate (`t.text` digits plus `▴` in `t.dim`). The colour boundary separates icon from number without adding extra punctuation, which makes both easier to scan at 1366x768.

**Hover and keyboard focus.** Cap and plate merge into one solid `t.accent` button with bold high-contrast ink.

**Low battery.** The battery icon cap flips to solid `t.warn` with contrasting ink, while the value plate stays recessed with bold `t.warn` digits (`11%▴`). It reads like a hardware warning lamp without flooding the whole bar.

**Text console fallback.** Reverse-video label caps (`Wi-Fi`, `Vol`, `Bat`, `Time`) followed by plain values (`2/3`, `70%`, `76%`, `14:07`). Hover or keyboard focus reverses the whole control and adds `^` (` Vol 70%^ `). Low battery reverses `Bat` in bold `t.warn` and highlights `11%` in bold `t.warn`.

**Trade-offs.**
- Strongest icon and number legibility on the Stream's screen, and the clearest low-battery indicator.
- Widest of the three (42 cells at 80x24). All four controls still fit at 80x24, though long scene status text truncates slightly earlier.
- Busier visually than Variant A because it introduces a second surface tone on the bottom bar.

**Images.**
- 3x close-ups: `img/184-bar-controls/neon/b-closeup-default-3x.png`, `img/184-bar-controls/neon/b-closeup-light-3x.png`, `img/184-bar-controls/neon/b-closeup-console-3x.png`
- Native 120x35 (default): `img/184-bar-controls/neon/b-native-120x35-default-normal.png`, `img/184-bar-controls/neon/b-native-120x35-default-hover.png`, `img/184-bar-controls/neon/b-native-120x35-default-lowbat.png`
- Native 80x24 (default): `img/184-bar-controls/neon/b-native-80x24-default-normal.png`, `img/184-bar-controls/neon/b-native-80x24-default-hover.png`
- Native light (Paper): `img/184-bar-controls/neon/b-native-120x35-light-normal.png`, `img/184-bar-controls/neon/b-native-120x35-light-hover.png`, `img/184-bar-controls/neon/b-native-120x35-light-lowbat.png`, `img/184-bar-controls/neon/b-native-80x24-light-normal.png`
- Text console: `img/184-bar-controls/neon/b-console-120x35-normal.png`, `img/184-bar-controls/neon/b-console-120x35-hover.png`, `img/184-bar-controls/neon/b-console-120x35-lowbat.png`, `img/184-bar-controls/neon/b-console-80x24-normal.png`, `img/184-bar-controls/neon/b-console-80x24-hover.png`

## Variant C: Docked shelf tabs

**Idea.** Group the right-side controls into a single raised control tray separated from the scene info by a vertical bar (`│`). Each tab sits on a surface one step lighter than the bar band (18 to 20 RGB units up), divided by thin `│` rules in the band colour, with `▴` in `t.accent` right after each value to mark an upward drawer.

**Hover and keyboard focus.** The focused tab fills with `t.accent`, switches to bold underlined high-contrast ink, and turns `▴` into a larger filled `▲`.

**Low battery.** The battery tab blends 30% `t.warn` into the raised tab surface with bold `t.warn` text and `▴`.

**Text console fallback.** Pipe-delimited shelf cells: `| Wi-Fi 2/3 | Vol 70% | Bat 76% | 14:07 |`. Hover or keyboard focus applies `REVERSED | BOLD` to the active cell between its pipes. Low battery switches `Bat 11%` to bold `t.warn`.

**Trade-offs.**
- Most compact layout (34 cells total at 80x24), preserving maximum room for scene metadata.
- Clean desktop-tray silhouette that clearly separates prose info on the left from system controls on the right.
- Contiguous tabs read slightly more like a segmented bar than four separate buttons, and the underline on hover touches the bottom of `♪` and `▲` in 16-pixel Unifont.

**Images.**
- 3x close-ups: `img/184-bar-controls/neon/c-closeup-default-3x.png`, `img/184-bar-controls/neon/c-closeup-light-3x.png`, `img/184-bar-controls/neon/c-closeup-console-3x.png`
- Native 120x35 (default): `img/184-bar-controls/neon/c-native-120x35-default-normal.png`, `img/184-bar-controls/neon/c-native-120x35-default-hover.png`, `img/184-bar-controls/neon/c-native-120x35-default-lowbat.png`
- Native 80x24 (default): `img/184-bar-controls/neon/c-native-80x24-default-normal.png`, `img/184-bar-controls/neon/c-native-80x24-default-hover.png`
- Native light (Paper): `img/184-bar-controls/neon/c-native-120x35-light-normal.png`, `img/184-bar-controls/neon/c-native-120x35-light-hover.png`, `img/184-bar-controls/neon/c-native-120x35-light-lowbat.png`, `img/184-bar-controls/neon/c-native-80x24-light-normal.png`
- Text console: `img/184-bar-controls/neon/c-console-120x35-normal.png`, `img/184-bar-controls/neon/c-console-120x35-hover.png`, `img/184-bar-controls/neon/c-console-120x35-lowbat.png`, `img/184-bar-controls/neon/c-console-80x24-normal.png`, `img/184-bar-controls/neon/c-console-80x24-hover.png`

## Screen-reader text

All three variants keep `Gauges::items` (`src/gauges.rs`) unchanged. Padding spaces, background colours, `▴` / `▲` drawer cues, `◷`, brackets and `|` dividers are added only inside `InfoBar::render` when painting Ratatui cells. Any spoken or accessible label built from `Gauges` or `Item` continues to read the same plain values ("Wi-Fi 2/3", "Vol 70%", "Bat 76%", "14:07") without extra punctuation or triangles.

## Proposed help update (`assets/help/01-getting-started.md`)

Replace line 14 of `assets/help/01-getting-started.md` with:

> - **The upper bottom bar**, with information about where you are on the left and clickable controls for Wi-Fi, sound, battery and the clock on the right. Click any control, or reach it from the keyboard through the menu bar (`Esc`, then move to the bottom controls), to open its panel: Wi-Fi switches networks and radio, sound adjusts volume and mute, battery shows charge and power options, and the clock shows the date and time settings.

(The exact keyboard shortcut in parentheses will match the final rc34 implementation once keyboard focus wiring is added.)

## Recommendation

**Recommend Variant A (Recessed pills).**

Variant A solves every point in issue #184 with the least visual noise on a writing appliance. Each section reads immediately as an independent clickable button with clear padding, crisp `t.text` numbers, an accent icon and a quiet `▴` cue. It shares the exact recessed-surface language of the top bar's `W r O S` tiles, uses the same `t.accent` highlight as `panel.rs` for hover and keyboard focus, adapts cleanly to both dark and light themes (including themes where `t.sel == t.border`), fits all four controls at 80x24, and falls back to simple `[brackets]` with reverse-video focus in the text console. If the owner wants stronger separation between icons and numbers (or a louder low-battery flag), Variant B's solid warning cap on low battery could also be adopted inside Variant A.
