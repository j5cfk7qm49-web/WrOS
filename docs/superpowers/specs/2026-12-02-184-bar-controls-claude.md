# Clickable bar controls for #184 (Claude's set)

Three ideas for the bottom bar's Wi-Fi, sound, battery and clock sections. Every image is the real
interface at the Stream's own size (170×48 cells, 1366×768), drawn from `owner_preview`'s cells
with `tools/unifont-preview.py`. Only the bar's right-hand section is restyled; everything else is
what WrOS draws today.

Each close-up shows three states, top to bottom: **normal**, **Sound under the mouse or reached
with the keyboard**, and **battery low (12%)**. Mouse hover and keyboard focus look the same, as
the issue asks.

## Today

![Today's bar](img/184-bar-controls/claude/today-native-grimoire-bar-3x.png)

The four sections are dim text on the bar. Nothing says they can be clicked.

## A. Chips

![Chips](img/184-bar-controls/claude/a-chips-native-grimoire-bar-3x.png)

Each section sits on its own tile, a step lighter than the bar, with a cell of padding and a small
▴ on the right that says "this opens something". The values are in full-strength text, not dim.
Under the mouse or the keyboard the whole tile takes the theme's accent. A low battery turns the
battery tile red.

- Good: the clearest "these are buttons" of the three, and the biggest targets for a trackpad.
- Cost: the widest (about 50 cells), so a long project title on the left is cut sooner.

Nord: ![Chips in Nord](img/184-bar-controls/claude/a-chips-native-nord-bar-3x.png)
Rainbow: ![Chips in Rainbow](img/184-bar-controls/claude/a-chips-native-rainbow-bar-3x.png)

## B. Tray

![Tray](img/184-bar-controls/claude/b-tray-native-grimoire-bar-3x.png)

The four sections share one darker groove, split by thin rules, like a row of keys set into the
bar. The ▴ appears only on the section under the mouse or keyboard, which then takes the accent.
Every section keeps a cell free for it, so nothing moves when it appears. A low battery shows the
number in red with a "!".

- Good: the quietest and the narrowest (about 41 cells). It reads as one group of controls.
- Cost: the "it opens something" cue only shows once the writer points at it, so it helps less
  with first discovery than A or C.

Nord: ![Tray in Nord](img/184-bar-controls/claude/b-tray-native-nord-bar-3x.png)
Rainbow: ![Tray in Rainbow](img/184-bar-controls/claude/b-tray-native-rainbow-bar-3x.png)

## C. Pills

![Pills](img/184-bar-controls/claude/c-pills-native-grimoire-bar-3x.png)

Like A, but slimmer: half-cell caps instead of full padding, bold values, and the ▴ tucked against
the value. It keeps every section's cue visible while taking about 10 cells less than A.

- Good: a middle ground: always-visible cue, clear tiles, close to B's width.
- Cost: the bold values and tight ▴ are busier at a glance than A.

Nord: ![Pills in Nord](img/184-bar-controls/claude/c-pills-native-nord-bar-3x.png)
Rainbow: ![Pills in Rainbow](img/184-bar-controls/claude/c-pills-native-rainbow-bar-3x.png)

## The text console

The console can't draw tiles or ▴, so A and C fall back to brackets, and B to sections split by
`|`. The section under the keyboard is in reverse video, and a low battery is red.

- A and C: ![Console, brackets](img/184-bar-controls/claude/a-chips-console-bar-3x.png)
- B: ![Console, tray](img/184-bar-controls/claude/b-tray-console-bar-3x.png)

The console keeps its own words (`Wi-Fi 2/3`, `Vol 70%`, `Bat 76%`), so a screen reader reading
the console says the same as today: brackets and `|` are the only additions, and a reader skips
lone punctuation by default. In the native session nothing changes for speech: the gauge text and
panel names stay as they are, and the tiles, ▴ and "!" are drawing only.

## Keyboard

The issue asks for the same highlight when the keyboard reaches a section. A sensible way to get
there: one stop for the whole group in the desk's Tab order, ← and → to move between sections,
Enter to open the panel, Esc to close it and return to the section. That's a decision for the
build, and the help must then say it.

## Help

`assets/help/01-getting-started.md` would gain, in its part about the desk:

> The four little buttons at the right of the bottom bar open panels. **Wi-Fi** lists networks,
> **Sound** sets the volume, **Battery** shows the charge and brightness, and the **clock** shows
> the date. Click one, or press Tab until the bar is lit and use ← and → to pick, then Enter.

## Full screens

The whole Write desk in each state, in the default theme:
[A normal](img/184-bar-controls/claude/a-chips-native-grimoire-normal.png) ·
[A hover](img/184-bar-controls/claude/a-chips-native-grimoire-hover-sound.png) ·
[A low](img/184-bar-controls/claude/a-chips-native-grimoire-low-battery.png) ·
[B normal](img/184-bar-controls/claude/b-tray-native-grimoire-normal.png) ·
[B hover](img/184-bar-controls/claude/b-tray-native-grimoire-hover-sound.png) ·
[B low](img/184-bar-controls/claude/b-tray-native-grimoire-low-battery.png) ·
[C normal](img/184-bar-controls/claude/c-pills-native-grimoire-normal.png) ·
[C hover](img/184-bar-controls/claude/c-pills-native-grimoire-hover-sound.png) ·
[C low](img/184-bar-controls/claude/c-pills-native-grimoire-low-battery.png) ·
console: [A](img/184-bar-controls/claude/a-chips-console-normal.png) ·
[B](img/184-bar-controls/claude/b-tray-console-normal.png) ·
[today](img/184-bar-controls/claude/today-native-grimoire.png)

What these don't show: a light theme (WrOS's presets are all dark, so there was none to render
from), and how they feel under a real trackpad on the Stream.

## Recommendation

**A, chips.** The issue's problem is discovery: new writers don't find the panels. A says "button"
and "opens something" most plainly, in every theme and before the writer touches anything. If the
bar's width turns out tight for long project titles, C is the fallback that keeps the cue.
