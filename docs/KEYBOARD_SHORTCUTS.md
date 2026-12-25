# Keyboard shortcuts

Every key is in the help. Press `F1` and open *Every key*, or read
[24-every-key.md](../assets/help/24-every-key.md). Tests press each key in that
topic. The [printable reference](keyboard-reference.html) is made from it.

This page covers the shortcuts you can add yourself, the file they live in and
what a terminal can't do.

## Adding a shortcut

Open **Settings › Look and keyboard › Keyboard › Keyboard shortcuts**, choose an
action and press the new key.

- You can use `Ctrl+Alt+A` to `Ctrl+Alt+Z`, and `F10` to `F12`.
- Every other key is refused: plain letters, `Ctrl` with a letter, `Tab`, `Esc`
  and `F1` to `F9` keep their own jobs.
- A new shortcut adds to the built-in keys. It never removes one. The menu bar is
  the exception: give it another key and it lets go of `F10`. `Esc` still opens it.
- If the key already runs one of your shortcuts, the new choice replaces it.
- Your own shortcut wins over `Ctrl-Alt-S` and `Ctrl-Alt-E` on the graphical desk.

Two keys are set from the start:

| Key | Does |
|---|---|
| `F10` | Opens the menu bar |
| `F11` | Shows or hides the second pane |

`F12` is free. The outline has no key of its own.

## The file

Shortcuts are kept for each computer, not each project, in
`writingdeck/shortcuts.json` under Grimoire's data folder
(`~/.local/share/grimoire` on WrOS).

```json
{"version":1,"bindings":[
  {"chord":"F11","action":"secondary"},
  {"chord":"F12","action":"outline"},
  {"chord":"Ctrl+Alt+G","action":"system-settings"}
]}
```

You can edit it by hand. These are the actions:

`system-settings`, `tutorial`, `outline`, `secondary`, `focus`, `save`, `find`,
`palette`, `pinboard`, `pins` (the sidebar), `pin-current`, `journal`,
`scratchpad`, `handoff`, `productivity`, `measured-goals`, `calendar`,
`advanced-sprints`, `achievements`, `daily-challenges`, `story-spark` and
`menu-bar`.

The rules for the file:

- An unknown action, an unknown field, a version other than 1 or the same key
  twice makes the file invalid. WrOS leaves an invalid file as it is and uses
  the two keys above.
- If something else changes the file while WrOS runs, WrOS won't write over it.
- `F10` for the menu bar isn't written to the file. The code adds it unless the
  file gives `F10` to something else, or gives the menu bar another key.
- Older versions wrote a `dashboard` action. The dashboard is gone, so WrOS drops
  that line when it reads the file.

The actions are defined in
[shortcuts.rs](../crates/wros-sys/src/shortcuts.rs).

## What a terminal can't do

- Shortcuts follow the letter on the key after Linux has applied your layout.
  WrOS never maps letters a second time for Colemak.
- A terminal doesn't say which physical key you pressed. Where position matters,
  use the arrows or the function keys.
- A terminal may not tell `Ctrl-I` from `Tab`, or `Ctrl-M` from `Enter`. The menu
  and Find anything reach the same actions.
- On some layouts AltGr looks like `Ctrl+Alt`. Avoid a `Ctrl+Alt` shortcut on a
  letter you type with AltGr.
- The text console can't see `Super`. Use `Ctrl-K` there.
