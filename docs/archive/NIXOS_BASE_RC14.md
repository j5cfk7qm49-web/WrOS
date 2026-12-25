# The rc14 size study and retired Debian helpers

History, moved from `docs/NIXOS_BASE.md`. It records what rc14 weighed, what was
removed to make it smaller, and which Debian helpers NixOS didn't take. The sizes
don't describe the current release. The current base is in
[NixOS base](../NIXOS_BASE.md).

## 6. Closure size baseline & Round 2 size reductions (`S1`, `D1`)

### Measured Round 2 baseline closure (before `S1` changes)

At the Round 2 baseline (`e7319a1`), `nix path-info -S` on the built `nixosConfigurations.wros` closure measured **`4.1 GiB` across `918` store paths** against the **`<= 3.0 GiB`** budget (`1.1 GiB` over budget):

| Baseline component | Measured size at `e7319a1` | Notes |
|---|---|---|
| `mbrola-voices` | `645 MiB` | Pulled in by default `pkgs.espeak-ng` (`mbrolaSupport = true` in nixpkgs); Debian `rc13` never shipped MBROLA diphone voice databases |
| `llvm-lib` | `540 MiB` | Pulled in by `pkgs.mesa` (shader compiler backend for DRI/Vulkan drivers) |
| `wros-firmware` | `355 MiB` | Included the entire `linux-firmware/lib/firmware/intel` directory alongside `i915` and Wi-Fi directories |
| `mesa` | `264 MiB` | OpenGL/EGL/GBM/Vulkan drivers used by `sway` and `grimoire` |
| `wros-prose-runtime` | `155 MiB` | Python virtualenv with `spacy`, `en_core_web_sm`, `proselint`, `nabokov`, `numpy` |
| Linux kernel modules | `144 MiB` | `pkgs.linuxPackages` kernel modules |
| `python3` | `128 MiB` | System Python 3 runtime used by helpers and prose runtime |
| `rclone` | `109 MiB` | Used by `wros-backup` and `wros-sync` for Google Drive |
| `libqmi` (+ `ModemManager`) | `67 MiB` | Cellular modem support enabled by default by `networking.networkmanager.enable = true` |
| `noto-fonts-cjk-sans` | `62 MiB` | Pulled in by NixOS's default `fonts.enableDefaultPackages` |
| `flite` | `60 MiB` | Transitive dependency in default multimedia packages |
| Linux kernel (`bzImage`) | `13.0 MiB` | Copied to `/boot/kernels/` (`WROS-ESP`) |
| Stage-1 `initrd` | `19.5 MiB` | Copied to `/boot/kernels/` (`WROS-ESP`) |

*(Note: LibreOffice and Pandoc are not in the WrOS closure; `grimoire` exports DOCX and EPUB natively in Rust, and PDF with Typst.)*

### Round 2 closure removals and individual expected savings (`S1`)

Because Nix cannot be executed inside the authoring container, the new post-trim total cannot be measured here and no new total is claimed. Each removal applied in Round 2, its individual expected saving from the measured baseline above, and its feature impact are listed below for measurement on the NixOS-WSL host:

1. **Disable MBROLA voices in `espeak-ng` (`(pkgs.espeak-ng.override { mbrolaSupport = false; })` in `nixos/modules/base.nix` and `nixos/modules/audio.nix`)**:
   - **Expected saving**: **`645 MiB`** (`mbrola-voices` plus the `mbrola` binary).
   - **Feature impact**: None for WrOS parity — `espeak-ng`'s built-in formant voices remain installed for read-aloud (`src/voice.rs`), matching Debian `rc13`, which never installed `mbrola` or `mbrola-*` voices. Only optional third-party `mb-*` MBROLA diphone voices are omitted.
2. **Disable cellular ModemManager (`networking.modemmanager.enable = false;` in `nixos/modules/network.nix`)**:
   - **Expected saving**: **`67 MiB`** (`libqmi` plus `ModemManager` and `libmbim`).
   - **Feature impact**: Cellular WWAN/LTE modems are not managed by NetworkManager; Wi-Fi (`wpa_supplicant`, `nmcli`) and Ethernet are unaffected.
3. **Disable default desktop font packs (`fonts.enableDefaultPackages = false; fonts.packages = [ pkgs.dejavu_fonts ];` in `nixos/modules/base.nix`)**:
   - **Expected saving**: **`62 MiB`** (`noto-fonts-cjk-sans` and default desktop font packs).
   - **Feature impact**: Grimoire uses its embedded Unifont glyph atlas. The Foot diagnostic uses `DejaVu Sans Mono`. Only non-Latin CJK fallback fonts in external Wayland apps are omitted.
4. **Remove `linux-firmware/lib/firmware/intel` from `wrosFirmware` (`nixos/modules/hardware.nix`)**:
   - **Expected saving**: Removes the `intel/` subdirectory (Intel Bluetooth `ibt-*`, IPU6 camera, Ice Lake/Xeon server NIC, and DSP audio blobs) from the `355 MiB` `wros-firmware` package while retaining `i915/` (Intel UHD 600 GuC/HuC/DMC display firmware), `iwlwifi*`, `rtlwifi`, `rtw88` (Realtek RTL8822BE on the HP Stream 11), `rtw89`, `ath9k_htc`, `ath10k`, `ath11k`, `brcm`, `mediatek`, `wireless-regdb`, and `sof-firmware`.
   - **Feature impact**: Intel Bluetooth and Intel IPU6 webcams lack firmware blobs; Wi-Fi (`iwlwifi`, Realtek, Atheros, Broadcom, MediaTek), Intel `i915` graphics, and SOF audio are unaffected.
   - **rc32**: The installed system carries the HP Stream's firmware only: RTL8822BE Wi-Fi
     (`wros-firmware-rtw88`), Gemini Lake graphics (`wros-firmware-i915-glk`), and
     `sof-firmware`, plus `wireless-regdb`. The live ISO carries every supported driver package
     listed in [the firmware policy](../../os/config/wifi-firmware.json), including the full `i915`
     package. Each package is built from linux-firmware and its [committed file list](../../nixos/firmware).
     The `firmware-lists-current` flake check compares the lists with the current kernel's
     module metadata. After updating the kernel or linux-firmware, regenerate the lists with
     `nix build .#wros-firmware-lists` and copy `result/*.txt` into `nixos/firmware/`.
     Some drivers (iwlwifi) name only their newest firmware API, and it may not be in
     linux-firmware yet: the list keeps the newest older version linux-firmware has, the one
     the kernel steps down to. Drivers with a folder per chip (ath10k, ath11k, mt76) get each
     named chip's whole folder, because they choose files in it at run time (`board-2.bin`
     where modinfo names `board.bin`). Requests nothing in linux-firmware can serve are printed
     as warnings in the build log. The installed system won't evaluate if the HP Stream's
     `rtw8822b_fw.bin` or `glk_dmc_ver1_04.bin` ever leaves its list.
     [The size check](../../tools/check-firmware-sizes.sh) measures the compressed packages; run it
     by hand after regenerating the lists. Every package must stay under 95 MB for thin updates,
     and `sign-thin.sh` refuses a bundle with a file over GitHub Pages' 100 MB limit.
5. **Disable XDG desktop sound/icon/menu/mime/autostart generators (`xdg.{sounds,icons,menus,mime,autostart}.enable = false;` in `nixos/modules/base.nix`) and drop the unused `pythonWithQr` (`qrcode` + `pillow`) wrapper in `nixos/pkgs/helpers.nix`**:
   - **Expected saving**: Removes `freedesktop` sound/icon themes and the duplicate `python3.withPackages (ps: [ ps.qrcode ps.pillow ])` environment (since `os/scripts/wros-link.py` renders QR codes in pure Python stdlib).
   - **Feature impact**: WrOS defaults to a fullscreen writing session under sway. Its kiosk configuration needs no desktop application menu or XDG icon theme.

## 7. Retired Debian helpers on NixOS (`H1`)

- **`wros-name-migrate` (retired on NixOS)**: On Debian, `os/scripts/wros-name-migrate.py` migrated `0.1.0~rc3` installations from the WritingDeck name to `wros` in place. Every NixOS installation starts at `0.1.0~rc14+` with the `wros` group and its `writingdeck` compatibility group created declaratively in `nixos/modules/base.nix`, so `wros-name-migrate` has no purpose on NixOS and is not installed into `wros-helpers`.
