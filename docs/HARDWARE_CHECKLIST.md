# HP Stream hardware checklist

The NixOS VM checks cover installation, generation updates and installed services.
Record their results for the candidate separately. These checks need the real
laptop: an HP Stream 11 (Celeron N4000, 4 GB, Intel UHD 600,
RTL8822BE Wi-Fi, 32 GB eMMC). Run them on each release candidate before it
becomes a final release, and after any change to power, Wi-Fi, the console or
the boot.

Use a disposable project for anything that types, locks or suspends. Never test
against the real manuscript. The tutorial's `d` key (**Help › Interactive
tutorial…**) makes a safe demo project; Open another project returns to yours.

Write the result of each check in the table at the end, with the release, the
date, and anything odd. "Pass" means every line under **Pass when** held.

## 1. Typing and speed

1. Unplug the charger. Open the disposable project and type for ten minutes at
   your normal speed, including fast bursts and held keys.
2. Move between scenes, open the corkboard and Settings, and come back.

**Pass when:** no character is lost, doubled or out of order; the cursor never
lags behind your typing; moving around feels no slower than on AC.

For EPUB filing, use a DRM-free sample on a removable USB stick. Open **read**,
choose **Add an EPUB…**, and confirm the import with Wi-Fi off. Repeat with
Cancel during copying. Verify the completed book appears under Commonplace's
`Books/`, the cancelled copy leaves no attachment, and WrOS releases the
USB mount after either outcome.

  Open the imported EPUB with Wi-Fi off. Check Contents, book search and a
  linked note. Bookmark a passage, switch to Write and back, then close and
  reopen the book. Repeat on the text console with a picture caption and
  check that the passage and bookmark are still available. With a long section,
  scroll several screens, press End, and check that search and selection work
  near the end and after resizing.

  On the graphical desk, scroll an illustrated page through both edges of
  the reading area, then open the menu over it. Check the caption, clipping
  and that the menu stays legible. Turn a single-picture fixed page and a
  fixed page with text. Record peak memory, page-turn latency and idle CPU
  with Wi-Fi off on the HP Stream, including a refused oversized image.

With Write and Study open on the graphical desk (or three views such as Write
beside read over Outline), open Find anything in Write and click another view.
Keep typing in the box, then press Esc. Check that Write takes the next key
and that Ctrl-Alt-Arrows move focus between views.
With three views open, press Ctrl-Alt-Tab twice quickly and check that focus
advances two views.
Open Find while the active view is wide enough. Leave the cursor in the
middle of the query. Use an external display resolution change to bring the
tile below 34 columns or 10 rows. Check that typing and Enter leave the
hidden box alone, then check that Esc closes it.

Restore the display size and repeat with a fresh Find box. This time press
Ctrl-D to give it the screen. Check that typing continues at the original
cursor position and that F1 opens help once the view has room.

With three views in a row, move a divider and check that the other one
stays in place, including when the adjacent tile has reached its minimum.

Save different arrangements on the laptop and on a dock. Start an EPUB import
review or **Correct EPUB**, connect the dock, and disconnect it again before
confirming. Check that the confirmation stays open and the laptop arrangement
is still active afterwards. Repeat while leaving the dock connected and check
that its saved arrangement opens after confirmation.
Repeat with an unfinished bookmark label and with a search query. Finish the
bookmark or close Find and check that WrOS then restores the connected layout.
Repeat with **Choose an EPUB** or **Find the EPUB again…** open.
Move a divider just before opening Find and connecting the dock. Unplug the
dock, close Find, then reopen the project to check that the laptop kept the
divider position it applied. Close down to read, open a different EPUB, and
check that read stays in place and remembers that EPUB when the project reopens.

## 2. Lid, lock and sleep

1. On battery, type a sentence in the disposable project and close the lid
   straight away. Wait a minute, then open it.
2. Unlock with your password. Check the sentence.
3. Repeat on AC power.
4. Settings › System › Battery and power › **Lock and suspend**, then wake the
   laptop with the power button and start typing the password as soon as the
   lock screen is visible. The first password character should register.
5. Settings › System › Battery and power › **Lock writing session**, close the
   lid while it is locked, then open it.
6. Without restarting, close and open the lid twice more.
7. Settings › System › Battery and power › **When the lid closes**: set it to
   *lock, stay awake* and close the lid; then *do nothing* and close the lid.
   Set it back to *lock and sleep*.
8. With Night light on, plug in HDMI while locked. Unplug it, reconnect it
   and repeat a sleep and wake with both displays. Check the first image on
   each output, the theme, Colemak and the Caps Lock indicator.
9. On the internal panel, record at least 20 warm lock and unlock cycles
   and five first cycles after sign-in. Time from the lock action to a visible
   form, and from Enter to a visible desk that takes the next key. Compare
   wrong-password delay with rc35. Record combined idle PSS for the locker,
   supervisor and its recovery watcher once both buffers have been used.
   Record sway's PSS separately, and peaks during PAM, HDMI attach and resize.

The rc36 release limits are 500 ms warm p95 and 1 s for the first lock and
unlock, with at most 30 MiB combined idle PSS on the internal panel.

**Pass when:** each close saves first (the sentence is there after unlock),
the screen after waking is the lock, never the project or the login screen; the
Colemak password works at the lock; a wrong password is refused; after step 5
the laptop stayed awake and locked; in step 6 every close locks; in step 7 the
first close locks without sleeping and the second leaves the project open. Nothing
you typed at the lock shows up in the project.

## 3. Wi-Fi after sleep, and over a day

The live ISO carries every supported driver package. An offline install copies
the packages the laptop needs into its own firmware set. The installed system
carries the HP Stream seed for upgrades from rc32 or earlier: Realtek RTL8822BE
Wi-Fi (`rtw88`), Intel Gemini Lake graphics (`i915-glk`), and SOF audio (`sof`).
The wireless regulatory database is common to all laptops. Later updates use the
signed manifest's `firmware` section to get additional packages for the laptop.
See [Per-machine firmware sets](NIXOS_UPDATES.md#6-per-machine-firmware-sets-rc33-and-later).

1. After each wake in check 2, wait 30 seconds and open Settings › System ›
   Wi-Fi and networking.
2. Use Wi-Fi as normal for a whole day, with the lid closed and opened a few
   times.

**Pass when:** Wi-Fi reconnects by itself after every wake, and a backup or
sync later that day works. At the end of the day, collect the log (below) and
check it has no new `failed to leave lps state` lines.

## 4. School network

1. At school, open Settings › System › Wi-Fi and networking and scan. Pick
   the school network and join.
2. Open a web check that needs the network (Settings › Updates and recovery › Updates ›
   Check for WrOS updates is enough).

**Pass when:** the network appears in the scan, joins, and the update check
reaches the internet. If the school filters by hardware address, joining at
all shows the laptop kept its registered address.

## 5. Low battery

1. Unplug the charger with a disposable project open and keep writing now and
   then (lid open, screen on) until the battery is nearly empty. Note what the
   bottom bar says at 20 %, at 10 % and at 8 %.
2. At 8 % WrOS saves at once and counts down 30 seconds before it locks and
   sleeps. Once, plug in during the countdown, then unplug again.
3. After it sleeps, plug in, wake it, unlock.

**Pass when:** each warning shows once and says what happens at 8 %; plugging in
says "Charging" and stops the countdown; it suspended before the battery died,
never went to the login screen, the last words you typed are in the project, and
the unlock message says the battery made it sleep.

## 6. Shutdown and restart during a backup

1. Start a backup of the disposable project (Settings › Backups and accounts › Backups), and
   while it runs pick Settings › System › Battery and power › **Shutdown**.
2. Do the same with **Restart**, and once more during a Drive sync.

**Pass when:** WrOS says the job is running and waits for it or asks, and never
powers off in the middle of it. The backup listed afterwards verifies.

## 7. Recovery boot

The boot menu is hidden and waits only two seconds, before the disk password.
Pressing Esc later, at the login screen, does not reach it.

1. Restart. As soon as the HP logo goes, tap Esc a few times until the boot
   menu appears. If the disk password shows instead, restart and tap sooner.
2. Choose **WrOS recovery**. Unlock the disk at the text prompt, then give the
   writer's password when the recovery menu asks.
3. Choose **Show what happened**, read it, go back.
4. Choose **Continue to the normal login**.

**Pass when:** the boot menu appears, the recovery menu opens after both
passwords, both choices work, and the normal login and project open afterwards.

## 8. After an update

While updating, watch for download progress and verification in Settings.
Check that the restart names the boot entry setup step. If the download slows
down, collect the [per-file timings](NIXOS_UPDATES.md#streaming-downloads-with-bounded-memory-u8).

Right after a release candidate installs on the laptop:

- Your settings carried over: night light, keyboard layout (Colemak at the
  login, the lock and in the project), Wi-Fi networks, Drive link.
- Sign-in shows standard colours. Night light comes on with the desk, with no black
  screen.
- Settings › Updates and recovery › Updates shows the new version, and offers to go back to
  the previous one.

### Firmware after updating and going back

On rc33 or later, open the maintenance console with Ctrl+Alt+F2 and run:

```sh
wros-firmware detect --system /run/current-system
readlink -f /run/current-system
readlink /lib/firmware
```

Record the detected `packages` and any `unknown` device aliases. On the Stream,
look for `rtw88`, `i915-glk` and `sof`. The `/lib/firmware` link should point to
`/nix/var/wros/firmware/<toplevel store name>/lib/firmware`, using the store name
shown by the second command.

After the first boot into the update, reconnect to Wi-Fi, watch for a usable
display from startup through sign-in, and play a sound through the speakers.
Choose **Go back to** the previous version and repeat all three checks. If that
version is rc33 or later, also confirm `/lib/firmware` now points to its own set.
For the rc32-to-rc33 upgrade, record whether the three devices worked on the
first boot into rc33 using the seed.

## 9. Sound

1. Open Settings › System › Sound and volume. Play a sound if you have one
   (or just watch the numbers).
2. Choose Volume +10%, Volume -10%, then Mute and Unmute.

**Pass when:** the page shows the volume, each choice changes it, and mute
silences the speakers.

## 10. Boot screen

1. In Settings › System › Display, choose **Start screen: WrOS**. Wait until
   preparation has finished (refresh local system status to check), then restart.
   Watch from the boot menu to the login screen.
2. At the disk password, type it in Colemak and press Enter. Once, type it
   wrong first.
3. Restart and press Esc at the disk password. Unlock at systemd-cryptsetup's text prompt.
4. Restart, press Esc to show the boot menu, and choose **WrOS (text start)**.
   Unlock in Colemak and sign in as usual. Check the recovery entry too.
5. Choose a different preset in Settings › Look and keyboard › Look › Themes.
   Wait for preparation, restart, and check the tile colours on the start and
   sign-in screens. Repeat with a custom theme.
6. Choose **Start screen: plain text**, wait for preparation, and restart.

**Pass when:** four bars stay empty and still at the disk prompt, including
after a wrong passphrase. With the right passphrase, a short block moves in
the active bar and all four bars are full at **Opening sign-in**. Esc, text
start and the saved plain-text choice bring up systemd's text prompt. Watch
for blank flashes from GRUB through sign-in. Note cold and warm boot times,
unlock time and the handoff to the desk.

## 11. Wayland writing and display

1. Sign in and open a disposable project. Try the touchpad, scrolling, compose,
   key repeat, Super and Super+1 through Super+4, Esc and F10. Check that the
   letters stay crisp. Record typing delay and idle and peak memory (RSS and PSS).
2. At sign-in preview a keyboard layout and let it revert after 15 seconds.
   Sign in once using **Console session**, then sign in normally. Check the
   login clock and the Power menu. Shut down and check the screen as it closes.
3. Use **Power › Lock**. Check the theme, keyboard-layout and Caps Lock
   indicators. Type a wrong password and then the right one. Confirm that
   lock keystrokes never reach the project. Try lid close and wake. Leave the
   laptop idle and check screen-off, lock and wake with a key.
4. In **Settings › System › Display**, verify a neutral day on a fresh
   profile. Preview a warmer day temperature, let it revert, then try Keep.
   Check warmth at the desk, while locked, after waking and after reconnecting
   an HDMI display. Check that automatic brightness starts off and the
   brightness keys still work.
5. On a disposable test account, force one graphical startup failure and sign
   in again. After a second failed start the text desk should stay selected.
   Check the draft and try enabling the graphical session again in Settings.
6. On the installed release, check an offline and an online update, then
   **Go back** to the previous version. See [After an update](#8-after-an-update).

## 12. Brightness, volume and music keys

WrOS declares triggerhappy bindings for these keys in `nixos/modules/hardware.nix`.
Check them on each target laptop (#80).

1. In the writing session, press Brightness down until it stops, then
   Brightness up a few times. Hold each key for a second.
2. Press Volume up, Volume down and Mute, then Mute again. Hold Volume up.
3. Repeat a few presses at the login screen and on the lock screen.
4. With music playing and the cursor in the project, press Play/Pause twice, then
   Next and Previous. Play/Pause pauses and resumes, Next skips a track and
   Previous goes back. Nothing appears in the project.

**Brightness and volume pass when** each press moves the value one step and a held key
keeps going; the screen never goes fully dark; Mute silences the speakers and
the second press brings the sound back; the bottom bar shows the new value
within about a second; nothing typed appears in the project or the password field.
If one press moves brightness two steps, or a key does nothing, run the probe
below and attach it to [issue 80](https://github.com/j5cfk7qm49-web/WrOS/issues/80)
with `systemctl status triggerhappy` from the maintenance console.

**Probe.** On the maintenance console, list the input devices and handlers:

```sh
grep -E 'N: Name=|H: Handlers=' /proc/bus/input/devices
```

Replace `eventN` with the handler for the device being checked. This prints the
eight media keys and ends after 30 seconds. This probe needs a separately prepared
diagnostic image with `pkgs.evtest` included; the standard appliance does not
provide an on-device package-install workflow.

```sh
sudo timeout 30s evtest /dev/input/eventN |
  grep --line-buffered -E 'KEY_(BRIGHTNESSUP|BRIGHTNESSDOWN|VOLUMEUP|VOLUMEDOWN|MUTE|PLAYPAUSE|NEXTSONG|PREVIOUSSONG)'
```

## 13. Phone linking and document exchange

Use a disposable project for these checks when the Drive integration changes.
Record the Google project's publishing status and the phone/browser versions.

1. On Android Chrome, complete the link from the QR shown by WrOS. Record any
   browser permission prompt and whether the account appears connected in
   Settings. Cancel a second link attempt and check the existing connection.
2. Record the successful link date. After eight days, reopen WrOS and browse
   Drive using the saved connection. Record the result in
   [issue 28](https://github.com/j5cfk7qm49-web/WrOS/issues/28).
3. Create a small project containing Unicode, emphasized text, two scenes, a
   footnote with two paragraphs and a private annotation. Export a DOCX and
   check its public text before sending the disposable file to Google Docs.
4. On the iPhone, change one sentence in Google Docs, download a DOCX, and
   import it into a new review project. Compare the sentence, emphasis, scene
   order, note references and both footnote paragraphs. Check the private
   annotation in the original project.
5. Back up the disposable project with WrOS's Google client. Record its size,
   elapsed backup time and elapsed verification time, then perform a test
   restore into a new folder. Put the document and timing results in
   [issue 10](https://github.com/j5cfk7qm49-web/WrOS/issues/10).

## Collecting the log

From rc15, open the maintenance console with Ctrl+Alt+F2, sign in as the installed
writer, and enter your password for sudo:

```sh
sudo journalctl -b -k --no-pager | grep -E 'rtw|lps|PM: suspend|PM: resume|ACPI: battery'
sudo journalctl -b --no-pager -u 'wros*' | tail -100
sudo journalctl -b --no-pager -t wros-session -t wros-reset-gamma -t wros-night-light -t wros-swayidle | tail -100
sudo journalctl -b --no-pager | grep -E 'wros-session-lock|wros-lock|wros-desk' | tail -100
```

The first `wros` line shows system services. The next two show the session: how it
started, night light and automatic brightness, idle, the lock and the desk. Up to
rc36, night light and idle wrote to the screen's terminal instead, so those lines
are empty there.

Use SSH only if remote access has been configured separately.

Use `-b -1` instead of `-b` for the boot before the last restart. Send the
output with the results; it contains no project text.

## Results

| Release | Date | Check | Result | Notes |
| --- | --- | --- | --- | --- |
| 0.1.0~rc7 | 2026-11-06 | 4. School network | Pass | Joined the open, MAC-filtered school network from the Wi-Fi page. |
| 0.1.0~rc11 | 2026-11-11 | 8. After an update | Pass | The reissued RC11 bundle installed over RC10. |
| 0.1.0~rc11 | 2026-11-11 | 2. Lid, lock and sleep | Pass | Lock, lock and suspend, and lid close, in the native and Foot sessions. |
| 0.1.0~rc11 | 2026-11-11 | 11. Warm screen | Pass | Warmth works in the native and Foot sessions. |
| 0.1.0~rc11 | 2026-11-11 | 9. Sound | Pass | The Sound and volume page works. |
| 0.1.0~rc11 | 2026-11-11 | 7. Recovery boot | Not run | Esc at the login screen does not open the boot menu; steps rewritten. |
