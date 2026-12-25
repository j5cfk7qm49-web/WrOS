# Native login keyboard recovery

> History. This page is now part of
> [NATIVE_GREETER](../NATIVE_GREETER.md#choosing-the-keyboard-at-sign-in).

On the native login screen, **F2** opens keyboard recovery before
an account is submitted. Up/Down selects QWERTY, Colemak, Colemak-DH ANSI or
Colemak-DH ISO. Enter previews it, a second Enter saves it, and Escape reverts
it. An unconfirmed preview expires. Escape from the idle selector returns to
login. If already answering PAM, Escape cancels that conversation first; the
selector cannot open while credentials or authenticated session state exist.

The selector reuses the existing root-owned `wros-keyboard` helper. Its
token-bound transaction and systemd-owned 15-second rollback timer remain the
authority; the timer is armed before changing the console map and survives a
greeter crash. The helper changes the console's key map and writes
`/run/wros/sway-keyboard.conf`, which sway loads, so the graphical screens follow
the same layout. The application never edits characters or reinterprets a password.

NixOS declares the keyboard action and includes the shared
[greeter keyboard rule](../../os/config/51-wros-greeter-keyboard.rules) through
`nixos/modules/polkit.nix`. The rule grants the active local `_greetd` account
only the existing keyboard actions. The account is declared in
`nixos/modules/base.nix`.
The helper accepts only four registered IDs and bounded transaction tokens.
See the upstream [polkit rule contract](https://www.freedesktop.org/software/polkit/docs/latest/polkit.8.html)
and [pkexec contract](https://www.freedesktop.org/software/polkit/docs/latest/pkexec.1.html).

A bounded worker queue runs the fixed helper with a minimal fixed environment,
closed standard input, a disabled textual authentication agent and a 4 KiB
reply limit. No PAM value enters that worker. The single greeter event reader
discards typeahead when entering/exiting recovery and after helper replies.
Outstanding keyboard actions block authentication; a failed or malformed reply
keeps recovery open until a successful preview/revert resolves the uncertainty.
A stalled helper also keeps authentication blocked; the authenticated tty2
maintenance path remains available. Diagnostics are fixed text, never raw
subprocess output. A successful confirmation clears the account field before
returning to login.

Keyboard recovery is part of the default NixOS greeter. Installer layout
selection and early disk unlock use separate paths. Guarded lock-and-suspend is
available when the installed session supports it; physical keyboard and
sleep/resume qualification remain separate.

## Tests

The [keyboard-preview](../../nixos/tests/keyboard-preview.nix) and
[wayland-greeter](../../nixos/tests/wayland-greeter.nix) VM checks cover it. Results
from Debian builds are in the [archive](DEBIAN_QUALIFICATION.md#keyboard-choice-at-sign-in).
