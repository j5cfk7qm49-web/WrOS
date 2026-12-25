# Night light, automatic brightness and Warm screen

The graphical desk has night light and automatic brightness. The text console has
Warm screen. Sign-in always starts in standard colours.

## Warm screen on the text console

Open **Settings › System › Display › Warm screen**. Check display support,
turn the filter on, choose **1000–6500 K** and **0–100% strength**, then select
**Preview**. Lower temperatures look warmer; the initial choice is **2200 K**.
Choose **Keep** within the remaining preview time, or **Cancel / Esc** to restore
the previous colors. Leaving WrOS or losing the client cannot confirm a change.
Off restores the original color curves. WrOS applies the saved setting when a text
console session starts, if the driver supports it. It isn't applied at boot, at
sign-in or on the graphical desk. The filter is initially off and needs no network.

These are approximate manual warmth controls, not a measured display white point
or a medical claim. The transform uses relative Planck spectral ratios at three
representative wavelengths, normalized to 6500 K, with green/blue floors for
legibility. On the console it scales captured calibration
instead of replacing it with a linear ramp. Adjustments start from that calibration.
6500 K, zero strength and Off preserve its exact sample values.

## Night light and automatic brightness on the graphical desk

Choose **Settings › System › Display › Night light and automatic brightness**.
Night light follows sunrise and sunset using the saved time zone. It uses
07:00 to 19:00 local time for daytime if it cannot calculate the schedule.
Fresh settings have a neutral day and a warmer night. Set **Day temperature**
and the night temperature alike for warmth all day.

Preview a choice and keep it within 15 seconds. Esc cancels the preview.
Night light applies to the outputs, including the lock screen. For physical
checks after resume and HDMI hotplug, see the [hardware checklist](HARDWARE_CHECKLIST.md).

Automatic brightness starts off. When it's on, it adjusts a supported laptop
backlight from what's on the screen, by at most 30%. A separate switch uses the
webcam to read the light in the room instead. If the webcam can't be used, WrOS
goes back to the screen contents. When you change the brightness yourself, that
becomes the new starting point. It doesn't pause automatic brightness.

The launcher restores the console's colours before sway starts. The saved Warm
screen is applied again only if a text console session follows.

## Native service and security boundary

Grimoire uses its existing bounded worker and typed `wros-sys` requests.
The render/input thread does no device, process or password work. Shared Settings
retains both editors, selection, caret, scroll, focus and undo history. A late
preview reply is cancelled without reopening Settings.

The narrow root-owned `wros-display` helper at its compiled Nix store path
accepts only status, bounded preview choices and token-bound Keep/Cancel. The
`org.wros.display` polkit rule requires an active local session and membership
in both `wros` and the `writingdeck` compatibility group; it grants no shell, command, path or device
access. Other callers are denied.
`pkexec --disable-internal-agent` prevents a competing terminal password reader
([upstream authentication-agent documentation](https://www.freedesktop.org/software/polkit/docs/latest/pkexec.1.html)).
The same flag also protects existing keyboard helper calls. Systemd-only boot
and rollback verbs are refused to polkit clients.

The non-setuid C bridge links Nixpkgs libdrm. It opens only fixed
`/dev/dri/card0..63` devices, requires DRM ownership, and captures **every active
output or fails**. It bounds counts, sizes and total data, verifies connector,
EDID, CRTC, mode and ramp identity, then applies and reads back all curves. A
partial setter or readback failure attempts exact restoration of every original
curve. A changed physical output is never given another monitor's calibration.
Drivers without readable/writable gamma controls report unavailable. Another
graphics session owning DRM also causes refusal; there is no palette/theme
substitute or unverified-success fallback.

Root-only state under `/run/wros-display` records the original baseline, expected
current curves and pre-preview restoration snapshot. A locked transaction arms
the independent **15-second systemd rollback timer before any color write**.
Failed or interrupted writes retain recovery state. Confirmation checks the
requesting UID, random token, monotonic deadline, actual readback and unchanged
configuration. An atomically written and fsynced generation in
`/etc/wros/display.json` is the durable commit point; a delayed timer cannot undo
it. Off confirmation clears the per-boot baseline after restoration. Unknown
configuration versions and external configuration changes are preserved. A gamma
mismatch before a new preview refuses that preview. While a preview owns the
output, its original snapshot remains the rollback target; concurrent color
managers during that transaction are not qualified.

NixOS builds the hardened bridge in `nixos/pkgs/c-helpers.nix`, packages the
shared manager in `nixos/pkgs/helpers.nix`, and declares the display policy and
units in `nixos/modules/`. The fake DRM library is used only by tests.

## Limits

The results from Debian builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#warm-screen).

Hotplug, mode changes, suspend/VT transitions and another color manager can
invalidate ownership or topology. The helper conservatively refuses mismatched
state and does not automatically reset another output. Full recovery across
those transitions, physical multi-monitor/colorimeter checks, complete renewed
installer acceptance and production display qualification remain on
the hardware checklist. The native boot fix was
[confirmed on the HP Stream for rc6](https://github.com/j5cfk7qm49-web/WrOS/issues/30#issuecomment-6691737700).
That does not qualify the new compositor colour path, which remains part of
[#92](https://github.com/j5cfk7qm49-web/WrOS/issues/92). Do not infer universal
display support or physical colour accuracy from VM and protocol tests.
