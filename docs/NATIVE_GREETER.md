# Sign-in

The sign-in screen runs full-screen under sway on tty1. greetd starts
`wros-greeter-session`, which starts sway with one program, `wros-greeter`. When
sway can't be used, the same program draws on the text console.

`wros-greeter` is a separate Rust/Ratatui executable. It shares only presentation
with `wros-shell`, and has no Grimoire/editor dependency. greetd and Linux-PAM
perform authentication and session setup. The editor never receives login input.
Signing in isn't locking. The same crate also builds the two lock screens,
`wros-wayland-locker` for the graphical desk and `wros-lock-screen` for the text
console. They are separate programs. See
[LOCK_AND_POWER](LOCK_AND_POWER.md).

## The login form (from Lemurs)

The screen the writer types into is the login form from
[Lemurs](https://github.com/coastalwhite/lemurs) (MIT; `crates/wros-greeter/src/form.rs`,
licence in `LICENSE-LEMURS`), ported to the workspace's Ratatui and drawn in the
WrOS theme (#86). Lemurs itself is not installed: greetd keeps authenticating and
starting the session, so the screen still runs without privileges and never
checks a password itself.

From top to bottom: Lemurs' session switcher, the **Local account** field and
the **Password** field. Enter moves from the account to the password and signs
in from the password; Tab and Shift+Tab move between them; Up and Down in the
account field pick a local account; F1 opens the power menu and F2 the
keyboard layout picker.

The switcher offers the usual session and a console session; it is part of
the screen itself. **Usual session** starts the packaged `wros-session` helper at
its compiled Nix store path and follows the writer's choice in Settings
(graphical or console). **Console session** starts it with `--console`: the
console for this login only, without changing the setting.

Changes from Lemurs: the password field shows a constant `[hidden]` instead of
one mark per character; both fields are fixed-capacity, zeroized buffers;
there is no configuration file and no cached username.

## Choosing the keyboard at sign-in

**F2** opens the layout picker before an account is submitted. Up and Down choose
QWERTY, Colemak, Colemak-DH ANSI or Colemak-DH ISO. Enter tries the layout, a second
Enter keeps it, and Escape goes back to the one before. A layout that nobody keeps goes
back by itself after 15 seconds, also when the sign-in program has crashed, because a
systemd timer does it.

- During a PAM question, Escape cancels the question first. The picker can't open while a
  password or a signed-in session is waiting.
- `wros-keyboard` makes the change, as it does for Settings. It loads the console's key
  map and writes `/run/wros/sway-keyboard.conf`, which sway reads. The app never changes
  letters itself.
- The [polkit rule](../os/config/51-wros-greeter-keyboard.rules) lets the sign-in account
  (`_greetd`) use those four layouts and nothing more.
- Sign-in waits until the helper has answered. If it doesn't answer, tty2 still asks for a
  name and password.
- What was typed while the picker was open is thrown away.

The disk password and the installer choose their layout separately.
[COLEMAK](COLEMAK.md) has the layouts.

## Shutting down and restarting

Lemurs' power controls are a menu here. F1 opens **WrOS · Power** with **Back
to login** selected, then **Shut down** and **Restart**. Enter confirms the
selected row; Escape or Back to login returns to an empty form. Opening the menu
discards anything typed into the form, as F2 does. It is offered only while the
form is open, not during a PAM question.

The greeter runs the same fixed requests as Settings, `systemctl
--no-ask-password poweroff` or `reboot`, with no shell, terminal or inherited
environment. No WrOS polkit rule is involved. greetd gives the greeter an
active, local logind session of class `greeter` on seat0, and systemd-logind's
policy allows active local sessions to power off and reboot, including while
other sessions exist. Refusals and timeouts show fixed text and return to the
menu. The power button stays ignored, as before.

As it makes the request, the greeter records `shutdown requested from the login
screen` or `restart requested from the login screen` in the journal.
If systemd's stop signal reaches the greeter while a request is pending or
accepted, it exits normally instead of reporting a failed login. A boot that
ends at the login screen never counts against a new update's probation, so
shutting down or restarting here cannot roll an update back.

## Protocol and credential boundaries

The implementation follows the maintained [greetd IPC protocol](https://manpages.debian.org/trixie/greetd/greetd-ipc.7.en.html)
and [configuration contract](https://manpages.debian.org/trixie/greetd/greetd.5.en.html).
The small JSON wire codec is independently implemented here; the GPL-3.0-only
`greetd_ipc` Rust crate is not linked into the MIT workspace. greetd remains
a separately distributed GPL component with its package notices/source obligations.

Each connection verifies that the Unix-socket server runs as root. Responses have a
16 KiB limit checked before allocation, and each exchange has a total 15-second
deadline. A bounded worker keeps terminal input/cancellation responsive. Malformed,
oversized, truncated, disconnected and unexpected responses fail closed. Errors
are fixed text; raw protocol/PAM error descriptions are never logged.

The conversation accepts arbitrary sequences of secret, visible, informational
and error messages. Informational/error messages require explicit acknowledgment
and send a null response. A rejected authentication is cancelled before another
account attempt. If greetd cannot acknowledge cancellation of the failed PAM
worker, the rejection remains visible and Enter exits for a fresh greetd service;
uncertain session state is never reused. The form's password answers only PAM's
first password question; any further question is shown on screen and answered by
hand. A successful authentication starts the session at once: the fixed
packaged `wros-session` command, with `--console` only when the switcher asks,
and a fixed locale/terminal environment. No user-supplied command is accepted.
That wrapper refuses root.

Secret input never appears on screen, even as a length-dependent mask. Typed
responses and serialized requests are zeroized after use. Input is bounded to
1,024 UTF-8 bytes, control characters are rejected, and removed characters are
wiped before truncation. Core dumps and process dumpability are disabled before
input. These measures do not claim protection against privileged memory access,
swap recovery, or all allocator/runtime copies. Full-device encryption is separate.

The greeter has one terminal reader; no editor exists during authentication.
Pending-phase input is discarded. Kernel and parsed-event typeahead are drained
at protocol transitions and before terminal handoff. Escape on the form clears
it in place. Escape cancels an idle PAM conversation; during an outstanding
request it disconnects and exits for greetd to restart. SIGTERM/HUP/INT restore the terminal and exit without starting a session.

## NixOS integration

`nixos/modules/session.nix` sets up greetd on tty1, and `nixos/modules/sway.nix`
holds sway's settings for sign-in. A clock sits beside the logo when there is room.
The flake builds its executable and PAM configuration; no manual staging step is
required. tty2 remains available for authenticated maintenance and tty8 is
reserved for locking.

## Tests

`cargo test -p wros-greeter --locked` covers the conversation with greetd, the
fixed command, cancelling, drawing at each size, and bad or cut-off replies.
The VM checks [wayland-greeter](../nixos/tests/wayland-greeter.nix) and
[boot-unlock-login](../nixos/tests/boot-unlock-login.nix) sign in for real.
Results from Debian builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#sign-in).
