# Settings

**WrOS Settings → System → Display → Warm screen** offers an offline blue-light
filter on supported displays. Start at 2200 K for very warm light, or choose
1000–6500 K and adjust strength. Turn it on, choose Preview, then Keep within
15 seconds. Esc/Cancel restores the previous colors; an independent timer also
restores unconfirmed changes if WrOS exits. Off restores the original color
curves. Unsupported drivers report unavailable and leave the screen unchanged.

The *Settings* menu opens Settings on one of its six groups, in a box over the page: Writing, Look and keyboard, System, Backups and accounts, Updates and recovery, and Music. `Esc` steps back a page, and closes it from the first. Switches stay on screen to show their new state, and each row says what it does while it's highlighted. The mouse works here too: click a row, or click outside the box to close it. These rows from older versions now live in Settings' pages:

- **Themes…**: the nineteen themes and your own (see *Themes*). Also `F9`.
- **Music** in *Settings › Music* cycles sources and signs in to your Jellyfin or Plex server. The Music view in the clearing does the same (see *Music*).
- **Turn spellcheck on / off**.
- **Spelling**: American, British, Canadian or Australian English (see *Spelling*).
- **Words spellcheck was taught…** is under *Editor*. Press `d` on a word to take it back. See *Spelling*.
- **Turn tree icons on / off**: a small symbol beside each row of the outline.
- **Line width**: how wide the prose runs: 60, 72, 80 or 100 columns, or the whole pane.
- **Turn typewriter scrolling on / off**: in focus mode, keep the line you're writing mid-screen (see *Focus mode*).
- **Reading voice…**: the voice for *Read aloud* (see *Revision*). Its speed is set while it reads, with `-` and `+`.
- **Manuscript look…**: the submission manuscript's format (see *Compile*).
- **Author details…**: your name and contact block for the title page.

Open **Settings › Look and keyboard › Keyboard › Keyboard shortcuts** to give an
action a `Ctrl-Alt` letter or a function key from `F10` through `F12`. `F12` is
available for an alias. Shortcuts use the letters from your active keyboard layout.

Settings are remembered in `~/.config/grimoire/`, and the manuscript's look and your author details are kept in the project's `project.toml`, so they travel with it.

On an installed laptop, open **Settings › Updates and recovery › Updates** and choose **Firmware for a new device** after plugging in a device that needs firmware. WrOS can get matching firmware from the update site or, when offline, from a WrOS USB stick. Let an update's backup and staging finish, then install or cancel the staged update before adding device firmware. See *WrOS*.
