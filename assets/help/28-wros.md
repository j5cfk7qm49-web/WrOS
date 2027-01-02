# WrOS (Writer's OS)

WrOS (formerly codenamed WritingDeck OS) is an offline-first NixOS 26.11 writing appliance built around Grimoire. It is an independent project, not endorsed by NaNoWriMo. This is a development foundation, not a complete production OS.

## Starting WrOS

On an installed laptop, the WrOS logo appears before the disk password screen.
Enter your disk password at that screen. Press Esc there for the plain text
prompt. You can also choose **WrOS (text start)** in the boot menu.

The start screen shows the W r O S tiles and four bars in your theme's colours.
The bars stay still while you enter your disk password. A short block moves
under the step under way. W fills when the disk unlocks, r when WrOS opens it,
and O when the filesystems are ready. S fills just before sign-in opens. The
start screen stays visible as WrOS starts from the unlocked disk. At sign-in,
the four tiles appear in one row of outlines with full bars beneath them,
beside the clock. Once you sign in, the same tiles wait at the top left of the
desk.

At sign-in, wait for the password prompt before you type your local account
password. WrOS discards keys still waiting from the previous prompt.
Choose **Console session** for
one sign-in at the text desk. WrOS opens the console desk if the graphical
desk cannot start. After two failed starts, open **Settings › System › Display**
and turn **Graphical session** on to try again.

## The writing desk

The graphical desk uses GNU Unifont 18.0.02, which corrects the shapes of
nine Chinese characters.

WrOS opens your selected workspace. Press `Esc` for the menu bar or `Ctrl-K`
to find an action or document. Open **Tools › Progress** for goals, calendar,
sprints, edits, collection and challenges. The upper bottom bar shows where
you are and the system widgets. The lower bar shows writing progress and
messages. Save and backup marks sit on the top bar. Esc returns from a WrOS
page to writing or to the page you opened it from.

## Toggle outline

*View › Show the outline* (or *Hide the outline*) shows or hides the left outline column without entering focus mode; it has no key of its own unless you give it one in Keyboard shortcuts. `F10` opens the menu bar. `Ctrl-D` is strict focus: reference panes, outline, scenery and music controls disappear. Their documents stay open and return afterward. Tab never focuses a hidden pane.

## Workspaces

Workspaces save both documents, each cursor/selection/scroll position, the active editor, secondary visibility/proportion, outline width and focus setting. Choose Drafting, Planning, Research, Revision or Focus, or press `n` to clone a custom layout. Use `+` and `-` to adjust outline width and `<` or `>` for the secondary proportion (25–75 percent). Single-source sticky cards are now available through Pinboard; explicit starter pane content and workspace-specific pin sets are now available: in Workspaces press b for a starter or p to choose card IDs. Starters create an empty ordinary original note only on explicit application, never while loading/selecting a workspace or replacing existing prose. The legacy `v` beside view is still read-only, separate from the new editor.

## Toggle editable secondary pane

Press `F11` to show or hide the independent editor. On the graphical desk it gets a view of its own (see *The graphical desk*). The first press opens Choose secondary document: type a scene, character, note or research title and press Enter. To replace its document safely, use Ctrl-K or *View › Writing view › Choose second document…*. Both panes are fully editable, each with its own undo/redo, cursor, selection and scroll. Clipboard, find/replace and spelling commands target the focused buffer; the clipboard and dictionary are shared. Tab or a click changes the focused editor; commands act on that buffer. Hiding never discards it. At 80×24 the two editors stack; wider writing areas put them side by side.

Only one authoritative editor may own a canonical file. Choosing a document already open focuses its existing pane, including symlink/hard-link aliases on Linux. Both buffers use the existing autosave/history/conflict/recovery path and raw YAML frontmatter. Strict focus hides the secondary; leave with Ctrl-D before using F11. A secondary and an old read-only reference are retained but not drawn simultaneously. No file is copied merely to open another view. To show a different desk view alongside Write, see *The graphical desk*.

## Sticky-note pins

Choose Pinboard… or Pin this document in Ctrl-K or Tools › Notes. Cards reference existing Markdown sources, keep independent scroll and heading/quote anchors, and never become a competing text store. Enter explicitly edits a source through the existing owner-aware editor. Scopes, category/color/size/order, recoverable card archive/Trash and narrow-screen fallback are explained in the Sticky-note pins help topic.

Writing journal, Scratchpad and Session handoff open from Tools › Notes or Ctrl-K.
Writing journal keeps saved project facts and original Markdown
reflections. Scratchpad lets you link original notes to scenes and promote them
to scenes. Session handoff shows the intention you wrote for the next session.

## Unified WrOS settings

Open Settings from the menu bar. Its six groups are Writing, Look and keyboard,
System, Backups and accounts, Updates and recovery, and Music. Settings opens over the
writing page and uses arrow keys, Enter and Esc. System contains Wi-Fi and
networking, Display, Battery and power, Sound and volume, Date and time, and
Storage. Backups, Google Drive, updates and recovery have working controls.
Unsupported services report unavailable. In Display, Night light offers
separate day and night temperatures in the Wayland writing session. It also
starts if the system journal is unavailable. Other sessions offer Warm screen.
Both use a 15-second Keep/Cancel preview. Experimental
automatic brightness and its separate webcam switch start off. See *Settings*.
Battery and power offers Lock and suspend when available.

## System settings

System settings uses a background worker and cached status. NetworkManager controls Wi-Fi radio and scanning; brightnessctl controls supported backlights. Power controls require confirmation and successful manuscript saving. Unsupported services report unavailable, never success. The Wi-Fi page joins networks; `nmtui`
stays on the maintenance console for emergencies.

The keyboard's brightness and volume keys work everywhere: at the login screen,
while writing and on the lock screen. The screen never goes fully dark, mute
switches sound off and on, and the bottom bar shows the new value within half a
second.

Open Settings › System › Wi-Fi and networking › Scan Wi-Fi networks.
It shows a native list with signal/security and the active network.
Saved Wi-Fi profiles shows the networks this laptop knows;
the UUIDs tell identical names apart. Refresh clears old results before retrying,
so an unavailable service cannot leave a stale list looking current. These are
interactive lists: select a scanned network to connect or type its password, or
select a saved one to connect again or to choose **Forget saved profile**.
**Disconnect active Wi-Fi** leaves the network you're on, and **Disable Wi-Fi radio**
turns Wi-Fi off until you choose **Enable Wi-Fi radio**.

WrOS joins open networks and ones with a password (WPA). It can't sign in to
the kind many schools and offices have, which asks for a user name as well. WrOS says
so when you choose one. Use another network there, such as your phone's. You can write
without any.

*Settings › Backups and accounts › Local accounts* lists the accounts of this laptop and
says which one is yours. **Change your password** is there too. It changes the password you
sign in and unlock with. The disk password at start-up stays the same. Google, Drive, synchronization and backups state their actual
availability. Opening those screens does not enroll an account, fetch documents
or create a verified backup. Local manuscript history is not a separate backup.

Open Settings › System › Storage › Mounted filesystems. It shows mount paths
and capacity. Open Settings › Updates and recovery › Updates.
WrOS waits for your editing activity to be saved before it installs an update. If saving fails, you see why. If the update is already installed, the writing app stays open until you can restart it.
Choose **Check for WrOS updates** for signed WrOS updates, or **Review a signed
update bundle by path** for an offline NixOS update bundle. **Find update media** looks for a
disc or drive named WROS-UPDATE by itself. Settings shows how
much has downloaded and when WrOS is checking the files. WrOS retries temporary
connection problems during a download. If the download still stops partway,
choose **Check for WrOS updates** again to carry on where it stopped.
WrOS clears downloads by itself. Once a new version has started properly, its
download goes. An older one you haven't installed goes when a newer one has finished
downloading, or before that if there isn't room for both. An update that's already
staged for a restart isn't affected.

First you see who signed the update and what it changes. Nothing is installed yet. Then **Stage this update** gets it ready for the next restart. If the update recommends a backup and WrOS can see that backups are set up, it checks for a backup of this project from the last 24 hours. It also offers **Back up, then stage** and **Back up, stage and restart**. Once an update is staged, WrOS
offers **Restart now to install the staged update** and **Cancel staged update**. If only the writing app changes,
**Install now** puts it in without restarting the laptop. **Go back to** asks first as well, and
**Stay on this version** leaves everything as it is.

A confirmed update is staged for a restart. WrOS checks which firmware this
laptop's devices need while preparing the update. Settings shows when WrOS is
unpacking the update or preparing firmware. Any checks or unpacking left after
you restart appear on the start screen, followed by **Setting up the boot
entry**. These steps name the work in progress without guessing how long it
will take. The HP Stream uses its built-in
Gemini Lake graphics firmware. Other laptops using the same driver may need the
full Intel graphics firmware. An online update can download
extra firmware then. If staging stops because that download was interrupted,
try to stage the same update again to continue the download. Once it's staged,
you can restart offline.
If the staged update lists missing firmware, those devices may stop working.
WrOS waits for you to choose whether to restart or cancel. An update that lacks
firmware this laptop needs early in startup can't be staged.
After sign-in, WrOS checks locally that a new version has started. If the
system is busy, WrOS retries in the background. You can keep writing offline.
Each installed version keeps its own firmware. **Go back to** `<version>` starts
the previous version with the firmware it had before. If WrOS can't rebuild an
older version's startup firmware, the boot menu can still use the copy it already
has. If that copy is missing or the new default's firmware can't be built, WrOS
keeps the existing boot menu. The repair controls under **Recovery status,
repair and staged update** (**Repair interrupted update or packages**, or **Run repair check** when
nothing looks broken) lead to **Repair now from retained verified packages**.
On NixOS, this re-activates the current generation. **Preview cached package plan** is left
from WrOS on Debian and has nothing to show on NixOS.

If you can't get to sign-in, turn the laptop on and press Esc as soon as the WrOS picture
shows. You have two seconds. Then choose **WrOS recovery**. If it won't start from its disk, start it from the WrOS
USB stick and choose **WrOS rescue**.

If a new device needs firmware, plug it in. Open **Settings › Updates and recovery
› Updates** and choose **Firmware for a new device**. WrOS checks what your laptop
needs and tries the update site if the matching firmware isn't already on this
laptop. If it can't reach the site or the transfer keeps cutting short, it looks
for a WrOS USB stick. When you're offline, leave only a stick for the version of
WrOS you're running plugged in before choosing the row. WrOS checks that the firmware on the stick
matches your installed version before adding it. When it finishes, unplug the
device and plug it in again, or restart.
If WrOS asks you to update first, the system update brings the firmware.
If you started an older version from the boot menu, start the default version
before adding firmware.

Keyboard layout selects QWERTY, Colemak or Colemak-DH ANSI/ISO. WrOS normally uses your saved layout at disk unlock, sign-in and on the maintenance console. If WrOS warns that disk unlock may still use your previous layout or QWERTY, your choice is saved for sign-in and the maintenance console. At sign-in press Escape to leave the warning. Try saving the layout again before restarting. A root-owned helper previews for 15 seconds with an independent systemd rollback timer. Type in the preview field; Enter keeps it, Escape reverts. The test field never changes a manuscript. Desktop and SSH sessions must use their own OS layout configuration.

**Low-power interface and OS request**, in *Settings › System › Battery and power*, redraws less and stops the visualizer. It also asks the laptop for its low-power profile, which not every laptop has. **Shutdown** and **Restart** are on the same page, and ask first.

*Settings › System › Sound and volume* changes the volume in steps of ten, and has **Mute sound output**.

Open Settings › System › Date and time. Choose timezone loads the installed local
timezone list. Type a city or region, select a result and press Enter. Try Enter
on the default Cancel choice first. To change the timezone, reopen the result,
select Use and confirm. WrOS reads the time service back before reporting success.
An unavailable or denied service leaves writing available and keeps the choice
for retry. Changing timezone affects future local dates; historical records
keep their recorded dates. Set the clock by hand (turns network time off) sets
the clock manually. Use network time again (sets the clock automatically)
restores automatic time.

Battery and power also offers Restart the writing app. It saves, then starts
the writing app again in place; you stay signed in and nothing else restarts.
It waits while a system request or backup is still running.

Choose **Power › Lock** on an installed laptop. **Lock writing session** is also
in **Settings › System › Battery and power**. WrOS saves first. If saving needs
your attention, finish that and try again. **WrOS · Locked** shows the logo,
clock and a password box in your theme. The status line shows the active
keyboard layout and tells you when Caps Lock is on. Type your local account
password and press Enter to get back to the same place. Esc or Ctrl+U clears
the box, even with Caps Lock on. Hold Backspace or Delete to erase more than
one character.
After a wrong password, wait briefly for the box to be ready and try again.

If the form stops working, your page stays covered while WrOS brings it back.
When it comes back, enter your password to return to the same page.
If the service that watches the lock stops, WrOS returns you to sign-in with
your page still covered. If the form fails three times, sign in again to
reopen your saved work. A monitor you plug in while locked is covered too.
A monitor that comes back on while locked shows the lock screen. If a display
stays blank, use the password box on another display. When you choose Sleep,
WrOS can retry a slow-starting lock before it asks the laptop to sleep. Start
typing your password after the laptop wakes. In the console session, a separate
text screen asks for your password.

In the graphical session, five minutes away turns the display off. After ten
minutes WrOS locks it too. Press a key to wake the display. You can lock while
a system task is running. WrOS gives the task a moment to finish first.

**When the lid closes**, in *Settings › System › Battery and power*, is one of three:
*lock and sleep*, *lock, stay awake*, or *do nothing*. `Enter` goes from one to the next.
If WrOS cannot read the setting, it uses lock and sleep.
WrOS saves before it locks or sleeps. A note you haven't saved yet stays open, and WrOS keeps a copy in case the battery runs flat. See *History & recovery*.

On battery, WrOS warns you at 20% and at 10%. At 8%, or sooner if the battery reports a critical level, WrOS saves right away and gives you time to plug in before it locks and sleeps. If sleep is unavailable, WrOS tries to save and asks you to plug in.

If the lid is set to lock and sleep, closing it on a locked laptop puts it to
sleep too. If something else wakes it while the lid is closed, it goes back to
sleep after a minute. At another screen with the lid closed, you can lock and
unlock it as usual and it stays awake. A nearly empty battery puts a locked laptop to sleep as well.
The battery warning still counts down when you work with the lid closed.

If the laptop doesn't sleep when it should, it stays on and locked, and WrOS says
so after you unlock it. While the lid is shut or the battery is nearly empty,
WrOS asks for sleep again every half minute.
None of this goes for the plain-text console. Locked, it stays awake until you
unlock it. If it can't finish checking your password in a minute, or going to
sleep in five, it saves, closes your session and asks you to sign in again.

## Interactive tutorial

Choose **Help › Interactive tutorial…** to see all 50 lessons. Press `d` to open the safe demo project: the first time it is made beside your project (Tutorial-1), and after that the same one opens again. Its name shows at the top of the tutorial page, and lessons you have already done carry into it. Your project saves first and is not overwritten. To remove a demo project you no longer want, use Open another project… and press `x` on it. Enter opens a lesson, then launches the actual feature. Progress is verified by application events; a Next button cannot fake completion. Writing exercises only complete in the demo project. `s` skips a lesson; any implemented lesson can be replayed. Help is searchable offline with F1.

## Safety and maintenance

If the project folder is missing, reconnect it and let WrOS save your changes before installing an update.

The writing application runs as the writer. Ctrl+Alt+F2 opens the authenticated maintenance console. The installer applies your chosen keyboard layout before asking for passwords. If it cannot switch, it stops before erasing the disk. Choose a login name other than the reserved `wros-keys`. The NixOS installer creates an encrypted installation and a writer account; root stays locked. Screen locking, guarded suspend, signed generation updates, rollback and phone linking are implemented. VM tests establish their tested behavior, not physical suspend/resume or general hardware qualification.

For rescue from a USB stick, disconnect other encrypted disks first. Going back needs the boot partition on the same disk. If rescue says the disk may remain unlocked, stay with the laptop until it is powered off.

When you install from a WrOS USB stick, WrOS checks the firmware this laptop
needs before erasing the selected disk, then copies it from the stick.
That includes supported Wi-Fi, display and sound hardware.
You can install offline.

## The top and bottom bars

The W r O S tiles switch between Write, read, Outline and Study. Click a tile,
or press Super+1 through Super+4. From the menus, Left from File reaches the
tiles. On the plain-text console, Super doesn't reach WrOS, so use Find anything
(Ctrl-K) or the menu bar tiles instead. Power at the right (⏻ on the graphical screen) holds Lock, Sleep,
Restart… (Restart the computer in Ctrl-K) and Shut down…. Esc then W opens it.
Lock saves and locks right away. On the graphical desk the idle lock can start even if the system log is unavailable. If WrOS is in the middle of a system request, it
waits up to three seconds first. On the graphical desk, WrOS drops stray keys
typed while the lock screen is opening. After you unlock, keep typing where
you left off. Once the desk is back, switching to the other side of a pair
keeps the keys you typed there.
Sleep, Restart and Shut down ask first, as they do in Settings › System ›
Battery and power. After a yes to Sleep, you wake and unlock straight back
into your writing. If a backup or a system task is running, WrOS locks after a
few seconds and sleeps when it's done. Unlock before that and it stays awake. WrOS only reports a battery sleep if the laptop slept.
The plain-text console waits unlocked instead, and gives up after ten minutes.
If you lock it meanwhile, WrOS only looks again once you unlock, and the ten
minutes go on counting. It can still go to sleep after that. `Esc` cancels it.
If sleep can't happen, you stay in Settings, which says why. If the laptop won't sleep once it's locked, it stays locked, and WrOS says so after you unlock it.
On a live USB, Power also offers Install WrOS to disk….
About WrOS is the last item in Help. Open
File › Back up now to back up the open project to its configured destinations.

The upper bottom bar shows information about the current view. In Write, with
the outline showing, it shows scene details or the selected word count. With
the outline hidden, it shows the project, chapter, scene and scene words. Click
the Wi-Fi, sound, battery or clock keycap to open its panel. You can also press
Esc, go Right past Power, and press Enter or Space on a keycap. The panels
show networks, volume and the playing track, charge and brightness, or the
date and a month calendar.
The battery panel opens the night light or Warm screen settings. Each panel links to Settings.
Esc or a click outside closes it. Find anything opens them by name too: Wi-Fi, Sound,
Battery and brightness, and Date and calendar.
The lower bar shows project progress, today's words and messages. Both counts
follow the footnote switch in *Tools › Progress › Edits…*. When no message is
fresh, the playing track scrolls there. Focus mode shows only the page;
a line appears at the bottom only for a failed save, a conflict or a low-battery sleep.
