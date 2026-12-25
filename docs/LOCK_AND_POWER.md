# Lock, sleep and power

How WrOS hides the writing, sleeps, restarts and shuts down. The graphical desk has its
own lock, and the text console has another. The full text these pages were made from is
in the archive: [console lock](archive/CONSOLE_LOCK.md),
[power guards](archive/POWER_SAFETY.md).

## The lock on the graphical desk

**Power › Lock** shows WrOS · Locked, with a clock and a password box, in the writer's
theme. It names the keyboard layout and says when Caps Lock is on. The same lock comes by
itself after 10 minutes without a key, and before the laptop sleeps.

- **Who does it.** `wros-session-lock` starts `wros-wayland-locker` and watches it. sway
  covers every screen and sends all keys to the locker. PAM checks the password. The
  writing app never sees it.
- **If the locker crashes,** sway keeps the desk covered and `wros-session-lock` starts
  it again. After three crashes the session ends and sign-in opens.
- **If `wros-session-lock` itself stops,** a second watcher ends the session while the
  desk is still covered.
- **If sway stops,** the session ends. Signing in again is the only way back.
- **Several screens.** Every screen is covered, also one that is plugged in later. A very
  large screen may stay plain so that another can show the password box.
- **After the unlock,** sway gives the keyboard back to the view that had it. Keys pressed
  before the lock screen took over are thrown away; later ones arrive in order.

One lock serves every request. A second one, from the idle timer or the lid, joins the
first.

`wros.wayland.idleLock` in `nixos/modules/sway.nix` turns the idle and sleep locks off,
for tests. The live USB session never locks, because it has no password.

## Sleep

The lock always comes first, and the sleep service asks for proof of it.

- **On the desk,** `wros-session-lock --suspend` waits until sway confirms that every
  screen is covered. The sleep service then asks the locker again, on that same sway.
- **On the text console,** the lock worker writes a short-lived proof that only root can
  write, and the sleep service checks it.

Nothing else on the laptop can make it sleep. Hibernation is turned off.
(`nixos/modules/guards.nix`)

**The lid.** Settings › System › Battery and power › **When the lid closes** chooses
between lock and sleep, lock and stay awake, and nothing. The choice is in
`~/.config/grimoire/lid.json`, so a backup carries it. Closing the lid of a laptop that is
already locked puts it to sleep, if that is the choice.

**A nearly empty battery.** The status bar warns at 20% and at 10%. At 8%, or when the
battery itself says that it is critical, WrOS saves, counts down 30 seconds, then locks
and sleeps, whatever the lid choice. Plugging in stops the countdown. A laptop that wakes
still that low gets two minutes before the next sleep. Where sleep doesn't work, WrOS
saves and says so.

## Restart and shut down

Both start with Cancel selected. A confirmed request saves both documents, then goes on
only when nothing is unsaved, no conflict is open and the project on the screen matches
the disk. Otherwise the box stays open and says why. Saving words somewhere safe isn't
enough here: words kept as a recovered copy still need the writer to look at them.

A running backup or sync finishes first, and the wait can be cancelled. The helpers that
back up and sync also hold a lock against shut-down while they run.

WrOS turns off the kernel's emergency keys (SysRq) and the repeated Ctrl-Alt-Del restart.
Holding the power button and pulling the battery are out of its hands.

## The lock on the text console

The text console locks on a screen of its own, tty8, so that nothing of the writing is
behind it.

1. The app saves, retires the process that reads the keyboard, clears the screen and asks
   the lock helper through `pkexec`. The helper takes only `--suspend`, never a program or
   a file.
2. The helper checks the caller: the installed app, an active local session on tty1, and
   an account with a password. It starts a worker in a system service.
3. The worker opens tty8 and starts the locker. It checks that tty8 is on the screen, that
   nothing typed is shown, and that SysRq is off.
4. The locker reads the password. PAM checks it.
5. The worker unlocks only when the locker has written `unlocked` into
   `/run/wros-lock/unlocked`. The locker opens that file while it is still root, and
   writes to it only after PAM said yes. A locker that is killed leaves it empty: the lock
   has failed, and the writing session closes.
6. The app throws away what was typed meanwhile, starts a new keyboard reader and goes on
   with the same page.

The locker is `wros-lock-screen`. `wros.lockScreen = "vlock"` uses vlock instead, with
the same PAM rules. `/etc/wros/locker` holds the choice. A choice that isn't one of the two
prevents locking.

For sleep, the worker also stops keys from reaching tty8 before the locker starts, and
gives them back once the laptop is awake.

The app uses `openvt` without its options for signing in without a password, which had a
published hole
([CVE-2026-72693](https://security-tracker.debian.org/tracker/CVE-2026-72693)).

## Tests

The VM tests are `wayland-lock`, `wayland-lock-outputs`, `desk-session`, `console-lock`,
`console-lock-text` and `console-lock-vlock`. [TESTING](TESTING.md#vm-tests) says what
each proves. No test sleeps or switches off the computer it runs on. Real sleep, the lid
and the battery are in [HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md). Results from Debian
builds are [in the archive](archive/DEBIAN_QUALIFICATION.md#console-lock).
