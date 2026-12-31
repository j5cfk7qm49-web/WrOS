# Settings

Open **Settings › System › Display** in the graphical writing session and
choose **Night light and automatic brightness**. Night light starts with a neutral day (6500 K)
and a warmer night. Lower either temperature for warmer light, or set both
temperatures to the same value to stay warm all day. Your saved Warm screen
choice from an older WrOS becomes the same day and night setting.

Night light follows sunrise and sunset using the time zone saved on this
machine. When WrOS cannot find the location or a sunrise and sunset, Display
shows a notice and uses 07:00 to 19:00 local time for daytime. Night light
also covers the lock screen.

Choose **Preview choice** after adjusting night light. Choose **Keep these
display settings** within 15 seconds, or press Esc to restore the previous
colors. Unconfirmed changes revert even if the writing app closes. To turn
night light off, change the switch, preview it and keep it. Turning it off
restores the display's standard colors. When you leave the graphical desk,
WrOS tries to restore standard colors and returns to sign-in even if the
display takes too long to answer. The console's **Warm screen** has one
temperature and strength, with the same preview. It applies when you write on the
text console, and sign-in always starts with standard colors.

**Start screen** lets you choose the WrOS picture or plain text at startup.
If WrOS couldn't make its picture ready, **Prepare the start screen again** appears there and tries once more.
**Graphical session** changes how the writing desk opens at your next sign-in.
If the desk falls back to the console twice, turn this on when you want to
try the graphical desk again.

**Automatic brightness** starts off. Turn it on and WrOS adjusts a supported
laptop backlight as the screen gets brighter or darker. Set the brightness
by hand whenever you like. WrOS uses your adjustment as a new starting point.
**Webcam for room light** is a separate switch, off until you allow camera
access. It starts with a brightness for a dark, dim, normal and bright room,
and learns your own from your brightness adjustments. WrOS uses screen
contents again if the camera is unavailable. Turning automatic
brightness off also turns the webcam off.

The *Settings* menu opens Settings on one of its six groups, in a box over the page: Writing, Look and keyboard, System, Backups and accounts, Updates and recovery, and Music. `Esc` steps back a page, and closes it from the first. Switches stay on screen to show their new state, and each row says what it does while it's highlighted. The mouse works here too: click a row, or click outside the box to close it. Press `F1` for help in Settings; `?` does not open help on Settings screens where text entry can happen. These rows from older versions now live in Settings' pages:

- **Themes…**: the twenty themes, including **Daylight Slate** for daytime writing, and your own (see *Themes*). Open *Settings › Look and keyboard › Look › Themes…* or press `F9`, move to **Daylight Slate** to preview it live, and press `Enter` to keep it. Start-up, sign-in and the lock screen stay dark.
- **Music** in *Settings › Music* cycles sources and signs in to your Jellyfin or Plex server. The Music view in the clearing does the same (see *Music*).
- **Writing goals**, **Daily challenges** and **Draft milestones** are under *Goals*. See *Recorded edits, goals and daily challenges*.
- **Turn spellcheck on / off**.
- **Spelling**: American, British, Canadian or Australian English (see *Spelling*).
- **Words spellcheck was taught…** is under *Editor*. Press `d` on a word to take it back. See *Spelling*.
- **Turn tree icons on / off**: a small symbol beside each row of the outline.
- **Line width**: how wide the prose runs: 60, 72, 80 or 100 columns, or the whole pane.
- **Formatting while typing**: *shown* makes italics italic and headings bold on the page; *signs* shows the stars and signs in the file instead (see *Writing*).
- **Headings while typing**: *bold*, *big letters* or *the book's font* (see *Writing*).
- **Outline while writing**: *beside the page*, or *only when you go to it*, which gives the chapter the screen.
- **Turn typewriter scrolling on / off**: in focus mode, keep the line you're writing mid-screen (see *Focus mode*).
- **Reading voice…**: the voice for *Read aloud* (see *Revision*). Its speed is set while it reads, with `-` and `+`.
- **Manuscript look…**: the submission manuscript's format (see *Compile*).
- **Paperback look…**: the printed book's page size, font and size of text (see *Paperback & EPUB*).
- **Ebook details…**: the cover, description, ISBN and the rest a shop asks for. If a cover outside the project could not be copied, save the details again when the picture is available.
- **Author details…**: your name and contact block for the title page.

Open **Settings › Look and keyboard › Keyboard › Keyboard shortcuts** to give an
action a `Ctrl-Alt` letter or a function key from `F10` through `F12`. `F12` is
available for an alias. Shortcuts use the letters from your active keyboard layout.
**Keyboard layout**, on the same page, lets you try a layout for 15 seconds before you keep it. The **First-run
keyboard layout wizard** is the one you saw when WrOS was new.

Settings are remembered in `~/.config/grimoire/`, and the manuscript's look, the paperback's, the ebook's details and your author details are kept in the project's `project.toml`, so they travel with it.

Press `f` in *Tools › Progress › Edits…* to change whether footnotes count toward the project total and today's words in the lower bar and on the Progress page. See *Recorded edits, goals and daily challenges*.

The rest of the System pages are in *WrOS*: Wi-Fi, the lid and the battery, the clock and storage. Changing your password is there too. Backups and Google Drive are in *Sync & conflicts*.

In the recovery menu, restoring from Google Drive asks before starting the network. If you decline or the network cannot start, WrOS leaves your project alone. Local restores need no network.

On an installed laptop, open **Settings › Updates and recovery › Updates** and choose **Firmware for a new device** after plugging in a device that needs firmware. WrOS can get matching firmware from the update site or, when offline, from a WrOS USB stick. Let an update's backup and staging finish, then install or cancel the staged update before adding device firmware. See *WrOS*.
