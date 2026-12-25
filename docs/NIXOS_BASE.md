# NixOS base

How the NixOS layer of WrOS is put together: versions, partitions, start-up,
the settings that can change, and firmware. It's defined in
[`flake.nix`](../flake.nix) and [`nixos/modules/`](../nixos/modules).

## Current release and base

This is the one place in the docs that states these numbers. Other pages link here.

| What | Now | Set in |
|---|---|---|
| WrOS | rc36 (`0.1.0~rc36`). RC37 is being built. | [`os/VERSION`](../os/VERSION) |
| NixOS | 26.11 | [`flake.nix`](../flake.nix), [`flake.lock`](../flake.lock) |
| Rust | 1.100.1 | [`nixos/pkgs/default.nix`](../nixos/pkgs/default.nix) |
| Grimoire | 0.10.1 | [`Cargo.toml`](../Cargo.toml), [UPSTREAM](UPSTREAM.md) |

The version files are right if this table ever differs from them. Update it in
the change that moves a version.

## 1. Appliance model & evaluation boundary

- **Pinned inputs**: WrOS uses `nixpkgs` branch `nixos-26.11` at revision `dd3cfcafd3168dacca0c76edcb40f60247041ade` and the Rust toolchain pinned in [the package set](../nixos/pkgs/default.nix). WrOS targets `x86_64-linux` UEFI only (Secure Boot off).
- **State compatibility**: `system.stateVersion` stays at `26.05`, the state defaults that installed laptops already use. WrOS keeps GRUB and the systemd initrd. The existing `pkexec` wrapper and strict firewall reverse-path filtering are set explicitly because 26.11 changes their defaults.
- **Writing checks**: The offline prose tools use Python 3.13 for their locked wheels. System helpers use the release's default Python.
- **Rust builds**: The app and its tests keep the libraries selected by Cargo, including Brain's bundled SQLite. Nixpkgs 26.11 otherwise forces some of these libraries to link against system packages.
- **Zero on-device Nix evaluation or compilation**: The installed appliance never runs `nixos-rebuild`, `nix-build`, `nix build`, `nix-channel`, `nix-shell`, `nix develop`, `nix flake`, or `nixos-generate-config`, and never parses `.nix` files at runtime.
  - `nix.channel.enable = false` (`nixos/modules/base.nix`).
  - `nix.nixPath = lib.mkForce []` (`nixos/modules/base.nix`).
  - `nix.registry = lib.mkForce {}` (`nixos/modules/base.nix`).
  - `nix.settings.experimental-features = []` and `nix.settings.substituters = lib.mkForce []` (`nixos/modules/base.nix`).
  - `system.disableInstallerTools = true` (`nixos/modules/base.nix`).
  - No C/Rust compiler or build tool (`gcc`, `clang`, `rustc`, `cargo`, `gnumake`, `cmake`, `meson`, `ninja`) is present in `environment.systemPackages` (`nixos/modules/base.nix`).
- **Per-derivation source filtering (`U7`)**: WrOS filters the source inputs of its application and helper packages with `lib.fileset.toSource`. Documentation and module edits are excluded from Rust and C sources. Helper changes can rebuild Rust binaries that embed helper store paths. The Python suite still copies the full repository. See [`nixos/pkgs/`](../nixos/pkgs).

## 2. Partitioning & filesystem labels

All partitions and encrypted containers are mounted strictly by filesystem or partition label so one pre-built system closure boots on any target laptop without per-machine `hardware-configuration.nix` edits or literal disk UUIDs:

| Role | Label / Mapper | Filesystem | Mountpoint | Declared in |
|---|---|---|---|---|
| EFI System Partition (512 MiB) | `WROS-ESP` (`/dev/disk/by-label/WROS-ESP`) | `vfat` (`fmask=0077,dmask=0077`) | `/boot` | [`nixos/modules/boot.nix`](../nixos/modules/boot.nix) |
| LUKS2 encrypted partition | `WROS-LUKS` (`/dev/disk/by-label/WROS-LUKS`) | `crypto_LUKS` (Argon2id) | `/dev/mapper/wros_crypt` | [`nixos/modules/boot.nix`](../nixos/modules/boot.nix) |
| Encrypted root filesystem | `WROS-ROOT` (`/dev/disk/by-label/WROS-ROOT`) | `ext4` (`noatime`) | `/` | [`nixos/modules/boot.nix`](../nixos/modules/boot.nix) |
| Live installation ISO | `WROS_LIVE` | ISO9660 or copied FAT32 media, containing `/iso/nix-store.squashfs` | `/` (live) | [`nixos/modules/live.nix`](../nixos/modules/live.nix) |
| Offline update USB media | `WROS-UPDATE` | `ext4`, `vfat`, or `iso9660` | `/run/wros-update/media/<n>` | [`nixos/scripts/wros-update-engine.py`](../nixos/scripts/wros-update-engine.py) |

## 3. Bootloader, boot-check timeout & recovery entries (`B3`, `B4`)

- **GRUB UEFI bootloader**: `boot.loader.grub.enable = true`, `efiSupport = true`, `efiInstallAsRemovable = true`, `boot.loader.efi.canTouchEfiVariables = false`, `device = "nodev"`, and `configurationLimit = 3` (`nixos/modules/boot.nix`).
- **2-second hidden menu / 30-second failed-boot menu (`B3`)**: NixOS's `install-grub.pl` automatically emits `if [ -s $prefix/grubenv ]; then load_env; fi` at the top of `/boot/grub/grub.cfg` without setting any `have_grubenv` variable. `nixos/scripts/wros-install-core` creates the 1024-byte `/boot/grub/grubenv` block at install time, and `boot.loader.grub.extraConfig` in [`nixos/modules/boot.nix`](../nixos/modules/boot.nix) checks `if [ "${wros_boot_pending}" = "1" ]` directly: if the previous boot did not reach the login screen, GRUB sets `timeout_style=menu` and `timeout=30`; otherwise it uses `timeout_style=hidden` with `timeout=2`, then sets `wros_boot_pending=1` and runs `save_env wros_boot_pending`.
- During the hidden wait, GRUB paints the WrOS logo and passes the framebuffer to Linux. GRUB 2.14 skips clearing the terminal on automatic boot, so WrOS clears it as soon as it has loaded the picture to make the graphical terminal repaint.
- **Clearing the pending boot mark**: `systemd.services.wros-boot-ok` (`nixos/modules/boot.nix`), ordered `after = [ "greetd.service" ]`, ensures `/boot/grub/grubenv` exists (`grub-editenv /boot/grub/grubenv create` if missing or empty) and runs `grub-editenv /boot/grub/grubenv unset wros_boot_pending` once the login screen is reached.
- **Boot entries (`B4`)**: Specialisations in [`nixos/modules/boot.nix`](../nixos/modules/boot.nix) provide the two additional boot menu entries using `boot.loader.grub.configurationName` (which `install-grub.pl` reads from `$link/configuration-name`):
  - `specialisation.text-start`: sets `boot.loader.grub.configurationName = "WrOS (text start)"` and `boot.kernelParams = [ "wros.unlock=text" "wros.session=console" ]`.
  - `specialisation.recovery`: sets `boot.loader.grub.configurationName = "WrOS recovery"` and `boot.kernelParams = [ "wros.unlock=text" "systemd.unit=wros-recovery.target" ]`.

## 4. Early boot and disk unlock (`B1`, `B2`, `B5`)

**Plymouth asks for the disk password and shows start-up progress.** It's on by default in [`installed.nix`](../nixos/modules/installed.nix) and [`live.nix`](../nixos/modules/live.nix), and set up in [`plymouth.nix`](../nixos/modules/plymouth.nix). `wros-plymouth-prepare.service` reads the saved keyboard layout, colours and start-screen choice from the ESP first. With text start, Plymouth is skipped and systemd asks for the password in plain text.

The Ratatui start screens described below (`wros-initrd-unlock`, `wros-initrd-splash` and `wros-boot`) exist only when `wros.boot.plymouth.enable` is off.

- **Systemd stage-1 initrd (`B2`, `B5`)**: NixOS uses systemd for every initrd. [`nixos/modules/boot.nix`](../nixos/modules/boot.nix) sets `boot.initrd.systemd.emergencyAccess = false` (so a failed unlock or root mount never drops to an initrd emergency shell). `wros-boot`, `wros-console-reset`, `loadkeys`, and the compiled console keymaps (`wros-keymaps` at `/etc/wros/keymaps`) are included in the initrd via `boot.initrd.systemd.extraBin`, `boot.initrd.systemd.storePaths`, and `boot.initrd.systemd.contents`.
- **Graphical unlock hooked into `systemd-cryptsetup@wros_crypt.service` (`B1`)**: Without Plymouth, following the Clevis ramfs key pattern in `nixpkgs/nixos/modules/system/boot/luksroot.nix` (lines 1251–1289), `boot.initrd.luks.devices."wros_crypt"` sets `keyFile = "/crypt-ramfs/passphrase"` and `keyFileTimeout = 1` (with `fallbackToPassword` implied by systemd stage 1), and `boot.initrd.systemd.services.wros-initrd-unlock` runs `before = [ "systemd-cryptsetup@wros_crypt.service" ]`:
  1. Mounts a `0700` `ramfs` at `/crypt-ramfs` (unmounted by `ExecStop`).
  2. Mounts `/dev/disk/by-label/WROS-ESP` read-only (`ro,nodev,nosuid,noexec`) and copies `keyboard.json`, `boot-theme.toml`, and `boot-screen` from `/boot/wros-boot/` to `/etc/wros/` with a strict `head -c 8192` size cap, refusing symlinks.
  3. Extracts the `"layout"` field from `/etc/wros/keyboard.json` and allows only the four compiled layout names (`qwerty`, `colemak`, `colemak-dh-ansi`, `colemak-dh-iso`) before calling `/bin/loadkeys --unicode /etc/wros/keymaps/$layout.map`; no path from `/boot/wros-boot/` is ever executed.
  4. Runs `/bin/wros-boot unlock --tty /dev/console --theme /etc/wros/boot-theme.toml` to write `/crypt-ramfs/passphrase`.
- **How fallback to the standard text prompt is reached (`B1`)**: Text start and an explicit text setting skip the graphical prompt. Esc or an unsuccessful graphical prompt removes the temporary password and runs `wros-console-reset`. A submitted password is handed to `systemd-cryptsetup`; if it is rejected, systemd's standard text prompt handles further attempts.
- Without Plymouth, before switching to the installed system, `initrd-switch-root.service` leaves a best-effort marker in `/run`. After seeing the marker, the initrd splash can keep its frame for up to three seconds after a stop request, giving the installed splash time to draw. The initrd splash also exits eight seconds after seeing the marker or receiving its last progress reply, whichever comes first. Without the marker, a stop request gives the console back immediately for the text password prompt.

## 5. Mutable state table (`D1`, `H3`)

NixOS manages release-owned files through `environment.etc`, including release identity, version, update trust, PAM, greetd, defaults and, when supplied, Google client configuration. The live system also declares installed-closure metadata there. Writer-mutable settings use tmpfiles or installer-created files instead. See [`nixos/modules/base.nix`](../nixos/modules/base.nix), [`nixos/modules/live.nix`](../nixos/modules/live.nix) and [`nixos/scripts/wros-install-core`](../nixos/scripts/wros-install-core):

| Setting / State | Mutable path(s) | Seeded / written by | In `environment.etc`? |
|---|---|---|---|
| Keyboard layout | `/etc/wros/keyboard.json` and `/boot/wros-boot/keyboard.json` | Seeded by `tmpfiles.d` (`C /etc/wros/keyboard.json ... /etc/wros/defaults/keyboard.json`) and `wros-install-core`; updated by `wros-keyboard` | **No** (only `/etc/wros/defaults/keyboard.json` is in `environment.etc`) |
| Display settings | `/etc/wros/display.json` and `~/.config/wros/session.json` | Written by `wros-display` and session settings when configured | **No** |
| Boot theme | `/etc/wros/boot-theme.toml` and `/boot/wros-boot/boot-theme.toml` | Written by `wros-boot-settings` when the writer changes the start-screen theme; absent until configured (`wros-boot` uses its built-in default theme when absent) | **No** |
| Boot-screen switch | `/etc/wros/boot-screen` and `/boot/wros-boot/boot-screen` | Written by `wros-boot-settings` (`ratatui` or `text`); defaults to `ratatui` when absent | **No** |
| XKB layout | `/etc/default/keyboard` | Seeded by `tmpfiles.d` (`f /etc/default/keyboard ...`) and `wros-install-core`; updated by `wros-keyboard` | **No** |
| Timezone | `/etc/localtime` and `/etc/timezone` | `time.timeZone = null`; seeded by `wros-install-core`; updated by `timedatectl` / `wros-clock` | **No** |
| Hostname | `/etc/hostname` | `networking.hostName = lib.mkOverride 1400 ""` in `nixos/modules/base.nix` so NixOS does not overwrite `/etc/hostname`; seeded by `tmpfiles.d` (`f /etc/hostname ... wros\n`) and `wros-install-core` (`H3`) | **No** |
| Accounts & passwords | `/etc/passwd`, `/etc/shadow`, `/etc/group` | `users.mutableUsers = true`; writer account created by `wros-install-core`, updated by `wros-passwd` | **No** |
| Wi-Fi profiles | `/etc/NetworkManager/system-connections/` | Created `0700` by `tmpfiles.d` (`d /etc/NetworkManager/system-connections 0700 root root -`) and `wros-install-core`; written by NetworkManager (`nmcli`) | **No** |
| Update state & journal | `/var/lib/wros-update/` and `/nix/var/nix/gcroots/wros/` | Created by `tmpfiles.d` and managed by `wros-update-engine.py` | **No** |

## 6. Firmware lists

Firmware is chosen for each laptop. The installed system carries the HP Stream's
packages, and the update or the installer adds what another laptop needs. See
[Per-machine firmware sets](NIXOS_UPDATES.md#6-per-machine-firmware-sets-rc33-and-later).

- The installed system carries RTL8822BE Wi-Fi (`wros-firmware-rtw88`), Gemini
  Lake graphics (`wros-firmware-i915-glk`), `sof-firmware` and `wireless-regdb`.
- The live ISO carries every package in
  [the firmware policy](../os/config/wifi-firmware.json), including the full
  `i915` package.
- Each package is built from linux-firmware and its
  [committed file list](../nixos/firmware). The `firmware-lists-current` check
  compares the lists with the current kernel's module metadata.
- After updating the kernel or linux-firmware, run
  `nix build .#wros-firmware-lists` and copy `result/*.txt` into
  `nixos/firmware/`.
- Some drivers (iwlwifi) name only their newest firmware, and linux-firmware may
  not have it yet. The list then keeps the newest older version it does have,
  the one the kernel steps down to.
- Drivers with a folder for each chip (ath10k, ath11k, mt76) get each named
  chip's whole folder, because they choose files in it while running.
- Requests that nothing in linux-firmware can serve are warnings in the build log.
- The installed system won't evaluate if `rtw8822b_fw.bin` or
  `glk_dmc_ver1_04.bin` leaves its list.
- [The size check](../tools/check-firmware-sizes.sh) measures the compressed
  packages. Run it by hand after regenerating the lists. Each must stay under
  95 MB. See [Size limits](NIXOS_UPDATES.md#current-fetch-restriction).

## 7. What isn't in the system

LibreOffice and Pandoc aren't included. Grimoire writes Word and EPUB files
itself, and PDFs with Typst. Cellular modems, MBROLA voices, desktop font packs
and desktop menus are left out to save space. The rc14 measurements behind those
choices are in the [rc14 size study](archive/NIXOS_BASE_RC14.md).
