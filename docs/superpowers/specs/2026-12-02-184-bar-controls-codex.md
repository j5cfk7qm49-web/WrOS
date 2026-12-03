# Clickable bottom-bar controls for issue #184

Four buttons sit on the right of the upper bottom bar. The desk information stays on the left. Each button has its own background and padding. An upward triangle points to where the panel will open. The examples keep the current Wi-Fi, sound, battery and clock order.

The strips show normal, Sound hovered or focused, and 12% battery, from top to bottom. They are cropped from the 80×24 screens and scaled to 2×.

## A. Icon keys

![Icon keys in Grimoire, with normal, Sound highlighted and low battery states](img/184-bar-controls/codex/a-native-80x24-default-bar-2x.png)

Wi-Fi, sound, battery and the clock each have a small pixel icon. Heavier numbers make the values quick to scan. The darker keys have a separate cap for the triangle. The cap and the value are one target. Hover and keyboard focus fill the whole key with the theme accent. A low battery puts an exclamation point inside the icon and uses warning ink where contrast allows.

This is the denser design. It leaves more space for the draft status, but asks the writer to recognize four small pictures. The console spells out the gauges inside brackets and reverses the whole bracketed cell on hover or focus. Low battery uses red text there.

## B. Labeled buttons

![Labeled buttons in Grimoire, with normal, Sound highlighted and low battery states](img/184-bar-controls/codex/b-native-80x24-default-bar-2x.png)

Short labels make the controls readable at a glance. The clock keeps its familiar time format. Each rounded button has a continuous face and an upward triangle. The whole face takes the theme accent on hover or focus. Low battery gets a warning tint and an exclamation point beside the percentage. The digits and the neighboring buttons stay in place.

The labels take three more cells in the native examples. The rounded ends give each button a visible boundary even on a light bar. In the console, reverse video gives each button a flat rectangle. Hover or focus turns it white on blue. Low battery turns it white on red. This fallback uses the existing gauge strings verbatim.

## Full screens and close-ups

| Variant | Display | Theme | 2× strip | 80×24 | 120×35 |
| --- | --- | --- | --- | --- | --- |
| Icon keys | Native | Grimoire | [Bar](img/184-bar-controls/codex/a-native-80x24-default-bar-2x.png) | [Normal](img/184-bar-controls/codex/a-native-80x24-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-native-80x24-default-hover-focus.png) · [Low](img/184-bar-controls/codex/a-native-80x24-default-low-battery.png) | [Normal](img/184-bar-controls/codex/a-native-120x35-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-native-120x35-default-hover-focus.png) · [Low](img/184-bar-controls/codex/a-native-120x35-default-low-battery.png) |
| Icon keys | Native | Custom light | [Bar](img/184-bar-controls/codex/a-native-80x24-light-bar-2x.png) | [Normal](img/184-bar-controls/codex/a-native-80x24-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-native-80x24-light-hover-focus.png) · [Low](img/184-bar-controls/codex/a-native-80x24-light-low-battery.png) | [Normal](img/184-bar-controls/codex/a-native-120x35-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-native-120x35-light-hover-focus.png) · [Low](img/184-bar-controls/codex/a-native-120x35-light-low-battery.png) |
| Icon keys | Console | Grimoire | [Bar](img/184-bar-controls/codex/a-console-80x24-default-bar-2x.png) | [Normal](img/184-bar-controls/codex/a-console-80x24-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-console-80x24-default-hover-focus.png) · [Low](img/184-bar-controls/codex/a-console-80x24-default-low-battery.png) | [Normal](img/184-bar-controls/codex/a-console-120x35-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-console-120x35-default-hover-focus.png) · [Low](img/184-bar-controls/codex/a-console-120x35-default-low-battery.png) |
| Icon keys | Console | Custom light | [Bar](img/184-bar-controls/codex/a-console-80x24-light-bar-2x.png) | [Normal](img/184-bar-controls/codex/a-console-80x24-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-console-80x24-light-hover-focus.png) · [Low](img/184-bar-controls/codex/a-console-80x24-light-low-battery.png) | [Normal](img/184-bar-controls/codex/a-console-120x35-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/a-console-120x35-light-hover-focus.png) · [Low](img/184-bar-controls/codex/a-console-120x35-light-low-battery.png) |
| Labeled buttons | Native | Grimoire | [Bar](img/184-bar-controls/codex/b-native-80x24-default-bar-2x.png) | [Normal](img/184-bar-controls/codex/b-native-80x24-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-native-80x24-default-hover-focus.png) · [Low](img/184-bar-controls/codex/b-native-80x24-default-low-battery.png) | [Normal](img/184-bar-controls/codex/b-native-120x35-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-native-120x35-default-hover-focus.png) · [Low](img/184-bar-controls/codex/b-native-120x35-default-low-battery.png) |
| Labeled buttons | Native | Custom light | [Bar](img/184-bar-controls/codex/b-native-80x24-light-bar-2x.png) | [Normal](img/184-bar-controls/codex/b-native-80x24-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-native-80x24-light-hover-focus.png) · [Low](img/184-bar-controls/codex/b-native-80x24-light-low-battery.png) | [Normal](img/184-bar-controls/codex/b-native-120x35-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-native-120x35-light-hover-focus.png) · [Low](img/184-bar-controls/codex/b-native-120x35-light-low-battery.png) |
| Labeled buttons | Console | Grimoire | [Bar](img/184-bar-controls/codex/b-console-80x24-default-bar-2x.png) | [Normal](img/184-bar-controls/codex/b-console-80x24-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-console-80x24-default-hover-focus.png) · [Low](img/184-bar-controls/codex/b-console-80x24-default-low-battery.png) | [Normal](img/184-bar-controls/codex/b-console-120x35-default-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-console-120x35-default-hover-focus.png) · [Low](img/184-bar-controls/codex/b-console-120x35-default-low-battery.png) |
| Labeled buttons | Console | Custom light | [Bar](img/184-bar-controls/codex/b-console-80x24-light-bar-2x.png) | [Normal](img/184-bar-controls/codex/b-console-80x24-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-console-80x24-light-hover-focus.png) · [Low](img/184-bar-controls/codex/b-console-80x24-light-low-battery.png) | [Normal](img/184-bar-controls/codex/b-console-120x35-light-normal.png) · [Hover or focus](img/184-bar-controls/codex/b-console-120x35-light-hover-focus.png) · [Low](img/184-bar-controls/codex/b-console-120x35-light-low-battery.png) |

The screens come from the real Write desk in `owner_preview`, rasterized with WrOS's Unifont cell painter. The built-in presets are dark. The light example uses custom swatches and a cream canvas. The console examples use Grimoire's sixteen-color rendering, a black canvas and the same preview font.

Both variants derive the native faces from the bar color. The text reached at least 4.59:1 contrast in the bar in these previews. Hover and keyboard focus share one highlight state.

## Keyboard and speech

Give the bar one stop in the desk's Tab order. Use the left and right arrows to move between the visible buttons and Enter to open the highlighted panel. Escape closes the panel and returns focus to its button. The keyboard can also open the panels by name from Ctrl-K, as it does today.

Keep the existing gauge wording and panel names for speech. Treat the icons, arrow and warning mark as visual styling. A console reader can read the actual characters on the screen. Use B's reverse-video-only console styling when those characters are the speech source, so brackets or cue characters add nothing to the spoken text. These images exercise the drawing state. Keyboard navigation and speech need testing when the chosen variant is built.

## Proposed help wording

This would replace the upper bottom bar bullet under **The desk** in [Getting started](../../../assets/help/01-getting-started.md).

> The upper bottom bar shows where you are on the left. Click a button on its right to open a panel. With the keyboard, use `Tab` or `Shift-Tab` to reach the bar. Use `←` or `→` to choose a button, then press `Enter`.
>
> - **Wi-Fi** lists networks and gives you Wi-Fi controls.
> - **Sound** sets the volume, lets you mute it and shows music controls.
> - **Battery** shows charge and time left when available. It also has brightness controls.
> - **Clock** shows the date and calendar.

## Recommendation

Choose B. Its labels tell a new writer what each panel does at 80×24. Its warning stays visible beside the number and its console treatment preserves the exact text. The extra width is worth using where the desk has room.
