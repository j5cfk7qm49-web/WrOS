# Find & replace

## In this scene

`Ctrl-F` (or *Edit › Find and replace…*, or *Find in this scene* in `Ctrl-K`) opens a find bar under the prose. Matches light up as you type.

- `Enter` or `↓` goes to the next match, `↑` to the one before.
- `Tab` moves to the **replace** box. `Enter` there replaces the current match; `Ctrl-R` replaces every match in the scene.
- `Esc` closes the bar.

## In the whole project

`Ctrl-F` a second time (or `/` in the outline, or *Edit › Search the whole project…*) searches every scene and note, grouped by part and chapter. In `Ctrl-K`, choose *Find in the whole project*.

- `↑` `↓` choose a match and `Enter` goes to it. The search waits for you: `Ctrl-F` twice (or `/` in the outline) comes back to the same list, on the same match. `Esc` in the list ends the search.
- `Tab` moves to the replace box. `Enter` there changes the highlighted match and leaves the rest, the same as in a scene, and the highlight moves on to the next one.
- `Ctrl-R` replaces every match across the project. It asks first: `y` to go ahead, anything else to cancel.

If a scene changes while the list or confirmation is open, WrOS refreshes the matches and asks you to confirm again before changing anything.

## Whole words and capitals

Replacing a name keeps a raised apostrophe like ʼ. This works even if you type an accent separately.

Find matches **whole words in their exact case** unless you say otherwise, so replacing "Ann" never touches "planned".
It finds a word even when only part of it is italic or bold.

- `Ctrl-W` (or `Alt-W`) switches between whole words and inside words.
- `Ctrl-E` (or `Alt-C`) switches between exact case and any case.

The bar shows which is on.

## Quotes, dashes and accents

Type them the way your keyboard has them. `don't` finds *don’t* in a draft that came from Word, and `"Stop"` finds *“Stop”*. `...` finds *…*, and `--` finds *—*. An é is an é, however a file spells it.

- What goes in matches what was there. When the match includes curly quotes, WrOS curls quotes in the replacement too.
- "Don" is not a word of its own in "Don't", so a new name never makes a "Bob't". "Don's" does become "Bob's".
- A scene break is found only as a whole. Turn every `--` into a long dash, and the `---` between your scenes stays.

## Undoing a replace

A replace across the whole project, of one match or all of them, is **one step**: `Ctrl-Z` puts every scene back (from the outline, or from the page if you haven't typed since). Each scene's previous version also goes to its history first. If WrOS can't save a history copy for any scene first, it cancels the replace and leaves every scene untouched.

If automatic backups are set up, a project-wide replace counts as a save and triggers a backup after a short pause.
