DUET REPORT 9

# Job 9: which files in `os/` are still used (#269)

Read at `development` 193fce3. This is a report only. Nothing was moved, deleted or changed.

## In short

`os/` holds 351 files.

| Group | Files |
| --- | --: |
| Ships on the laptop | 177 |
| Copied onto the laptop, but nothing there runs it | 2 |
| Used by a check that runs | 111 |
| Used only by something that never runs by itself | 39 |
| Used by nothing | 22 |

- **`os/` is not a leftover folder.** The laptop still gets almost every script in `os/scripts`, 20 of the 47 files in `os/config`, both C helpers, all licences and the version number from it.
- **The Debian update engine must stay.** `os/scripts/wros-update-engine.py` looks old, but the NixOS updater loads it when it starts (`nixos/scripts/wros-update-engine.py:41`) and stops without it.
- **Fifteen Debian files are kept alive only by a test**, and so are five helpers of the old virtual machine scripts. A check still reads these settings, units and scripts, though the laptop gets its own version from `nixos/`. Those checks stay green even if the laptop's version is wrong.
- **`nixos/PARITY.json` can't be trusted as a map.** No program reads it, and several rows are out of date. They are listed near the end.

## How I looked

1. I listed every tracked file in `os/` and searched the whole repository for its full path, its name, and for Python files its import name. I left out `docs/evidence`, `docs/archive` and the drafts in `docs/superpowers`.
2. I read every `.nix` file that takes files from `os/`, for whole folders (`os/scripts`, `os/licenses`, `os/python-tools`, `os/tests/protocols`), loops over names (`nixos/pkgs/helpers.nix:61`), and names built from a folder and an ending (`nixos/modules/updates.nix:22`).
3. I looked for programs that read a folder: the test runner takes every `os/tests/test_*.py`, and the shell check takes every `os/scripts/*.sh`.
4. A script made the tables. It stops if a file is missing from them, and it looks up every line number itself.

Two checks copy the whole repository: `app-suite` (`nixos/pkgs/app-tests.nix:77`) and `python-suite` (`nixos/pkgs/default.nix:72`). So any file could be read there. I count a file as used only if I found the test that reads it.

`tools/check-wros.py` also reads all of `os/` for line endings, `os/tests/test_name_leftovers.py` reads all of it for the old name, and `tools/nix-gates.sh:17` compiles every `os/tests/*.py`. None of these needs a file to exist, so they aren't counted.

`packaging/manifest.json` lists 74 files in `os/` with their old Debian places. Nothing builds a package from it any more. Only two tests open it (`os/tests/test_boot_settings.py:143` and `os/tests/test_boot_unlock.py:208`). It isn't counted as a use.

**When the checks run.** `python-suite`, `app-suite`, the Rust suites and the repository gates run on every pull request (`.github/workflows/nix-ci.yml`). The virtual machine checks in `nixos/tests` run only when someone starts them, or on a `ci/vm-*` branch.

## 1. Ships on the laptop (177)

| File | Read or used at | Notes |
| --- | --- | --- |
| `os/VERSION` | `flake.nix:64`, `tools/publish-nixos-updates.py:151`, `os/tests/test_update_workflow.py:51`, `docs/NIXOS_QUALIFICATION.md:3` | Moving it touches every one of these |
| `os/config/50-wros-boot-settings.rules` | `nixos/modules/polkit.nix:181`, `os/tests/test_boot_settings.py:134` |  |
| `os/config/50-wros-clock.rules` | `nixos/modules/polkit.nix:182` |  |
| `os/config/50-wros-display.rules` | `nixos/modules/polkit.nix:183` |  |
| `os/config/50-wros-installer.rules` | `nixos/modules/live.nix:217` | Live stick only |
| `os/config/50-wros-keyboard.rules` | `nixos/modules/polkit.nix:184` |  |
| `os/config/50-wros-lock.rules` | `nixos/modules/polkit.nix:185` |  |
| `os/config/50-wros-timezone.rules` | `nixos/modules/polkit.nix:186` |  |
| `os/config/50-wros-update.rules` | `nixos/modules/polkit.nix:187` |  |
| `os/config/51-wros-greeter-keyboard.rules` | `nixos/modules/polkit.nix:188`, `docs/GREETER_KEYBOARD.md:17` |  |
| `os/config/60-wros-brightness-keys.conf` | `nixos/modules/hardware.nix:83`, `os/tests/test_media_key.py:214` |  |
| `os/config/60-wros-no-connectivity-check.conf` | `nixos/modules/network.nix:19` |  |
| `os/config/60-wros-power-guard.conf` | `nixos/modules/guards.nix:61` |  |
| `os/config/60-wros-reboot-guard.conf` | `nixos/modules/guards.nix:63` |  |
| `os/config/60-wros-sleep-guard.conf` | `nixos/modules/guards.nix:62` |  |
| `os/config/60-wros-wifi-power.conf` | `nixos/modules/hardware.nix:82` |  |
| `os/config/keyboard.json` | `nixos/modules/base.nix:168` | The first keyboard layout, copied once |
| `os/config/update-trust/update-signers` | `nixos/modules/updates.nix:26`, `tools/publish-nixos-updates.py:31` | Named through the folder in `updates.nix`. Without it no update is accepted |
| `os/config/update-trust/wros-archive-keyring.gpg` | `nixos/modules/updates.nix:22`, `tools/publish-nixos-updates.py:30` | As above |
| `os/config/vlock.pam` | `nixos/modules/guards.nix:50`, `os/tests/test_console_lock.py:317` | `wros-lock` compares the text, so the lock stops if it differs |
| `os/config/wros-recovery.pam` | `nixos/modules/guards.nix:52` |  |
| `os/helpers/wros-console-reset.c` | `nixos/pkgs/c-helpers.nix:12`, `os/tests/test_console_reset.py:33` | Part of the start-up image, so a move rebuilds that image |
| `os/helpers/wros-display-hw.c` | `nixos/pkgs/c-helpers.nix:36`, `os/tests/test_display_bridge.py:26` |  |
| `os/licenses/RUST-THIRD-PARTY-NOTICES.txt` | `nixos/pkgs/licenses.nix:35`, `docs/software-licenses.json:14972`, `tools/check-wros.py:105` |  |
| `os/licenses/WORDNET-3.0-NOTICE.txt` | `nixos/pkgs/licenses.nix:35`, `docs/lexicon-licenses.json:9` |  |
| `os/licenses/python/` (94 files) | `nixos/pkgs/licenses.nix:37` | Whole folder copied |
| `os/licenses/upstream/` (23 files) | `nixos/pkgs/licenses.nix:36` | Every `.txt` copied |
| `os/python-tools/requirements.lock` | `nixos/pkgs/prose-runtime.nix:8`, `tools/prepare-prose-tools.py:31`, `os/tests/test_rc_upstream_report.py:28` | Read while the prose engine is built |
| `os/python-tools/wheel-metadata/` (8 files) | `tools/prepare-prose-tools.py:131`, `nixos/pkgs/prose-runtime.nix:8` | The whole folder is read; `docs/python-tools-lock.json` names it |
| `os/scripts/generate-keymaps.sh` | `nixos/pkgs/keymaps.nix:7`, `os/tests/test_keyboard.py:424`, `tools/nix-gates.sh:16` | Runs while the keyboard maps are built; the maps ship. The gate finds it by `*.sh` and fails if none is left |
| `os/scripts/wros-backup` | `nixos/pkgs/helpers.nix:63`, `src/backup_service.rs:554`, `nixos/tests/brain-backup.nix:5`, `os/tests/test_backup.py:17`, `os/tests/test_library_drop.py:13`, `os/tests/test_native_brain_backup.py:14` | The Rust test build names the path, so a move changes Rust code too |
| `os/scripts/wros-boot-settings` | `nixos/pkgs/helpers.nix:62`, `os/tests/test_boot_settings.py:16` |  |
| `os/scripts/wros-clock` | `nixos/pkgs/helpers.nix:62`, `os/tests/test_clock.py:1` |  |
| `os/scripts/wros-display` | `nixos/pkgs/helpers.nix:62`, `os/tests/test_display_manager.py:15`, `os/tests/test_compositor_preferences.py:10` |  |
| `os/scripts/wros-import-media` | `nixos/pkgs/helpers.nix:64`, `os/tests/test_import_media.py:14` |  |
| `os/scripts/wros-keyboard` | `nixos/pkgs/helpers.nix:62`, `docs/LINUX_SYSTEM_INTEGRATION.md:61`, `os/tests/test_keyboard.py:13` |  |
| `os/scripts/wros-link.py` | `nixos/pkgs/helpers.nix:210`, `os/tests/test_link.py:1` | Installed under another name, `link.py` |
| `os/scripts/wros-lock` | `nixos/pkgs/helpers.nix:64`, `os/tests/test_console_lock.py:13` |  |
| `os/scripts/wros-night-light` | `nixos/pkgs/helpers.nix:62`, `os/tests/test_display_manager.py:21` |  |
| `os/scripts/wros-passwd` | `nixos/pkgs/helpers.nix:63`, `os/tests/test_passwd_helper.py:1` |  |
| `os/scripts/wros-recovery` | `nixos/pkgs/helpers.nix:64`, `os/tests/test_recovery_menu.py:12` |  |
| `os/scripts/wros-session` | `nixos/pkgs/helpers.nix:64`, `docs/LINUX_SYSTEM_INTEGRATION.md:71`, `os/tests/test_session_launcher.py:1`, `os/tests/test_session_headless.py:16` |  |
| `os/scripts/wros-sound` | `nixos/pkgs/helpers.nix:63`, `os/tests/test_sound.py:1` |  |
| `os/scripts/wros-sync` | `nixos/pkgs/helpers.nix:63`, `src/sync_service.rs:84`, `os/tests/test_sync.py:1` | The Rust test build names the path, so a move changes Rust code too |
| `os/scripts/wros-update` | `nixos/pkgs/helpers.nix:65` |  |
| `os/scripts/wros-update-apply` | `nixos/pkgs/helpers.nix:66` | Name taken from a list in a loop |
| `os/scripts/wros-update-cancel` | `nixos/pkgs/helpers.nix:65` | Name taken from a list in a loop |
| `os/scripts/wros-update-engine.py` | `nixos/pkgs/helpers.nix:214`, `nixos/scripts/wros-update-engine.py:45`, `docs/NIXOS_UPDATES.md:3` | **The updater can't start without it**: the NixOS engine loads it as `debian_engine.py`. Its dpkg and APT parts can't run there |
| `os/scripts/wros-update-fetch` | `nixos/pkgs/helpers.nix:66` | Name taken from a list in a loop |
| `os/scripts/wros-update-healthy` | `nixos/pkgs/helpers.nix:67` | Name taken from a list in a loop |
| `os/scripts/wros-update-media` | `nixos/pkgs/helpers.nix:66` | Name taken from a list in a loop |
| `os/scripts/wros-update-repair` | `nixos/pkgs/helpers.nix:65` | Name taken from a list in a loop |
| `os/scripts/wros-update-rollback` | `nixos/pkgs/helpers.nix:67` | Name taken from a list in a loop |
| `os/scripts/wros-update-stage` | `nixos/pkgs/helpers.nix:65` | Name taken from a list in a loop |
| `os/scripts/wros-ytm` | `nixos/pkgs/helpers.nix:129`, `os/tests/test_wros_ytm.py:14` |  |

## 2. Copied onto the laptop, but nothing there runs it (2)

| File | Read or used at | Notes |
| --- | --- | --- |
| `os/config/wros-keys-triggers.conf` | `nixos/pkgs/helpers.nix:57`, `os/tests/test_media_key.py:162` | Only the old Python key handler reads it. The running key service gets its keys from `nixos/modules/hardware.nix:4` |
| `os/scripts/wros-media-key` | `nixos/pkgs/helpers.nix:63`, `os/tests/test_media_key.py:1` | Copied onto the laptop, but the keys run the Rust program since rc30 (`nixos/pkgs/paths.nix:56`) |

## 3. Used by a check that runs (111)

| File | Read or used at | Notes |
| --- | --- | --- |
| `os/config/greetd-start-screen.conf` | `os/tests/test_boot_unlock.py:206` | Replaced by `nixos/modules/session.nix` |
| `os/config/greetd.service` | `os/tests/test_boot_unlock.py:210` | Also three Debian VM scripts |
| `os/config/org.wros.boot-settings.policy` | `os/tests/test_boot_settings.py:129` | The laptop gets the copy written in `nixos/modules/polkit.nix:8` |
| `os/config/terminal/crossterm-mio-readiness.patch` | `tools/audit-terminal-library.py:31`, `os/config/terminal/crossterm-upstream.json:92` | The name is read from the JSON file beside it. Also `.gitattributes:12` |
| `os/config/terminal/crossterm-upstream.json` | `tools/audit-terminal-library.py:18`, `tools/nix-gates.sh:13` |  |
| `os/config/triggerhappy-wros.conf` | `os/tests/test_media_key.py:199` | Replaced by `nixos/modules/hardware.nix` and `base.nix` |
| `os/config/wros-keys-sysusers.conf` | `os/tests/test_media_key.py:207` | Replaced by `nixos/modules/hardware.nix` and `base.nix` |
| `os/config/wros-keys-tmpfiles.conf` | `os/tests/test_media_key.py:216` | Replaced by `nixos/modules/hardware.nix` and `base.nix` |
| `os/config/wros-suspend.conf` | `os/tests/test_console_lock.py:81` | The laptop gets `nixos/modules/guards.nix:67` |
| `os/initramfs/askpass` | `os/tests/test_boot_unlock.py:14` | The laptop unlocks through `nixos/modules/boot.nix` |
| `os/initramfs/wros-boot-hook` | `os/tests/test_boot_unlock.py:15` | As above |
| `os/scripts/install-plan.py` | `os/tests/test_install_plan.py:9`, `tools/nix-gates.sh:17` | The Debian installer's planner |
| `os/scripts/wros-name-migrate.py` | `os/tests/test_name_migration.py:7`, `os/tests/test_name_leftovers.py:20` | Renames an rc3 Debian system. Never used on NixOS (`docs/NIXOS_BASE.md`) |
| `os/systemd/wros-boot-rebuild.path` | `os/tests/test_boot_settings.py:139` | The laptop gets the unit written in `nixos/modules/boot.nix:366` |
| `os/systemd/wros-boot-rebuild.service` | `os/tests/test_boot_settings.py:138` | The laptop gets the unit written in `nixos/modules/boot.nix:366` |
| `os/systemd/wros-boot-splash.service` | `os/tests/test_boot_unlock.py:189` | The laptop gets the unit written in `nixos/modules/boot.nix:315` |
| `os/systemd/wros-display.service` | `os/tests/test_display_manager.py:577`, `os/tests/display_vm.py:76` | The laptop gets the unit written in `nixos/modules/session.nix:154` |
| `os/tests/fake-display-drm.c` | `os/tests/test_display_bridge.py:28` |  |
| `os/tests/fixture_storage.py` | `os/tests/test_fixture_storage.py:7` | Kept alive only by its own test. Its real users are Debian VM scripts |
| `os/tests/gamma-frozen-parent.py` | `nixos/pkgs/rust-packages.nix:181`, `tests/colour_process.rs:25` |  |
| `os/tests/graphical_driver.py` | `os/tests/test_graphical_driver.py:11` | Kept alive only by its own test. Its real users are Debian VM scripts |
| `os/tests/installed_boot.py` | `os/tests/test_installed_boot.py:3` | Kept alive only by its own test. Its real users are Debian VM scripts |
| `os/tests/native_installer_guest.py` | `os/tests/test_native_installer_guest.py:13` | Kept alive only by its own test. Its real users are Debian VM scripts |
| `os/tests/native_target_audit.py` | `os/tests/test_native_target_audit.py:6` | Kept alive only by its own test. Its real users are Debian VM scripts |
| `os/tests/protocols/README.md` | `nixos/pkgs/rust-packages.nix:183` | Copied with the folder; nothing reads it. It says where the XML comes from, so **keep it** |
| `os/tests/protocols/virtual-keyboard-unstable-v1.xml` | `nixos/pkgs/rust-packages.nix:183`, `tests/driven.rs:686`, `tools/graphical_trial.py:152` |  |
| `os/tests/rc32-update-engines.tar.gz` | `nixos/tests/rc32-update-engines.nix:4`, `os/tests/test_nixos_bundle_tool.py:423` | Proves that a laptop on rc32 can still update. The file inside it keeps the old path |
| `os/tests/rc_vm_forms.py` | `os/tests/test_backup_pty.py:11`, `os/tests/test_shell_pty.py:61` | Looks like a Debian VM file, but two current tests use its `inside_box` |
| `os/tests/terminal_screen.py` | `os/tests/test_secondary_pty.py:21`, `os/tests/test_terminal_screen.py:3` | Every terminal test needs it |
| `test_argon_writing_pty.py`, `test_backup_pty.py`, `test_export_preflight_pty.py`, `test_footnote_context_pty.py`, `test_footnote_insert_pty.py`, `test_footnote_navigator_pty.py`, `test_input_pty.py`, `test_installer_pty.py`, `test_knowledge_pty.py`, `test_lexicon_pty.py`, `test_local_session_privacy_pty.py`, `test_manuscript_footnote_pty.py`, `test_passage_restore_pty.py`, `test_pins_pty.py`, `test_rc7_pty.py`, `test_review_notes_pty.py`, `test_shell_pty.py`, `test_spark_pty.py`, `test_story_identity_pty.py`, `test_workflow_pty.py` | `tools/nix-python-suite.py:50` | The other terminal tests; see job 8 |
| `os/tests/test_backup.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_boot_logo.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_boot_settings.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:97` | One of its tests reads three old Debian files and `packaging/manifest.json` |
| `os/tests/test_boot_unlock.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:97` | Part tests NixOS files, part only the old Debian hook and units |
| `os/tests/test_check_wros.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:101` |  |
| `os/tests/test_checks_pty.py` | `tools/nix-python-suite.py:50` | Imported by 4 other files |
| `os/tests/test_cli.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_clock.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:96` |  |
| `os/tests/test_compositor_preferences.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_console_lock.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:101` |  |
| `os/tests/test_console_reset.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_display_bridge.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_display_manager.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:98` | Imported by 1 other file |
| `os/tests/test_docx_footnotes_render.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_epub_footnotes.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_fixture_storage.py` | `tools/nix-python-suite.py:50` | Tests a Debian VM helper only |
| `os/tests/test_graphical_driver.py` | `tools/nix-python-suite.py:50` | Tests a Debian VM helper only |
| `os/tests/test_graphical_trial.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_greeter_session.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_import_media.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_install_plan.py` | `tools/nix-python-suite.py:50` | Its subject, the Debian planner, isn't used on NixOS |
| `os/tests/test_installed_boot.py` | `tools/nix-python-suite.py:50` | Tests a Debian VM helper only |
| `os/tests/test_journal_pty.py` | `tools/nix-python-suite.py:50` | Imported by 23 other files |
| `os/tests/test_keyboard.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:96` |  |
| `os/tests/test_library_drop.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_line_endings.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_link.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_media_key.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:96` | Tests the old Python handler; two checks read `hardware.nix` |
| `os/tests/test_mla_export.py` | `tools/nix-python-suite.py:50`, `nixos/tests/mla-paper.nix:21` |  |
| `os/tests/test_name_leftovers.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_name_migration.py` | `tools/nix-python-suite.py:50` | Its subject, the rename script, isn't used on NixOS |
| `os/tests/test_native_brain_backup.py` | `tools/nix-python-suite.py:50`, `nixos/tests/brain-backup.nix:7` |  |
| `os/tests/test_native_installer_guest.py` | `tools/nix-python-suite.py:50` | Tests a Debian VM helper only |
| `os/tests/test_native_target_audit.py` | `tools/nix-python-suite.py:50` | Tests a Debian VM helper only |
| `os/tests/test_nixos_bundle_tool.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:100` |  |
| `os/tests/test_nixos_install_core.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:98` |  |
| `os/tests/test_nixos_installer.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:98` |  |
| `os/tests/test_nixos_update.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:98` |  |
| `os/tests/test_outputs_on.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_passwd_helper.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:96` |  |
| `os/tests/test_productivity_pty.py` | `tools/nix-python-suite.py:50` | Imported by 4 other files |
| `os/tests/test_prose_pty.py` | `tools/nix-python-suite.py:50` | Imported by 1 other file |
| `os/tests/test_prose_runtime.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_rc_nixpkgs_report.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:101` |  |
| `os/tests/test_rc_upstream_report.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:101` |  |
| `os/tests/test_recovery_menu.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:97` |  |
| `os/tests/test_secondary_pty.py` | `tools/nix-python-suite.py:50` | Imported by 30 other files |
| `os/tests/test_session_headless.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_session_launcher.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:97` |  |
| `os/tests/test_session_lock.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:101` |  |
| `os/tests/test_sound.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:96` |  |
| `os/tests/test_spark_corpus.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_sync.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_terminal_screen.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/test_unifont_preview.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:100` |  |
| `os/tests/test_update_reply_contract.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:100` |  |
| `os/tests/test_update_workflow.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:100` |  |
| `os/tests/test_wros_firmware.py` | `tools/nix-python-suite.py:50`, `nixos/pkgs/default.nix:99` |  |
| `os/tests/test_wros_ytm.py` | `tools/nix-python-suite.py:50` |  |
| `os/tests/wayland-gamma-server.c` | `nixos/pkgs/rust-packages.nix:180`, `tests/support/gamma.rs:46` | The Rust test joins the folder and the name |
| `os/tests/wayland-keys.c` | `nixos/pkgs/rust-packages.nix:184`, `tests/driven.rs:706`, `tools/graphical_trial.py:157` |  |
| `os/tests/wlr-gamma-control-unstable-v1.xml` | `nixos/pkgs/rust-packages.nix:179`, `tests/support/gamma.rs:27` | As above |

## 4. Used only by something that never runs by itself (39)

Most of these start a virtual machine from a Debian image. The programs that built that image are gone, so I believe they can't run any more. I didn't try.

| File | Read or used at | Notes |
| --- | --- | --- |
| `os/config/greetd.toml` | `os/tests/console_lock_vm.py:71`, `os/tests/greeter_vm.py:70` |  |
| `os/config/installer.preseed` | `os/tests/install_vm.py:97`, `os/tests/installer_safety_vm.py:55`, `os/tests/native_installer_vm.py:215` | `test_line_endings.py` uses only the name, in a made-up folder |
| `os/config/installer/native-crypto-passphrase` | `os/tests/native_installer_vm.py:209`, `tools/nix-gates.sh:16` | The gate only checks its spelling as a shell script, and fails if the file is gone |
| `os/config/org.wros.display.policy` | `os/tests/display_vm.py:74` | The laptop gets the copy in `nixos/modules/polkit.nix:36` |
| `os/config/org.wros.lock.policy` | `os/tests/console_lock_vm.py:69` | The laptop gets the copy in `nixos/modules/polkit.nix:84` |
| `os/python-tools/en_core_web_sm-3.8.0-meta.json` | `tools/capture-prose-tool-lock.py:143`, `docs/prose-model-licenses.json:15` | Written by a tool that is run by hand. The shipped licence page names it as the model's card, so **keep it** |
| `os/systemd/wros-display-revert.service` | `os/tests/display_vm.py:76` | The laptop gets the unit written in `nixos/modules/session.nix:173` |
| `os/systemd/wros-display-revert.timer` | `os/tests/display_vm.py:76` | The laptop gets the unit written in `nixos/modules/session.nix:186` |
| `os/tests/boot_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/console_lock_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/display_vm.py` | `docs/TESTING.md:295` | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/graphical_session_vm.py` | `docs/GRAPHICAL_TRIAL.md:36` | Run by hand on a Debian image that this repository no longer builds. `check-wros.py` checks that link |
| `os/tests/greeter_power_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/greeter_vm.py` | `docs/NATIVE_GREETER.md:111` | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/guest-checks-probe.py` | `os/tests/guest-boot-probe.py:72` |  |
| `os/tests/guest-console-lock.py` | `os/tests/console_lock_vm.py:56` |  |
| `os/tests/guest-display-probe.py` | `os/tests/display_vm.py:64` |  |
| `os/tests/guest-greeter-probe.py` | `os/tests/greeter_vm.py:62`, `os/tests/console_lock_vm.py:57` |  |
| `os/tests/guest-keyboard-probe.py` | `os/tests/keyboard_vm.py:65` |  |
| `os/tests/guest-prose-probe.py` | `os/tests/guest-boot-probe.py:78` |  |
| `os/tests/hold-drm-master.c` | `os/tests/graphical_session_vm.py:323` | Named there without `.c`, as a built program |
| `os/tests/install_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/installer_safety_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/keyboard_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/live_session_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/media_keys_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/native_installer_vm.py` | `docs/NATIVE_INSTALLER.md:51` | Run by hand on a Debian image that this repository no longer builds. `check-wros.py` checks that link |
| `os/tests/rc_vm.py` | `os/tests/rc_vm_phases.py:36` | Used by the scripts of this group |
| `os/tests/rc_vm_attach.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/rc_vm_explore.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/rc_vm_guest.py` | `os/tests/rc_vm_phases.py:44` |  |
| `os/tests/rc_vm_phases.py` | `os/tests/sound_vm.py:16`, `nixos/tests/console-lock.nix:48` | The NixOS tests name it only in comments |
| `os/tests/restart_app_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/sound_vm.py` | nothing | Run by hand on a Debian image that this repository no longer builds |
| `os/tests/test_update.py` | `tools/nix-python-suite.py:20` | On the list of tests that are left out. The runner fails if the list names a missing file, so change both together |
| `os/tests/test_update_live.py` | `tools/nix-python-suite.py:21` | On the list of tests that are left out. The runner fails if the list names a missing file, so change both together |
| `os/tests/test_update_rollback.py` | `tools/nix-python-suite.py:22` | On the list of tests that are left out. The runner fails if the list names a missing file, so change both together |
| `os/tests/test_update_support.py` | `tools/nix-python-suite.py:24` | On the list of tests that are left out. The runner fails if the list names a missing file, so change both together |
| `os/tests/test_update_transactions.py` | `tools/nix-python-suite.py:23` | On the list of tests that are left out. The runner fails if the list names a missing file, so change both together |

## 5. Used by nothing (22)

"Nothing" means that no program reads the file. Four of these must still not be deleted just like that: see the notes.

| File | Read or used at | Notes |
| --- | --- | --- |
| `os/config/60-wros-quiet-console.conf` | `nixos/modules/guards.nix:76` | The value is typed again there. Only a comment names the file |
| `os/config/60-wros-sysrq.conf` | `nixos/modules/guards.nix:75` | The value is typed again there. Only a comment names the file |
| `os/config/90-wros-backlight.rules` | `nixos/modules/hardware.nix:88` | The rule is typed again there. Only comments name the file |
| `os/config/installer/README.md` | nothing | A page about the current installer that no page links to. Its text may be worth moving to `docs/` |
| `os/config/org.wros.clock.policy` | `nixos/modules/polkit.nix:22` | The laptop gets the copy written there. Nothing reads this file |
| `os/config/org.wros.keyboard.policy` | `nixos/modules/polkit.nix:64` | The laptop gets the copy written there. Nothing reads this file |
| `os/config/org.wros.update.policy` | `nixos/modules/polkit.nix:111` | The laptop gets the copy written there. Nothing reads this file |
| `os/config/packages.txt` | nothing | The Debian package list. Even the old manifest doesn't name it |
| `os/config/terminal/README.md` | `docs/INPUT_OWNERSHIP.md:27` | Only that link. `check-wros.py` fails if the file goes and the link stays. It holds the notice for the patch beside it, so **keep it with the patch** |
| `os/config/wifi-firmware.json` | `docs/NIXOS_BASE.md:113`, `tools/generate-wros-manifests.py:148` | A link and a name copied into a list. Nothing reads its contents, though `PARITY.json` says `hardware.nix` does |
| `os/config/wros-graphics.conf` | `nixos/modules/base.nix:106` | The login account gets the same group there |
| `os/config/wros-profile.sh` | `nixos/modules/session.nix:102` | The laptop gets the version written there |
| `os/systemd/wros-boot-ok.service` | nothing | The laptop gets the unit written in `nixos/modules/boot.nix:297` |
| `os/systemd/wros-keyboard-revert.service` | nothing | The laptop gets the unit written in `nixos/modules/session.nix:129` |
| `os/systemd/wros-keyboard-revert.timer` | nothing | The laptop gets the unit written in `nixos/modules/session.nix:141` |
| `os/systemd/wros-keyboard.service` | nothing | The laptop gets the unit written in `nixos/modules/session.nix:110` |
| `os/systemd/wros-offline-update.service` | nothing | The laptop gets the unit written in `nixos/modules/updates.nix:54` |
| `os/systemd/wros-recovery.service` | nothing | The laptop gets the unit written in `nixos/modules/recovery.nix:11` |
| `os/systemd/wros-recovery.target` | nothing | The laptop gets the unit written in `nixos/modules/recovery.nix:3` |
| `os/systemd/wros-update-reconcile.service` | nothing | The laptop gets the unit written in `nixos/modules/updates.nix:84` |
| `os/tests/guest-boot-probe.py` | nothing | **Not sure.** The removed image builder put it in the VM. `boot_vm.py` may still expect its output |
| `os/tests/wros-boot-probe.service` | `os/tests/keyboard_vm.py:73` | **Not sure.** That line fills the program this unit starts, in an image that already holds the unit |

## 6. The "kept" rows in `nixos/PARITY.json` (145)

Nothing reads `PARITY.json`. `os/tests/test_name_leftovers.py:22` only skips it.

**95 test rows.** 71 are used by a check that runs, 22 only by something that never runs, and 2 by nothing. Details are in the tables above.

- Never run: `display_vm.py`, `graphical_session_vm.py`, `greeter_power_vm.py`, `greeter_vm.py`, `guest-checks-probe.py`, `guest-console-lock.py`, `guest-display-probe.py`, `guest-greeter-probe.py`, `guest-keyboard-probe.py`, `guest-prose-probe.py`, `hold-drm-master.c`, `media_keys_vm.py`, `rc_vm.py`, `rc_vm_attach.py`, `rc_vm_explore.py`, `rc_vm_guest.py`, `rc_vm_phases.py`, `restart_app_vm.py`, `sound_vm.py`, `test_update_live.py`, `test_update_support.py`, `test_update_transactions.py`.
- Nothing: `guest-boot-probe.py`, `wros-boot-probe.service`.

**5 rows for sources in `os/`.** The two terminal files and `os/python-tools/wheel-metadata/` and `update-signers` are used, as above. `os/config/terminal/README.md` is only linked to.

**20 rows for tools:**

| Tool | Used by | Where | Notes |
| --- | --- | --- | --- |
| `tools/audit-terminal-library.py` | a check that runs | `tools/nix-gates.sh:13` |  |
| `tools/audit-writing-checks-assets.py` | a check that runs | `tools/nix-gates.sh:15` |  |
| `tools/build-spark-corpus.py` | a check that runs | `tools/nix-gates.sh:14` | Also `os/tests/test_spark_corpus.py` |
| `tools/capture-prose-tool-lock.py` | run by hand | nothing names it | Nothing names it. It writes `requirements.lock`, so it is needed for the next engine update |
| `tools/capture-wros-screens.py` | run by hand | `docs/TESTING.md:381` |  |
| `tools/check-wros.py` | a check that runs | `tools/nix-gates.sh:23` | Also two Python tests |
| `tools/demo.py` | run by hand | `src/shots.rs:811` | Makes the moving demo |
| `tools/generate-keyboard-reference.py` | run by hand | `tools/check-wros.py:133` | The gate tells you to run it |
| `tools/graphical-trial.sh` | run by hand | nothing names it | Only starts `graphical_trial.py` |
| `tools/graphical_trial.py` | a check that runs | `os/tests/test_graphical_trial.py:11` | Also linked from `docs/GRAPHICAL_TRIAL.md` |
| `tools/measure-prose-tools.py` | run by hand | nothing names it | Nothing names it |
| `tools/measure-writing-checks.py` | run by hand | nothing names it | Nothing names it. Imports two terminal tests |
| `tools/media_constants.py` | never runs by itself | `os/tests/rc_vm_phases.py:41` | Goes with the Debian VM scripts |
| `tools/prepare-prose-tools.py` | ships (used in the build) | `nixos/pkgs/prose-runtime.nix:57` | Builds the prose engine that ships |
| `tools/push-writingdeck-to-wros.sh` | nothing | nothing names it | The old name of the next one |
| `tools/push-wros-source.sh` | run by hand | `docs/NAMING_MIGRATION.md:10` | **Not sure** whether anyone still runs it |
| `tools/screenshots.py` | run by hand | nothing names it | From GrimoireTUI, for its pictures |
| `tools/site_themes.py` | run by hand | nothing names it | From GrimoireTUI, for the site |
| `tools/winget.py` | run by hand | nothing names it | From GrimoireTUI, for Windows releases |
| `tools/wros_source.py` | never runs by itself | `tools/check-wros.py:135` | Only with `--require-current-evidence`, which nothing passes. Also seven VM scripts and two measuring tools, by hand |

**25 rows for paths on the laptop.** These aren't files in the repository but places the app reads. 9 of them appear only in tests, as examples, so they say nothing about the laptop.

| Path on the laptop | Used by the app at | Notes |
| --- | --- | --- |
| `/etc/default` | `crates/wros-input/src/native/reader.rs:136`, `crates/wros-input/src/native/reader.rs:172` |  |
| `/etc/default/keyboard` | `crates/wros-input/src/native/reader.rs:172` |  |
| `/etc/hostname` | `crates/grimoire-core/src/resume.rs:50` |  |
| `/etc/localtime` | `crates/grimoire-core/src/accounting.rs:64`, `src/app/wros/bar_clock.rs:68` |  |
| `/etc/passwd` | `crates/wros-greeter/src/bin/wros-wayland-locker/linux.rs:501`, `crates/wros-greeter/src/main.rs:376` |  |
| `/etc/shadow` | `crates/grimoire-core/src/workspaces.rs:449` | Only in a test |
| `/etc/timezone` | `crates/grimoire-core/src/accounting.rs:72` |  |
| `/etc/wros/VM-DEMO-ONLY` | `src/console_lock.rs:39`, `src/console_lock.rs:47`, `src/live_installer.rs:53` |  |
| `/etc/wros/boot-theme.toml` | `crates/wros-boot/src/lib.rs:15`, `crates/wros-greeter/src/bin/wros-lock-screen/main.rs:236`, `crates/wros-greeter/src/main.rs:386`, `src/app.rs:1075` |  |
| `/etc/wros/display.json` | `src/compositor_warmth/runtime.rs:28`, `src/compositor_warmth/runtime.rs:87` |  |
| `/run/media/` | `crates/wros-sys/src/system_views/updates.rs:610` | The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |
| `/run/media/writer/WROS-UPDATE` | `crates/wros-sys/src/linux/tests.rs:352` | Only in a test. The row names `crates/wros-sys/src/linux.rs`, where it no longer is |
| `/run/wros-keys/changed` | `src/gauges.rs:323` |  |
| `/run/wros-update` | `crates/wros-sys/src/system_views/updates.rs:602`, `crates/wros-sys/src/system_views/updates.rs:636`, `src/app/shell/update_form.rs:15` | The row names `crates/wros-sys/src/linux.rs`, where it no longer is |
| `/run/wros-update/media/` | `crates/wros-sys/src/system_views/updates.rs:602` | The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |
| `/run/wros-update/media/../../x` | `crates/wros-sys/src/update_tests.rs:457` | Only in a test |
| `/run/wros-update/media/0` | `crates/wros-sys/src/linux/tests.rs:354` | Only in a test. The row names `crates/wros-sys/src/lib.rs`, `crates/wros-sys/src/linux.rs`, where it no longer is |
| `/run/wros-update/staging` | `crates/wros-sys/src/linux/tests.rs:305` | Only in a test. The row names `crates/wros-sys/src/linux.rs`, where it no longer is |
| `/run/wros-update/staging/x` | `crates/wros-sys/src/system_views/updates.rs:682` | Only in a test. The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |
| `/var/cache/wros-update/online/` | `crates/wros-sys/src/progress.rs:23`, `crates/wros-sys/src/system_views/updates.rs:605` | The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |
| `/var/cache/wros-update/online/0123456789abcdef` | `crates/wros-sys/src/system_views/updates.rs:672` | Only in a test. The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |
| `/var/cache/wros-update/x` | `crates/wros-sys/src/system_views/updates.rs:674` | Only in a test. The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |
| `/var/lib/wros-update` | `crates/wros-sys/src/progress.rs:24`, `crates/wros-sys/src/progress.rs:25` | The row names `crates/wros-sys/src/linux.rs`, where it no longer is |
| `/var/lib/wros-update/public` | `crates/wros-sys/src/progress.rs:24`, `crates/wros-sys/src/progress.rs:25` | The row names `crates/wros-sys/src/linux.rs`, where it no longer is |
| `/var/lib/wros-update/x` | `crates/wros-sys/src/system_views/updates.rs:683` | Only in a test. The row names `crates/wros-sys/src/system_views.rs`, where it no longer is |

**Rows that are wrong now**, found while looking:

- `os/config/wifi-firmware.json`: marked as used by `nixos/modules/hardware.nix`, which doesn't name it.
- `/usr/libexec/wros-media-key`: marked as the Python program. Since rc30 it's the Rust one.
- `.github/workflows/release-updates.yml`: names `release-nixos-updates.yml`, which doesn't exist.
- `os/VERSION`, `os/tests/installer_safety_vm.py`, `wros-boot-splash.service@sysinit.target` and `wros-boot-ok.service@system-update.target`: the text given as proof is no longer in the file named.
- 14 places in the path rows: the code moved to other files.
- 22 files in `os/` outside `os/licenses` have no row at all, under their own path or their old place on Debian. They were added later, like `os/scripts/wros-ytm` and `os/tests/test_nixos_update.py`.

## 7. A proposed order

Each step is its own pull request, after RC37. Don't mix deleting with moving.

1. **Correct the record.** Decide what `PARITY.json` is for (question 1). No risk.
2. **Delete what nothing uses.** From section 5: the five sysctl, udev, group and profile files, the three `.policy` files, `packages.txt`, the eight systemd units, and the two boot probe files if the owner agrees. Remove their lines from `packaging/manifest.json` and the comments that name them. Low risk.
3. **Delete the Debian virtual machine scripts** with everything only they use: the probes, `hold-drm-master.c`, `greetd.toml`, `installer.preseed`, `native-crypto-passphrase`, the display and lock `.policy` files, the two display revert units, `tools/media_constants.py`, and the five helper files with their five tests. In the same change, edit the links in `docs/NATIVE_INSTALLER.md` and `docs/GRAPHICAL_TRIAL.md`, the text in `docs/TESTING.md`, `WARM_SCREEN.md` and `NATIVE_GREETER.md`, and `tools/nix-gates.sh:16`. **Keep `rc_vm_forms.py`** or first move `inside_box` out of it.
4. **Delete the five Debian update tests** together with their list in `tools/nix-python-suite.py`.
5. **Move the checks to what the laptop really gets.** For the files that only a test keeps alive, first write the same check against the NixOS version, then delete the old file: the two start screen files in `os/initramfs`, `wros-boot-splash.service`, `wros-display.service`, both `wros-boot-rebuild` units, `greetd.service`, `greetd-start-screen.conf`, `wros-suspend.conf`, the boot settings `.policy`, and the three key service files. After this, `packaging/manifest.json` can go, but **not `packaging/copyright`**, which ships.
6. **Remove the old key handler**: `wros-media-key`, `wros-keys-triggers.conf`, their lines in `nixos/pkgs/helpers.nix`, and the parts of `test_media_key.py` that test them. Compare with the tests in `crates/wros-media-key` first.
7. **Take the Debian parts out of the update engine.** Move what the NixOS engine uses into `nixos/`, and leave the dpkg and APT parts behind. This is the riskiest step, so give it its own pull request with `thin-update`, `update-goback`, `update-apply-fails` and `firmware-set` run on it.
8. **Move what is left**, one folder at a time, if it's still worth it (question 2). Suggested order: `os/tests`, `os/licenses`, `os/config`, `os/scripts`, and `os/helpers` and `os/VERSION` last.

## 8. What could break

- **Updates.** The engine is found by three fixed paths (`nixos/scripts/wros-update-engine.py:43`), and `tools/build-nixos-update-bundle.py` loads it the same way. A missing trust file in `os/config/update-trust` makes the laptop refuse every update, and `tools/publish-nixos-updates.py:30` reads the same two files when a release is published.
- **Starting the laptop.** `wros-console-reset.c` and the keyboard maps are part of the start-up image. Moving them changes the image, so the next update has to carry all of it again.
- **The lock screen.** `wros-lock` compares `/etc/pam.d/vlock` with its own copy of the text. `vlock.pam` and that copy must stay the same.
- **Exact replacements.** `nixos/pkgs/helpers.nix` replaces words in the scripts and stops the build when one isn't found. That is a safe way to fail, but every change to a script can set it off.
- **Paths in Rust.** `src/backup_service.rs`, `src/sync_service.rs`, `tests/driven.rs`, `tests/colour_process.rs` and `tests/support/gamma.rs` name files in `os/`.
- **Paths in Python.** Most tests find their subject from their own place (`parents[1]` or `parents[2]`), so moving a test into a deeper folder breaks it.
- **Tests that vanish without a word.** The runner takes `test_*.py` directly in `os/tests`. A test moved elsewhere would no longer run and nothing would say so. Compare the number of tests before and after.
- **Links.** `check-wros.py` fails on a broken link in `docs/`. Eleven links point into `os/`.
- **The old engines for the update test.** `os/tests/rc32-update-engines.tar.gz` holds the paths of rc32. Don't rename anything inside it.

## Questions for the owner

1. **What should happen to `PARITY.json`?** (a) Move it to `docs/archive` as history, (b) correct it, (c) correct it and add a check. I'd pick (a), because no program uses it and a wrong map is worse than none.
2. **Is the move itself still wanted after the deleting?** (a) Yes, merge `os/` into `nixos/`, (b) keep `os/` as "files that both the tests and the build use", (c) move only `os/tests` to `tests/python`. I'd pick (b) for now. The deleting removes the confusion, and the move brings the risk.
3. **Do you still want to be able to test a Debian system?** (a) No, delete all of it, (b) keep it on a tag. I'd pick (a), because the Git history and the old release tags keep it anyway.

## What I'm not sure of

- `guest-boot-probe.py` and `wros-boot-probe.service`: I think the removed image builder used them, and nothing does now. I couldn't look at that builder.
- Whether anyone runs the scripts of section 4 or the "by hand" tools from a private machine. The repository can't show that.
- Whether `/etc/default/keyboard` exists on NixOS. The app's input reader tries to open it.
- Nothing was built or run for this report. The proof for each deletion is a build of `python-suite`, `app-suite`, the gates and `nixosConfigurations.wros`, with the same store path for the laptop's system before and after wherever a step should change nothing on the laptop. That comparison is the best check for steps 2 to 5.
- Pull request 301 and the RC37 branches aren't in this report. Look again when RC37 is on `development`.
