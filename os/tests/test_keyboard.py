#!/usr/bin/env python3
"""No root, loadkeys, systemd or real hardware operations in these tests."""
import importlib.machinery
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

module = importlib.machinery.SourceFileLoader(
    "wros_keyboard", str(Path(__file__).parents[1] / "scripts/wros-keyboard")
).load_module()


class KeyboardSafety(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.maps = self.root / "maps"
        self.maps.mkdir()
        for layout in module.LAYOUTS:
            (self.maps / (layout + ".map")).write_text("test keymap fixture")
        self.commands = []
        self.now = 100.0
        module.TRUSTED_UID = __import__('os').geteuid()
        self.manager = module.KeyboardManager(self.root / "etc/keyboard.json",
                                              self.root / "run/preview.json", self.maps,
                                              self.commands.append, lambda: self.now,
                                              self.root / "etc/installer-keyboard-pending",
                                              self.root / "etc/debian-keyboard")

    def tearDown(self):
        self.temp.cleanup()

    def preview(self, layout="colemak-dh-ansi"):
        return self.manager.command("preview", layout)["token"]

    def last_loaded_map(self):
        return [args[-1] for args in self.commands if args[0] == '/usr/bin/loadkeys'][-1]

    def test_timer_is_armed_before_console_changes(self):
        self.preview()
        self.assertEqual(self.commands[0], ["/usr/bin/systemctl", "restart", "wros-keyboard-revert.timer"])
        self.assertEqual(self.commands[1][0], "/usr/bin/loadkeys")
        self.assertEqual(self.commands[1][-1], str(self.maps / "colemak-dh-ansi.map"))

    def test_no_confirmation_reverts_without_client(self):
        self.preview()
        self.now = 116.0
        self.manager.command("rollback")
        self.assertEqual(self.last_loaded_map(), str(self.maps / "qwerty.map"))
        self.assertFalse(self.manager.pending.exists())

    def test_cancel_after_independent_timeout_is_idempotent(self):
        token = self.preview()
        self.now = 116.0
        self.manager.command("rollback")
        before = list(self.commands)
        result = self.manager.command("cancel", token)
        self.assertEqual(result["status"], "no-preview")
        self.assertEqual(result["layout"], "qwerty")
        self.assertEqual(self.commands, before)

    def test_expired_confirmation_reverts_and_fails(self):
        token = self.preview()
        self.now = 116.0
        with self.assertRaisesRegex(ValueError, "expired"):
            self.manager.command("confirm", token)
        self.assertEqual(self.last_loaded_map(), str(self.maps / "qwerty.map"))
        self.assertEqual(self.manager.saved()["layout"], "qwerty")

    def test_confirm_warns_when_boot_copy_stays_old(self):
        import errno
        from unittest.mock import patch
        boot = self.root / "boot/wros-boot"
        self.manager.boot_sync = boot
        target = boot / "keyboard.json"
        module.atomic_json(target, module.INITIAL)
        replace = module.os.replace

        def no_room(src, dst, **kwargs):
            if dst == target:
                raise OSError(errno.ENOSPC, "full")
            replace(src, dst, **kwargs)

        with patch.object(Path, "is_mount", return_value=True):
            token = self.preview("colemak")
            with patch.object(module.os, "replace", no_room):
                reply = self.manager.command("confirm", token)
            self.assertEqual(reply["status"], "committed")
            self.assertTrue(reply.get("boot_sync_warning"))
            self.assertEqual(self.manager.saved()["generation"], token)
            self.assertFalse(self.manager.pending.exists())
            self.assertEqual(json.loads(target.read_text())["layout"], "qwerty")
            self.assertTrue(self.manager.sync_boot(self.manager.saved()))
            self.assertEqual(json.loads(target.read_text()), self.manager.saved())

    def test_a_confirmation_that_fails_leaves_the_saved_layout(self):
        from unittest.mock import patch
        token = self.preview("colemak")
        with patch.object(module.os, "chmod", side_effect=PermissionError()):
            with self.assertRaises(OSError):
                self.manager.command("confirm", token)
        self.assertEqual(self.manager.saved()["layout"], "qwerty")

    def test_boot_sync_verifies_the_file_on_the_mounted_volume(self):
        from unittest.mock import patch
        self.assertTrue(self.manager.sync_boot(module.INITIAL))
        boot = self.root / "boot/wros-boot"
        self.manager.boot_sync = boot
        self.assertFalse(self.manager.sync_boot(module.INITIAL))
        self.assertFalse(boot.exists())
        with patch.object(Path, "is_mount", return_value=True):
            with patch.object(module, "atomic_json", side_effect=PermissionError()):
                self.assertFalse(self.manager.sync_boot(module.INITIAL))
            with patch.object(module.os, "chmod", side_effect=PermissionError()):
                self.assertTrue(self.manager.sync_boot(module.INITIAL))
            # Right when read back isn't enough if it may not be on the disk.
            fsync = module.os.fsync

            def folder_fails(fd):
                if module.stat.S_ISDIR(module.os.fstat(fd).st_mode):
                    raise OSError(5, "Input/output error")
                fsync(fd)

            with patch.object(module.os, "fsync", folder_fails):
                self.assertFalse(self.manager.sync_boot(module.INITIAL))
            target = boot / "keyboard.json"
            target.unlink()
            target.symlink_to(self.manager.config)
            self.assertFalse(self.manager.sync_boot(module.INITIAL))
            self.assertTrue(target.is_symlink())

    def test_confirmation_is_durable_and_token_is_not_reusable(self):
        token = self.preview()
        self.manager.command("confirm", token)
        self.assertEqual(self.manager.saved()["layout"], "colemak-dh-ansi")
        with self.assertRaises(ValueError):
            self.manager.command("confirm", token)
        self.manager.command("boot")
        self.assertEqual(self.commands[-1][-1], str(self.maps / "colemak-dh-ansi.map"))

    def test_boot_publishes_saved_sway_layout_even_if_the_console_cannot_load_it(self):
        module.atomic_json(self.manager.config, {"version": 1, "layout": "colemak", "generation": "installed"})

        def failing_console(args):
            raise OSError("console unavailable")

        self.manager.run = failing_console
        with self.assertRaisesRegex(OSError, "console unavailable"):
            self.manager.command("boot")
        self.assertIn('xkb_variant "colemak"', self.manager.sway_config.read_text())

    def test_cancel_restores_previously_committed_layout(self):
        self.manager.command("confirm", self.preview("colemak"))
        token = self.preview("colemak-dh-iso")
        self.manager.command("cancel", token)
        self.assertEqual(self.last_loaded_map(), str(self.maps / "colemak.map"))
        self.assertEqual(self.commands[-1], ["/usr/bin/systemctl", "stop", "wros-keyboard-revert.timer"])

    def test_stale_timer_cannot_revert_a_new_preview(self):
        first = self.preview('colemak')
        self.now = 102.0
        self.manager.command('cancel', first)
        second = self.preview('colemak-dh-iso')
        self.now = 115.0  # The first timer's deadline; the new one expires at 117.
        before = list(self.commands)
        self.assertEqual(self.manager.command('rollback')['status'], 'not-expired')
        self.assertEqual(self.commands, before)
        self.assertEqual(json.loads(self.manager.pending.read_text())['token'], second)
        self.now = 117.0
        self.manager.command('rollback')
        self.assertEqual(self.last_loaded_map(), str(self.maps / 'qwerty.map'))
        self.assertFalse(self.manager.pending.exists())

    def test_cancel_before_deadline_reverts_even_when_timer_stop_fails(self):
        token = self.preview()
        def failing_stop(args):
            self.commands.append(args)
            if args[:2] == ['/usr/bin/systemctl', 'stop']:
                raise RuntimeError('timer already dispatched')
        self.manager.run = failing_stop
        self.manager.command('cancel', token)
        self.assertEqual(self.last_loaded_map(), str(self.maps / 'qwerty.map'))
        self.assertFalse(self.manager.pending.exists())

    def test_client_cannot_confirm_someone_elses_token(self):
        self.preview()
        with self.assertRaises(ValueError):
            self.manager.command("confirm", "0" * 32)
        self.assertTrue(self.manager.pending.exists())
        self.assertEqual(self.manager.saved()["layout"], "qwerty")

    def test_concurrent_previews_are_rejected(self):
        self.preview()
        before = list(self.commands)
        with self.assertRaises(ValueError):
            self.preview("colemak")
        self.assertEqual(self.commands, before)

    def test_arbitrary_paths_and_shell_text_are_rejected_before_changes(self):
        for layout in ("../../etc/shadow", "colemak;reboot", "--help", ""):
            with self.assertRaises(ValueError):
                self.preview(layout)
        self.assertEqual(self.commands, [])

    def test_timer_failure_never_leaves_a_new_layout_loaded(self):
        def failing(args):
            self.commands.append(args)
            if args[0] == "/usr/bin/systemctl":
                raise RuntimeError("systemd unavailable")
        self.manager.run = failing
        with self.assertRaises(RuntimeError):
            self.preview()
        self.assertEqual(self.last_loaded_map(), str(self.maps / "qwerty.map"))
        self.assertFalse(self.manager.pending.exists())

    def test_missing_and_symlinked_maps_are_refused(self):
        path = self.maps / "colemak.map"
        path.unlink()
        with self.assertRaises(ValueError):
            self.manager.load("colemak")
        path.symlink_to(self.maps / "qwerty.map")
        with self.assertRaises(ValueError):
            self.manager.load("colemak")

    def test_committed_before_crash_cannot_be_rolled_back(self):
        token = self.preview()
        # Simulate a crash after durable config rename but before clearing pending.
        module.atomic_json(self.manager.config, {"layout": "colemak-dh-ansi", "generation": token, "version": 1})
        before = list(self.commands)
        self.manager.command("rollback")
        self.assertEqual(self.commands[:-1], before)
        self.assertEqual(self.commands[-1], ["/usr/bin/systemctl", "stop", "wros-keyboard-revert.timer"])
        self.assertFalse(self.manager.pending.exists())

    def test_corrupt_config_is_preserved_and_no_keyboard_is_changed(self):
        self.manager.config.parent.mkdir()
        self.manager.config.write_text('{"layout":"../../bad"}')
        with self.assertRaises(ValueError):
            self.preview()
        self.assertEqual(self.commands, [])
        self.assertEqual(json.loads(self.manager.config.read_text())["layout"], "../../bad")

    def installer(self, layout='us', variant='colemak'):
        module.atomic_json(self.manager.config, module.INITIAL)
        self.manager.installer_pending.touch()
        self.manager.system_keyboard.write_text(f'XKBLAYOUT="{layout}"\nXKBVARIANT="{variant}"\n')

    def test_installer_choice_is_adopted_before_login_and_survives_reboot(self):
        for variant, expected in (('', 'qwerty'), ('colemak', 'colemak'),
                                  ('colemak_dh', 'colemak-dh-ansi'), ('colemak_dh_iso', 'colemak-dh-iso')):
            with self.subTest(variant=variant):
                self.installer(variant=variant)
                self.manager.command('boot')
                self.assertEqual(self.manager.saved()['layout'], expected)
                self.assertEqual(self.commands[-1][-1], str(self.maps / (expected + '.map')))
                self.assertFalse(self.manager.installer_pending.exists())
                self.manager.system_keyboard.write_text('XKBLAYOUT="de"\nXKBVARIANT=""\n')
                self.manager.command('boot')
                self.assertEqual(self.manager.saved()['layout'], expected)

    def test_installer_preview_cancellation_restores_the_selected_layout(self):
        self.installer(variant='colemak_dh_iso')
        token = self.preview('qwerty')
        self.manager.command('cancel', token)
        self.assertEqual(self.last_loaded_map(), str(self.maps / 'colemak-dh-iso.map'))

    def test_installer_options_and_non_pc105_models_are_preserved(self):
        for setting in ('XKBOPTIONS="ctrl:nocaps"', 'XKBMODEL="pc104"',
                        'XKBOPTIONS="$(touch should-not-exist)"',
                        'XKBMODEL="pc105"\nXKBMODEL="pc105"', 'XKBOPTIONS=""; reboot'):
            with self.subTest(setting=setting):
                self.installer()
                with self.manager.system_keyboard.open('a') as stream:
                    stream.write(setting + '\n')
                self.commands.clear()
                before = self.manager.config.read_bytes()
                self.assertEqual(self.manager.command('boot')['status'], 'preserved-system-layout')
                with self.assertRaises(module.PreservedSystemLayout):
                    self.preview()
                self.assertEqual(self.commands, [])
                self.assertEqual(self.manager.config.read_bytes(), before)
                self.assertTrue(self.manager.installer_pending.exists())
        self.assertFalse(Path('should-not-exist').exists())

    def test_standard_debian_model_and_empty_options_can_be_adopted(self):
        self.installer()
        with self.manager.system_keyboard.open('a') as stream:
            stream.write('XKBMODEL="pc105"\nXKBOPTIONS=""\n')
        self.manager.command('boot')
        self.assertEqual(self.manager.saved()['layout'], 'colemak')

    def test_missing_initial_config_still_adopts_the_installer_choice(self):
        self.installer()
        self.manager.config.unlink()
        self.manager.command('boot')
        self.assertEqual(self.manager.saved()['layout'], 'colemak')

    def test_committed_layout_wins_over_installer_marker_even_after_crash(self):
        self.installer()
        committed = {'version': 1, 'layout': 'colemak-dh-ansi', 'generation': 'durable-token'}
        module.atomic_json(self.manager.config, committed)
        self.manager.command('boot')
        self.assertEqual(self.manager.saved(), committed)
        self.assertEqual(self.commands[-1][-1], str(self.maps / 'colemak-dh-ansi.map'))
        self.assertFalse(self.manager.installer_pending.exists())

    def test_other_debian_layouts_are_preserved_and_unsafe_preview_is_refused(self):
        for layout, variant in (('de', ''), ('us', 'dvorak'), ('us,de', ',')):
            with self.subTest(layout=layout, variant=variant):
                self.installer(layout, variant)
                before = self.manager.config.read_bytes()
                self.commands.clear()
                self.assertEqual(self.manager.command('boot')['status'], 'preserved-system-layout')
                with self.assertRaisesRegex(ValueError, 'selected keyboard is preserved'):
                    self.preview()
                self.assertEqual(self.commands, [])
                self.assertEqual(self.manager.config.read_bytes(), before)
                self.assertTrue(self.manager.installer_pending.exists())

    def test_debian_keyboard_file_is_data_not_shell(self):
        self.installer()
        for content in ('XKBLAYOUT="us"\nXKBVARIANT="$(touch should-not-exist)"\n',
                        'XKBLAYOUT=us\nXKBVARIANT=colemak\nXKBVARIANT=dvorak\n',
                        'XKBLAYOUT="us"\nXKBVARIANT="colemak"; reboot\n',
                        'XKBLAYOUT="us"\n'):
            with self.subTest(content=content):
                self.manager.system_keyboard.write_text(content)
                self.commands.clear()
                self.assertEqual(self.manager.command('boot')['status'], 'preserved-system-layout')
                self.assertEqual(self.commands, [])
        self.assertFalse(Path('should-not-exist').exists())

    def test_symlinked_keyboard_file_or_marker_cannot_override_console(self):
        self.installer()
        source = self.root / 'other-keyboard'
        self.manager.system_keyboard.rename(source)
        self.manager.system_keyboard.symlink_to(source)
        self.assertEqual(self.manager.command('boot')['status'], 'preserved-system-layout')
        self.assertEqual(self.commands, [])
        self.manager.installer_pending.unlink()
        self.manager.installer_pending.symlink_to(source)
        with self.assertRaisesRegex(ValueError, 'unsafe installer keyboard marker'):
            self.manager.command('boot')
        self.assertEqual(self.commands, [])

    def test_sway_keyboard_config_tracks_boot_preview_confirm_cancel_and_rollback(self):
        self.manager.command("boot")
        sway_conf = self.manager.sway_config
        self.assertTrue(sway_conf.is_file())
        self.assertIn('xkb_layout us', sway_conf.read_text())
        self.assertIn('xkb_variant ""', sway_conf.read_text())

        token = self.preview("colemak-dh-ansi")
        self.assertIn('xkb_variant "colemak_dh"', sway_conf.read_text())

        self.manager.command("cancel", token)
        self.assertIn('xkb_variant ""', sway_conf.read_text())

        token2 = self.preview("colemak")
        self.assertIn('xkb_variant "colemak"', sway_conf.read_text())
        self.manager.command("confirm", token2)
        self.assertIn('xkb_variant "colemak"', sway_conf.read_text())

        token3 = self.preview("colemak-dh-iso")
        self.assertIn('xkb_variant "colemak_dh_iso"', sway_conf.read_text())
        self.now += 20
        self.manager.command("rollback")
        self.assertIn('xkb_variant "colemak"', sway_conf.read_text())

    def test_symlinked_sway_keyboard_config_is_refused(self):
        outside = self.root / "outside.conf"
        outside.write_text("original")
        self.manager.sway_config.parent.mkdir(parents=True, exist_ok=True)
        self.manager.sway_config.symlink_to(outside)
        with self.assertRaisesRegex(ValueError, "symlinked sway keyboard config"):
            self.manager.write_sway_config("colemak")
        self.assertEqual(outside.read_text(), "original")

    def test_sway_publish_failure_never_breaks_boot_preview_confirm_or_rollback(self):
        import io
        from unittest import mock

        outside = self.root / "outside.conf"
        outside.write_text("untouched")
        self.manager.sway_config.parent.mkdir(parents=True, exist_ok=True)
        self.manager.sway_config.symlink_to(outside)

        stderr = io.StringIO()
        with mock.patch("sys.stderr", stderr):
            # Boot still loads console keymap and succeeds.
            self.assertEqual(self.manager.command("boot")["status"], "applied")
            self.assertEqual(self.last_loaded_map(), str(self.maps / "qwerty.map"))

            # Preview and confirm still succeed and commit durably.
            token = self.preview("colemak")
            self.assertEqual(self.last_loaded_map(), str(self.maps / "colemak.map"))
            self.manager.command("confirm", token)
            self.assertEqual(self.manager.saved()["layout"], "colemak")

            # Timer rollback still reverts the console keymap and clears pending.
            self.preview("colemak-dh-ansi")
            self.now += 20
            res = self.manager.command("rollback")
            self.assertEqual(res["layout"], "colemak")
            self.assertEqual(self.last_loaded_map(), str(self.maps / "colemak.map"))
            self.assertFalse(self.manager.pending.exists())

        self.assertEqual(outside.read_text(), "untouched")
        self.assertIn("could not publish sway keyboard config", stderr.getvalue())


@unittest.skipUnless(shutil.which("ckbcomp") and shutil.which("loadkeys"), "needs console-setup and kbd")
class GeneratedKeymaps(unittest.TestCase):
    """The console sends a bare arrow whatever modifier is held, so the app never saw Shift."""

    def test_shift_and_control_arrows_reach_the_app_as_xterm_sequences(self):
        letters = {103: "A", 108: "B", 106: "C", 105: "D", 102: "H", 107: "F"}
        numbers = {104: "5", 109: "6"}  # Page Up, Page Down
        with tempfile.TemporaryDirectory() as out:
            subprocess.run(["sh", str(Path(__file__).parents[1] / "scripts/generate-keymaps.sh"), out],
                           check=True)
            for layout in module.LAYOUTS:
                text = (Path(out) / (layout + ".map")).read_text()
                strings = dict(re.findall(r'^string (F\d+) = "(.*)"$', text, re.M))
                for prefix, modifier in (("shift", 2), ("control", 5), ("shift control", 6)):
                    # The keymap spells ESC as the four characters \033.
                    wanted = {**{code: f"\\033[1;{modifier}{final}" for code, final in letters.items()},
                              **{code: f"\\033[{number};{modifier}~" for code, number in numbers.items()}}
                    for code, sequence in wanted.items():
                        slot = re.search(rf"^{prefix} keycode {code} = (F\d+)$", text, re.M)
                        self.assertIsNotNone(slot, (layout, prefix, code))
                        self.assertEqual(strings.get(slot.group(1)), sequence, (layout, prefix, code))
                # Alt+Left and Alt+Right still switch consoles.
                self.assertNotIn("alt keycode 105", text)
                self.assertIn("Decr_Console", re.search(r"^keycode 105 = .*$", text, re.M).group(0))


if __name__ == "__main__":
    unittest.main()
