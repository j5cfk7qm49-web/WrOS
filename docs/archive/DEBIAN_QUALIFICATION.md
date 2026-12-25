# Test results from Debian builds

History. WrOS ran on Debian up to rc13 and moved to NixOS in rc14. These are the
results and test notes that used to sit in the current documents. The counts,
times, hashes and commands describe those builds only. Nothing here says anything
about a NixOS release. Current checks are in [Testing](../TESTING.md).

## Warm screen

Moved from `docs/WARM_SCREEN.md`.

Current NixOS packaging and test definitions do not inherit these pass totals,
durations or VM measurements.

Twenty normal-user Python cases exercise the actual hardened C bridge against a
test-only fake multi-output DRM implementation and real temporary manager state.
They cover malformed/duplicate/truncated input, unsupported outputs, changed
topology, partial failure, lying readback, incomplete restoration, calibration,
timer-arm failure, expiry/ownership, future/external preferences, durable-commit
crashes, startup and Off restoration. These are controlled fault tests, not
physical display or kernel power-cut qualification.

Actual retained-editor UI cases cover four terminal sizes, Keep/Cancel/timeout,
unavailable services and delayed replies. The compiled PTY navigation also
enters the real warm-screen page while checking paste/cut/undo and source bytes.
The historical Debian [full software run](../evidence/warm-screen-software.json) passed **928
Rust tests per overlapping configuration**, both Clippys, **96 Python methods /
zero skips** and **18 gates**. Default/no-audio intentionally ignore 5/4 separate
external/performance cases. Source and verifier inputs stayed unchanged; binary
SHA `911c8675789e57474155a084adfdffdb1d230bab8ed089b1f44c70fee9613c7c`
matches the guest-tested binary. Historical M7b evidence remains untouched.
Published head `8e2aeeb` also passed real Debian/macOS CI
[40466790817](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40466790817);
the [unmodified CI report](../evidence/warm-screen-ci.json) has the same source
fingerprint and 928/96 totals. The CI tested merge revision is recorded separately
from the source branch head.
The initial history secret scan flagged three deterministic simulator/invalid-reply
tokens. Each was inspected and confirmed to be a noncredential fixture. The
repository's `.gitleaksignore` lists only those exact commit/file/rule/line
fingerprints; no source path or token pattern is broadly excluded.

The historical Debian fixture `os/tests/display_vm.py` runs its supplied binary,
helper, bridge, policy and units in a new VM-demo COW layer with no NIC or host
disk/display exposure. A real emulated driver refusal is recorded separately
from positive gamma/timer/Off
acceptance. This fixture does not qualify a newly built ISO or physical screen.

The historical Debian [guest run](../evidence/warm-screen-vm.json) passed in **88.51 s**
on two emulated CPUs / 512 MiB / no NICs. Source fingerprint
`30691d88e1a667be4cea780ffdf2b9b46fcf62dba08d3bb7cd3dd42c89edc863`
(287 files) and the base disk remained unchanged. The real virtio GPU reported
**no supported gamma controls**: refusal/no changes, root-only bridge, active
writer authorization, inactive-user denial and native Settings navigation passed.
This is explicitly **not positive gamma-application qualification**. The actual
[native page](../evidence/warm-screen-vm.png) was inspected. The app used 35,768 KiB
RSS; an on-demand unsupported-driver status took 0.834 s / 0.770 CPU s under
TCG, with child RSS high water 17,468 KiB including earlier service commands.
Those figures do not measure real hardware filtering or battery consumption.

Two earlier automation attempts failed to enter Settings because the dashboard
owns its keys. Their reports remain failed. The successful fixture returns to
the retained writing view before opening the palette and waits for actual
child-page controls at each step; no acceptance check was removed.

## The Unifont change (rc13)

Moved from `docs/GRAPHICAL_SESSION.md`.

The graphical session draws in GNU Unifont's own 8×16 bitmaps instead of
rasterising WrOS Mono (DejaVu Sans Mono) through cosmic-text. Pixels are the
font's pixels, so text matches the console's Fixed 8×16, which Debian builds
from Unifont. A 1366×768 panel holds 170×48 cells (it held 136×42). The startup,
login and writing screens share the 8×16 cell, since Unifont is crisp only at
its own size. A glyph wider than its cells is squeezed into them and never
paints its neighbours; a character Unifont lacks shows a box. Symbols
(U+2000-U+2BFF) that Unifont draws two cells wide but the layout gives one
are fitted into the cell at build time, scaled evenly so they keep their
shape; the 18 the interface itself uses are drawn by hand in the frame of
Unifont's own one-cell symbols. Letters of scripts drawn two cells wide keep
their height and are squeezed. Details and sources:
`assets/fonts/UNIFONT-SOURCE.md`. Previews: `docs/evidence/rc13-font/`
(1:1 and 2x screens, and `one-cell-sheet.png`: each one-cell drawing beside
Unifont's own and the earlier squeezed drawing).

## Graphical screens (rc10 to rc13)

Moved from `docs/GRAPHICAL_SESSION.md`.

The retained Debian release VM chain accepts `--bootscreen` to include graphical unlock,
loading/login handoff, writing, VT switching, lock, renderer SIGKILL and text
recovery after the saved-system update and feature checks. Its screenshots use
exact glyph atlases from `cargo run -p wros-graphics --example font_atlas`.
Set `WROS_NATIVE_FONT` to the startup atlas. Generate the writing atlas by adding
`-- --writing` to the command and set `WROS_NATIVE_WRITING_FONT` to that PPM file.

These runs do not qualify a NixOS release; current check definitions are in
`nixos/tests/`.

The [native input qualification record](../evidence/rc10-native-input.json) retains
the isolated installed-VM checks for physical Colemak, compose, live layout
changes, repeat, cursor pixels, device retirement on VT switches, two locks,
suspend/wake and reader-crash recovery. The input milestone's native run is
`graphical-drm-20261108T123102Z`. Foot passed the lock/suspend regression. OpenGL
passed a 12-lock stress run. A later controlled regression reproduced a second
lock refused while the post-login health query was busy. The Lock row now shows
that it is waiting and becomes actionable after the request finishes.
[The follow-up record](../evidence/rc10-lock-action.json) keeps the red/green checks
for [#101](https://github.com/j5cfk7qm49-web/WrOS/issues/101), including six locks
and suspend/wake. Earlier failed results and full software-check failures remain
in the input record.

## Live session

Moved from `docs/LIVE_SESSION.md`.

For current NixOS checks, see [NIXOS_QUALIFICATION.md](../NIXOS_QUALIFICATION.md).

The [full local software run](../evidence/live-session-local.json) passed 973 Rust
checks per overlapping configuration, 135 Python methods with zero skips, both
warning-denying Clippys and 21 gates. Three fresh diskless no-network guests
passed automatic entry, explicit no-auto entry and entry with the automatic
flag omitted. Each checks the actual non-root editor/input processes, native
home/Settings/power surfaces and clean shutdown. The omitted-flag case proves
the live-medium guard without a runtime marker. The separate authenticated
installed-session lock regression also passed. [Combined provenance](../evidence/live-session-local-provenance.json)
retains exact source, executable and report hashes.

The development image is `build/releases/wros-live-55aa13e-development-amd64.iso`
(1,221,148,672 bytes). Its [artifact receipt](../evidence/live-session-release.json)
contains the full SHA-256. The [compressed-payload audit](../evidence/live-session-image.json)
retains the image build identity separately from the final test-driver identity;
all runtime sources are unchanged and stripping the tested editor reproduces
the shipped executable. The [original failed observations](../evidence/live-session-attempts.json)
include the failsafe flag omission and test-driver readiness/shutdown issues.

![Actual live Grimoire home in the diskless guest](../evidence/live-session-auto-live-home.png)

These guests directly boot the kernel/initrd verified inside the actual ISO.
They do not qualify firmware boot, Secure Boot, physical devices or installation
from the live interface. [Debian CI 40716348352](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40716348352)
also passed 973 Rust/configuration, 135 Python/zero skips, both Clippys and all
20 CI gates. Its [artifact provenance](../evidence/live-session-ci-provenance.json)
retains the actual tested merge and ZIP hash separately from local image/guest
acceptance; qualification source matches.

## Sign-in

Moved from `docs/NATIVE_GREETER.md`.

The counts, durations, CI runs and fixture commands below record Debian-era work.
They are not current NixOS pass results; current test definitions are in
`nixos/tests/`.

`cargo test -p wros-greeter --locked --offline` exercises the conversation, fixed
command, cancellation, rendering at four supported sizes and very small sizes,
UTF-8 editing, malformed frames, socket EOF and total deadlines.
`os/tests/greeter_vm.py` uses a private disposable overlay of the marked VM-demo
image, a real Debian greetd package, a fresh synthetic password and no network.
It verifies crash recovery, actual PAM rejection/success, non-echoing VT input,
the UID-1000 writing session, logout, selection/authentication of a separate
UID-1001 account and absence of the synthetic secret from the journal and both
users' files. The [complete software baseline](../evidence/native-greeter-software.json) passed
947 Rust tests per overlapping configuration, both Clippys, 96 Python methods
with zero skips and 18 checks. After the final cache-only display refinement,
[focused final checks](../evidence/native-greeter-focused.json) passed all 15 greeter
tests in both configurations, both workspace Clippys, full build and static gates.
The full baseline retains its own prior source identity.

The [final unattended guest report](../evidence/native-greeter-vm.json) passed in
147.06 seconds. The [separate cold-boot report](../evidence/native-greeter-reboot.json)
verifies automatic native login startup and three seconds of complete visible
text, followed by six identical complete framebuffer captures. The [actual
screen](../evidence/native-greeter-reboot.png) was visually inspected by the Codex
agent; the [one-off observer harness, with LF-normalized text](../evidence/native-greeter-reboot-harness.txt)
is retained for audit. It observes the screen and does not start greetd manually
or submit credentials. Both guest tests preserve their base/fixture disks.
Final focused, PAM and reboot source/binary identities match. Full remote CI is
now recorded separately: Debian/macOS [run 40568739789](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40568739789)
passed final implementation `e758294`, with [947 Rust/configuration, 96 Python,
both Clippys and 17 CI checks](../evidence/native-greeter-ci.json). Its source matches
the final guest; CI and local binaries are recorded independently. These records
are not physical/installer/locker proof. The separate Windows workflow was still
running when recorded.

After building the marked VM-demo base as described in [installation](../INSTALLATION.md),
run the guest harness as a normal user with the exact Debian package and current
binaries:

```sh
python3 os/tests/greeter_vm.py --package /path/to/greetd.deb \
  --binary target/debug/wros-greeter --editor target/debug/grimoire \
  --artifacts-directory build/greeter-vm
```

The VM fixture is not a fresh installer, LUKS, physical keyboard, secure locking,
lid/resume, update/rollback or full release test. Local accounts can be selected
with Up/Down, or entered by name; enumeration reads only a bounded local passwd
file, excludes system/nonlogin accounts and never reads shadow or network NSS.
PAM still decides whether an account is permitted. [Native keyboard recovery](../GREETER_KEYBOARD.md)
now opens with F2 before authentication, using the existing console layout
helper with independent rollback. Its focused, real guest and current CI records
are tracked separately from the older login evidence above. The keyboard/login
results above retain their original Debian source identity. The current system
includes an independent vlock/PAM locker and guarded suspend; physical keyboards
and sleep/resume qualification remain separate.

For rc10, login shows a large local-time clock beside the shared logo. The full
form still fits at 80 by 25; narrower layouts omit the clock. The packaged binary
also has a fixed `--lock-message` presentation mode: it writes a bounded static
**Locked at** clock without opening a terminal or connecting to greetd. The
independent lock helper prepares this once before starting vlock/PAM.
Failure falls back to the previous lock message. No clock redraw or input reader
runs alongside the password exchange. [Clock evidence](../evidence/rc10-clocks.json)
records the focused software and installed-VM checks separately from the older
login qualification above.

## Keyboard choice at sign-in

Moved from `docs/GREETER_KEYBOARD.md`.

These counts, durations, hashes and guest results belong to the retained Debian
fixtures. They are not NixOS release qualification. The current keyboard-preview
check is defined in `nixos/tests/keyboard-preview.nix`.

[Focused software checks](../evidence/greeter-keyboard-focused.json) cover 22 greeter
tests in both configurations, both workspace Clippys, the workspace build, the
13 existing helper tests, syntax, staging ShellCheck and documentation checks.
The [real guest/PAM run](../evidence/greeter-keyboard-vm.json) passed in 302.81 seconds
with no NICs and an unchanged base disk. It exercises narrow active/inactive
authorization, all four actual console mappings/cancel, expiry, rollback after
killing the greeter, durable confirmation, QWERTY recovery, PAM refusal/success,
hidden input, UID-1000/1001 writing sessions, account switching, logout and the
secret scan. The [package-only build](../evidence/greeter-keyboard-package-build.json)
matches the exact guest executable and archived fixture; the focused report
separately records the workspace feature-unified build. All share source
`18bc11d96e690e6f931537a3256288496bac55119a50865b398dbdf8a195b445`.
Fresh [Debian CI 40582861536](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40582861536)
passed implementation `4381d58`: [954 Rust tests per configuration, both Clippys,
96 Python tests/zero skips and 17 checks](../evidence/greeter-keyboard-ci.json). Its
source fingerprint matches the focused and guest records. Tested merge is
`f1cf70511be97ab3158157541d0c4fc6118c2ae6`; CI binaries are recorded independently
from local builds. Previous native login evidence retains its original source identity.

The [separate cold-boot observer](../evidence/greeter-keyboard-boot.json) passed in
65.93 seconds using that same guest executable. Automatic service startup,
three seconds of complete login and keyboard text, and six identical keyboard
framebuffer captures were verified. The agent inspected the actual full-resolution
[login](../evidence/greeter-keyboard-login.png) and [keyboard](../evidence/greeter-keyboard-boot.png)
screens. The [retained observer harness](../evidence/greeter-keyboard-boot-harness.txt)
only reads the guest screen; the host presses F2 and sends no credentials. Its
completed fixture disk remains unchanged. Test-probe status output is disabled
for this visual check; the preceding acceptance run retains ordinary status output.

### Release follow-ups (2026-10-31, issue 69)

The helper now preserves Debian keyboards with nonempty XKBOPTIONS or a model
other than empty/pc105 rather than discarding those choices. A distinct unchanged
layout refusal lets the greeter return to login after a refused preview, while
uncertain failures still require resolution. Stale systemd rollback invocations
cannot retire a newer unexpired preview; cancellation/expiry stop its timer and
explicit cancellation still reverts immediately. A missing initial configuration
also adopts the installer's supported choice. New controlled helper/greeter
regressions cover these paths. The historical guest records above are unchanged;
the real Debian-installer-question and current-image/hardware gates remain open.

## Time zone

Moved from `docs/NATIVE_TIMEZONE.md`.

These recorded counts, durations, CI runs and guest results predate the NixOS
build and do not qualify its current release.

[Focused verification](../evidence/native-timezone-focused.json) passed all ten
offline gates: 20 system-backend tests, the new controller scenario at four
sizes, workspace Clippy/build, the retained Settings/cursor/undo/restart PTY at
four sizes and static checks. The [real no-NIC guest](../evidence/native-timezone-vm.json)
passed in 480.58 seconds, including native search, Cancel as the default,
explicit application and authoritative readback of Asia/Tokyo, inactive-session
and unrelated-action denial, plus retained PAM/keyboard/account/input/crash and
secret-scan checks. The base image stayed unchanged. Source and the exact
editor/greeter binaries match the archived guest fixture. [Debian CI 40614744076](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40614744076)
passed implementation `c88c66c`: [963 Rust/configuration, both Clippys, 108 Python/
zero skips and 17 gates](../evidence/native-timezone-ci.json). The four standalone
input-ownership scenarios also passed in each CI configuration. Its source
matches the focused/guest records exactly; tested merge is
`139e2c4dba96dbbc0e4c985469f72c387b34d111`. CI binary identity remains separate
from the local guest binary. This does not qualify a new ISO, manual clock
control or physical hardware.

## Console lock

Moved from `docs/CONSOLE_LOCK.md`.

**Debian qualification history, rc13 and earlier.** Focused software, the full
isolated-guest sequence and [Debian CI](../evidence/console-lock-ci.json)
passed: 964 Rust/configuration, 120 Python/zero skips, both Clippys and 17 gates.
The rc7 VM also exercises suspend and wake with this locker. Physical security,
lid wake and Wi-Fi reconnection still require the HP Stream.


**Debian qualification history, rc13 and earlier.** The
[guest sequence](../evidence/console-lock-vm.json) verifies service ownership,
five lock cycles and editor/locker/client/worker failure recovery. [Focused
checks](../evidence/console-lock-focused.json) cover the interface and policy; all
[original failed attempts](../evidence/console-lock-attempts.json) remain failed.

## Power guards

Moved from `docs/POWER_SAFETY.md`.

The focused offline suite exercises the actual Linux adapter with a recording
runner, both native and legacy controls, a forged old confirmation, retained
two-pane position/selection/focus/undo at four sizes, default cancellation,
normal confirmed saves and source-conflict refusal. Missing source and genuine
nonregular-file document-claim failures preserve editor text, backing bytes and
undo; restoring the backing file allows an explicit retry. The actual compiled
four-size Settings PTY also enters the unavailable Suspend row, tests paste
ownership and returns to the original caret/save/undo/restart flow. Both Clippy
configurations and ordinary documentation gates are required.

The [executed focused record](../evidence/power-guard-targeted.json) passed **17
backend tests, 11 Settings/controller tests, one existing asynchronous System
test**, both Clippys, the actual four-size Settings PTY and documentation/diff
checks, inside a network namespace without external connectivity. Its source
fingerprint is `56e59e1b858f2da7c2366e9fe88c9f5d712cce3515de033c5e6aa5fb02058410`.
The [separate full CI record](../evidence/power-guard-ci.json) from Debian/macOS run
[40468810112](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40468810112)
passed **932 Rust tests/configuration** (5 default / 4 no-audio ignored), both
Clippys, **96 Python methods / zero skips** and **17 CI gates**. Code head is
`15512d4`; CI tested merge revision `e656c3b0cdfccd282f5ea536bafa45b730da1634`.
Its source fingerprint matches the focused record. CI has no staged image, so
it does not claim the local verifier's additional Wi-Fi image audit. The
separate upstream Windows check was still running when recorded.

## Terminal input reader

Moved from `docs/INPUT_OWNERSHIP.md`.

The original terminal-only [focused software qualification](../evidence/input-ownership-focused.json) passed
four unit tests, one thread-affinity compile-fail test and four real private-PTY
ownership scenarios in both configurations, both workspace Clippys/build,
three actual editor fault/context tests and the retained four-size Settings
PTY. All 11 checks passed with external networking isolated. Source is
`0f668f5d8bb5e757138060d0321c2bd50bfa5ba161b2655bac8e1ad5f8e17aba` / 304 files.
The [native-login guest](../evidence/input-ownership-vm.json) passed in 376.22 seconds
with no NICs and an unchanged base image. It verified the actual UID-1000/1001
reader processes, abrupt writer exit and ordinary logout without orphan readers,
PAM rejection/success, hidden input, account switching, all four keyboard layouts
and the journal/home secret scan. Focused and guest editor/greeter binaries match
the archived fixture exactly. This is session integration, not a VT-lock/unlock test.

Fresh [Debian CI 40601108193](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/40601108193)
passed implementation `930ee9e`: [959 Rust tests per configuration, both Clippys,
99 Python tests/zero skips and 17 checks](../evidence/input-ownership-ci.json). The
four standalone ownership scenarios also ran in each CI configuration. Its
source fingerprint matches the focused and guest records; tested merge is
`25c2b9fd1b7b132f5f966c94c47fe9e6a0b30f95`. CI binaries are recorded independently.
Previous keyboard/login evidence retains its original source.

## Writing sessions stay local

Moved from `docs/API_AND_NETWORK_USE.md`.

Focused strict Clippy and compiled four-size local-session/privacy/Undo/restart
workflows passed, including a remote added while the editor was running. The
original startup-transfer failure is retained privately. The [independent full Debian run](../evidence/local-session-privacy-local.json) passed
1077 Rust tests per configuration, 187 Python tests with zero skips, both Clippys and 21 gates. [Provenance and frames](../evidence/local-session-privacy-local-provenance.json) bind its source and tested binary.
