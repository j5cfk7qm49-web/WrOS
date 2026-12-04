"""Start-screen choices use fixed files; rebuilding never blocks the writer."""
import importlib.machinery
import importlib.util
import os
from pathlib import Path
import stat
import subprocess
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]


def helper():
    loader = importlib.machinery.SourceFileLoader('boot_settings', str(ROOT / 'os/scripts/wros-boot-settings'))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


class BootSettings(unittest.TestCase):
    def setUp(self):
        self.module = helper()
        self.tmp = tempfile.TemporaryDirectory(prefix='wros-boot-settings-')
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.calls = []
        self.build_result = 0
        self.during_build = lambda: None

        def run(argv, **kwargs):
            self.calls.append(argv)
            if argv[0] == '/usr/sbin/update-initramfs':
                self.during_build()
                return subprocess.CompletedProcess(argv, self.build_result)
            return subprocess.CompletedProcess(argv, 0)

        self.settings = self.module.Settings(self.root / 'etc', self.root / 'state', run)

    def test_the_default_is_graphical_and_a_theme_preserves_the_choice(self):
        self.assertEqual(self.settings.status(), {'enabled': True, 'pending': False, 'failed': False})
        theme = 'name = "Nord"\n'
        status = self.settings.change('theme', theme)
        self.assertEqual((self.root / 'etc/boot-theme.toml').read_text(), theme)
        self.assertEqual((self.root / 'etc/boot-theme.toml').stat().st_mode & 0o777, 0o644)
        self.assertTrue(status['enabled'])
        self.assertTrue(status['pending'])
        self.assertFalse((self.root / 'etc/boot-screen').exists())
        self.assertEqual(self.calls, [['/usr/bin/systemctl', 'start', '--no-block', 'wros-boot-rebuild.path']])

    def test_a_theme_may_carry_the_start_up_tiles_but_only_as_colours(self):
        # #178: the app adds the W r O S mark's four colours to the boot theme.
        theme = ('name = "Nord"\naccent = "#88c0d0"\ntile_w = "#4a76f8"\ntile_r = "#4af863"\n'
                 'tile_o = "#f8ba4a"\ntile_s = "#f84a84"\n')
        self.settings.change('theme', theme)
        self.assertEqual((self.root / 'etc/boot-theme.toml').read_text(), theme)
        for bad in ('name = "Nord"\ntile_w = "blue"\n', 'name = "Nord"\ntile_x = "#123456"\n'):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.settings.change('theme', bad)
        self.assertEqual((self.root / 'etc/boot-theme.toml').read_text(), theme)

    def test_the_choice_and_theme_reach_the_existing_boot_image_hook(self):
        theme = 'name = "Custom"\naccent = "#123456"\nborder = "#654321"\n'
        self.assertTrue(self.settings.change('screen', 'ratatui', theme)['enabled'])
        self.assertEqual((self.root / 'etc/boot-screen').read_text(), 'ratatui\n')
        self.settings.rebuild()
        self.assertEqual(self.calls[-1], ['/usr/sbin/update-initramfs', '-u', '-k', 'all'])
        self.assertEqual(self.settings.status(), {'enabled': True, 'pending': False, 'failed': False})
        self.assertFalse(self.settings.change('screen', 'text', theme)['enabled'])
        self.assertEqual((self.root / 'etc/boot-screen').read_text(), 'text\n')
        self.settings.change('theme', theme)
        self.assertFalse(self.settings.status()['enabled'])

    def test_changes_during_a_rebuild_remain_queued_for_the_next_build(self):
        self.settings.change('theme', 'name = "Nord"\n')
        self.during_build = lambda: self.settings.change('theme', 'name = "Dracula"\n')
        self.settings.rebuild()
        self.assertTrue(self.settings.status()['pending'])
        self.during_build = lambda: None
        self.settings.rebuild()
        self.assertFalse(self.settings.status()['pending'])
        self.assertEqual((self.root / 'etc/boot-theme.toml').read_text(), 'name = "Dracula"\n')

    def test_a_failed_rebuild_is_reported_and_can_be_retried(self):
        self.settings.change('screen', 'ratatui', 'name = "Nord"\n')
        self.build_result = 1
        with self.assertRaises(RuntimeError):
            self.settings.rebuild()
        self.assertEqual(self.settings.status(), {'enabled': True, 'pending': False, 'failed': True})
        self.settings.change('screen', 'ratatui', 'name = "Nord"\n')
        self.assertTrue(self.settings.status()['pending'])
        self.build_result = 0
        self.settings.rebuild()
        self.assertFalse(self.settings.status()['failed'])

    def test_an_interrupted_rebuild_is_resumed_from_its_marker(self):
        self.settings.change('theme', 'name = "Nord"\n')
        (self.root / 'state/pending').rename(self.root / 'state/building')
        self.settings.rebuild()
        self.assertFalse(self.settings.status()['pending'])
        self.assertEqual(self.calls[-1], ['/usr/sbin/update-initramfs', '-u', '-k', 'all'])

    def test_invalid_data_and_links_cannot_change_any_files_or_run_a_command(self):
        self.settings.change('theme', 'name = "Nord"\n')
        original = (self.root / 'etc/boot-theme.toml').read_bytes()
        self.calls.clear()
        for value in ('name = "Nord"\npath = "/etc/shadow"', 'name = "Custom"\naccent = "oops"',
                      'name = "a\\nb"', 'name = "Nord"\nname = "Dracula"', 'a' * 4097):
            with self.subTest(value=value[:80]), self.assertRaises(ValueError):
                self.settings.change('theme', value)
        with self.assertRaises(ValueError):
            self.settings.change('screen', '../../oops', 'name = "Nord"\n')
        self.assertEqual((self.root / 'etc/boot-theme.toml').read_bytes(), original)
        self.assertEqual(self.calls, [])
        victim = self.root / 'untouched'
        victim.write_text('unchanged')
        (self.root / 'etc/boot-theme.toml').unlink()
        (self.root / 'etc/boot-theme.toml').symlink_to(victim)
        with self.assertRaises(ValueError):
            self.settings.change('theme', 'name = "Dracula"\n')
        self.assertEqual(victim.read_text(), 'unchanged')
        self.assertEqual(self.calls, [])

    def test_polkit_and_background_units_ship_without_enabling_the_start_screen(self):
        import json
        from xml.etree import ElementTree
        policy = ElementTree.parse(ROOT / 'os/config/org.wros.boot-settings.policy')
        action = policy.find('action')
        self.assertEqual(action.attrib['id'], 'org.wros.boot-settings')
        self.assertEqual(action.find('annotate').text, '/usr/libexec/wros-boot-settings')
        self.assertTrue(all(item.text == 'no' for item in action.find('defaults')))
        rule = (ROOT / 'os/config/50-wros-boot-settings.rules').read_text()
        for term in ('subject.local', 'subject.active', 'subject.isInGroup("wros")',
                     'subject.isInGroup("writingdeck")'):
            self.assertIn(term, rule)
        service = (ROOT / 'os/systemd/wros-boot-rebuild.service').read_text()
        path = (ROOT / 'os/systemd/wros-boot-rebuild.path').read_text()
        self.assertIn('ExecStart=/usr/libexec/wros-boot-settings rebuild', service)
        self.assertIn('PathExists=/var/lib/wros/boot-screen/pending', path)
        self.assertNotIn('Conflicts=greetd', service + path)
        manifest = json.loads((ROOT / 'packaging/manifest.json').read_text())
        files = {entry.get('dest') for entry in manifest['files']}
        for dest in ('usr/libexec/wros-boot-settings', 'etc/systemd/system/wros-boot-rebuild.service',
                     'etc/systemd/system/wros-boot-rebuild.path'):
            self.assertIn(dest, files)
        self.assertNotIn('etc/wros/boot-screen', files)

    def test_pkexec_cannot_rebuild_or_change_settings_without_both_groups(self):
        with mock.patch.object(self.module.os, 'geteuid', return_value=0), mock.patch.dict(
                self.module.os.environ, {'PKEXEC_UID': '1000'}), mock.patch.object(
                self.module, 'Settings', return_value=self.settings), mock.patch.object(
                self.module.pwd, 'getpwuid', return_value=mock.Mock(pw_name='writer', pw_gid=1000)), mock.patch.object(
                self.module.grp, 'getgrnam', side_effect=lambda name: mock.Mock(gr_gid={'wros': 998, 'writingdeck': 999}[name])
        ), mock.patch.object(self.module.os, 'getgrouplist', return_value=[1000, 998]) as groups:
            with self.assertRaisesRegex(ValueError, 'needs authorization'):
                self.module.main(['theme', 'name = "Nord"'])
            groups.return_value.append(999)
            with self.assertRaisesRegex(ValueError, 'needs authorization'):
                self.module.main(['rebuild'])
            self.assertEqual(self.calls, [])



def load_appender():
    loader = importlib.machinery.SourceFileLoader('wros_initrd_append', str(ROOT / 'nixos/scripts/wros-initrd-append'))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


def load_boot_ok():
    loader = importlib.machinery.SourceFileLoader('wros_boot_ok', str(ROOT / 'nixos/scripts/wros-boot-ok'))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    module.TRUSTED_UID = os.geteuid()
    return module


def parse_concatenated_newc(data):
    """Parse one or more concatenated 4-byte-aligned newc cpio archives."""
    archives = []
    offset = 0
    while offset < len(data):
        entries = {}
        while True:
            if data[offset:offset + 6] != b'070701':
                raise ValueError(f'bad newc magic at {offset}')
            mode = int(data[offset + 14:offset + 22], 16)
            size = int(data[offset + 54:offset + 62], 16)
            namesize = int(data[offset + 94:offset + 102], 16)
            name = data[offset + 110:offset + 109 + namesize].decode('ascii')
            offset = (offset + 110 + namesize + 3) & ~3
            payload = data[offset:offset + size]
            offset = (offset + size + 3) & ~3
            if name == 'TRAILER!!!':
                archives.append(entries)
                break
            entries[name] = (mode, payload)
        while offset < len(data) and data[offset:offset + 1] == b'\x00':
            offset += 1
    return archives


def make_fake_fw_archive(payload=b'fake-early-firmware-bytes'):
    def header(name, mode, size, ino):
        name_b = name.encode('ascii') + b'\x00'
        fields = (ino, mode, 0, 0, 2 if (mode & 0o170000) == 0o040000 else 1, 0, size,
                  0, 0, 0, 0, len(name_b), 0)
        head = b'070701' + ''.join(f'{f:08x}' for f in fields).encode('ascii') + name_b
        head += b'\x00' * (-len(head) % 4)
        return head
    out = bytearray()
    out += header('wros-firmware', 0o040755, 0, 1)
    out += header('wros-firmware/test.bin', 0o100644, len(payload), 2)
    out += payload + b'\x00' * (-len(payload) % 4)
    out += header('TRAILER!!!', 0, 0, 3)
    return bytes(out)


class InitrdAppenderTests(unittest.TestCase):
    def setUp(self):
        self.app = load_appender()
        self.app.TRUSTED_UID = __import__('os').geteuid()
        self.tmp = tempfile.TemporaryDirectory(prefix='wros-initrd-append-')
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.system = self.root / 'nix/store' / ('a' * 32 + '-nixos-system-wros-test')
        self.system.mkdir(parents=True)
        self.boot_kernels = self.root / 'boot/kernels'
        self.boot_kernels.mkdir(parents=True)
        self.receipts = self.root / 'var/lib/wros/initrd-receipts'
        self.theme_file = self.root / 'etc/wros/boot-theme.toml'
        self.theme_file.parent.mkdir(parents=True)
        self.locks = self.root / 'var/lib/wros'

    def test_appender_packs_two_complete_disjoint_archives(self):
        self.theme_file.write_text('name = "Candlelight"\naccent = "#d4a373"\ntext = "#f4efe6"\n', encoding='utf-8')
        fw_bytes = make_fake_fw_archive(b'gpu-firmware-v1')
        out = self.boot_kernels / (self.system.name + '-secrets')

        def fake_fw(argv, **kwargs):
            Path(argv[-1]).write_bytes(fw_bytes)
            return subprocess.CompletedProcess(argv, 0, '{}', '')

        self.app.build_archive(
            self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
            run=fake_fw, store_dir=self.root / 'nix/store',
        )
        archives = parse_concatenated_newc(out.read_bytes())
        self.assertEqual(len(archives), 2)
        self.assertEqual(set(archives[0].keys()), {'wros-firmware', 'wros-firmware/test.bin'})
        self.assertEqual(archives[0]['wros-firmware/test.bin'][1], b'gpu-firmware-v1')
        self.assertEqual(set(archives[1].keys()), {'wros-plymouth', 'wros-plymouth/palette.v1'})
        palette = archives[1]['wros-plymouth/palette.v1'][1].decode('ascii')
        self.assertIn('accent=#d4a373', palette)
        self.assertIn('text=#f4efe6', palette)
        self.assertTrue(set(archives[0].keys()).isdisjoint(set(archives[1].keys())))
        self.assertTrue((self.receipts / f'{self.system.name}.json').is_file())

    def test_tile_colours_ride_in_their_own_file_and_only_all_four(self):
        # #178: the app writes the W r O S mark's four colours; older generations' plans read only
        # palette.v1, so the tiles go in tiles.v1 beside it.
        fw_bytes = make_fake_fw_archive(b'gpu-firmware-tiles')
        out = self.boot_kernels / (self.system.name + '-secrets')

        def fake_fw(argv, **kwargs):
            Path(argv[-1]).write_bytes(fw_bytes)
            return subprocess.CompletedProcess(argv, 0, '{}', '')

        tiles = 'tile_w = "#4A76F8"\ntile_r = "#4af863"\ntile_o = "#f8ba4a"\ntile_s = "#f84a84"\n'
        self.theme_file.write_text('name = "Grimoire"\naccent = "#d6ad60"\n' + tiles, encoding='utf-8')
        self.app.build_archive(
            self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
            run=fake_fw, store_dir=self.root / 'nix/store',
        )
        archives = parse_concatenated_newc(out.read_bytes())
        self.assertEqual(set(archives[1].keys()),
                         {'wros-plymouth', 'wros-plymouth/palette.v1', 'wros-plymouth/tiles.v1'})
        self.assertEqual(archives[1]['wros-plymouth/tiles.v1'][1].decode('ascii'),
                         'format=1\nw=#4a76f8\nr=#4af863\no=#f8ba4a\ns=#f84a84\n')
        self.assertNotIn('tile', archives[1]['wros-plymouth/palette.v1'][1].decode('ascii'))

        # Three of four, or a bad one, leaves the file out (Plymouth uses Grimoire's four).
        for partial in (tiles.replace('tile_s = "#f84a84"\n', ''), tiles.replace('#f84a84', 'pink')):
            with self.subTest(partial=partial):
                self.theme_file.write_text('name = "Grimoire"\n' + partial, encoding='utf-8')
                self.app.build_archive(
                    self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
                    run=fake_fw, store_dir=self.root / 'nix/store',
                )
                archives = parse_concatenated_newc(out.read_bytes())
                self.assertEqual(set(archives[1].keys()), {'wros-plymouth', 'wros-plymouth/palette.v1'})

    def test_invalid_theme_keeps_firmware(self):
        fw_bytes = make_fake_fw_archive(b'gpu-firmware-keep')
        out = self.boot_kernels / (self.system.name + '-secrets')

        def fake_fw(argv, **kwargs):
            Path(argv[-1]).write_bytes(fw_bytes)
            return subprocess.CompletedProcess(argv, 0, '{}', '')

        # Bad TOML colour and symlinked theme both fall back to firmware-only cleanly.
        self.theme_file.write_text('name = "Broken"\naccent = "not-a-colour"\n', encoding='utf-8')
        self.app.build_archive(
            self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
            run=fake_fw, store_dir=self.root / 'nix/store',
        )
        self.assertEqual(out.read_bytes(), fw_bytes)

        other = self.root / 'other.toml'
        other.write_text('name = "Other"\naccent = "#112233"\n', encoding='utf-8')
        self.theme_file.unlink()
        self.theme_file.symlink_to(other)
        self.app.build_archive(
            self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
            run=fake_fw, store_dir=self.root / 'nix/store',
        )
        self.assertEqual(out.read_bytes(), fw_bytes)

    def test_theme_read_error_still_publishes_firmware(self):
        fw_bytes = make_fake_fw_archive(b'gpu-firmware-keep')
        out = self.boot_kernels / (self.system.name + '-secrets')
        read_file = self.app._read_trusted_file

        def read_with_error(path, limit):
            if path == self.theme_file:
                raise OSError('theme read failed')
            return read_file(path, limit)

        def fake_fw(argv, **kwargs):
            Path(argv[-1]).write_bytes(fw_bytes)
            return subprocess.CompletedProcess(argv, 0, '{}', '')

        with mock.patch.object(self.app, '_read_trusted_file', side_effect=read_with_error):
            result = self.app.build_archive(
                self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=fake_fw, store_dir=self.root / 'nix/store',
            )
        self.assertFalse(result['has_palette'])
        self.assertEqual(out.read_bytes(), fw_bytes)
        self.assertTrue((self.receipts / f'{self.system.name}.json').is_file())

    def test_candidate_creation_failure_cleans_up_the_firmware_temp_file(self):
        out = self.boot_kernels / (self.system.name + '-secrets')
        mkstemp = tempfile.mkstemp

        def fail_candidate(*, prefix, dir):
            if prefix == '.wros-cand-':
                raise OSError('candidate creation failed')
            return mkstemp(prefix=prefix, dir=dir)

        run = mock.Mock()
        with mock.patch.object(tempfile, 'mkstemp', side_effect=fail_candidate):
            with self.assertRaisesRegex(OSError, 'candidate creation failed'):
                self.app.build_archive(self.system, out, run=run, store_dir=self.root / 'nix/store')
        run.assert_not_called()
        self.assertEqual(list(self.boot_kernels.iterdir()), [])

    def test_failed_firmware_reuses_only_a_verified_prefix(self):
        fw_bytes = make_fake_fw_archive(b'verified-fw-prefix')
        out = self.boot_kernels / (self.system.name + '-secrets')
        self.theme_file.write_text('name = "First"\naccent = "#112233"\n', encoding='utf-8')

        def ok_fw(argv, **kwargs):
            Path(argv[-1]).write_bytes(fw_bytes)
            return subprocess.CompletedProcess(argv, 0, '{}', '')

        self.app.build_archive(
            self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
            run=ok_fw, store_dir=self.root / 'nix/store',
        )
        # Valid receipt authorizes extracting the exact firmware prefix.
        prefix = self.app.verified_firmware_prefix(out, self.receipts / f'{self.system.name}.json')
        self.assertEqual(prefix, fw_bytes)

        # A failing firmware build never publishes a theme-only archive.
        def failing_fw(argv, **kwargs):
            return subprocess.CompletedProcess(argv, 1, '', 'firmware missing')

        fresh_out = self.boot_kernels / ('b' * 32 + '-nixos-system-wros-fresh-secrets')
        fresh_sys = self.root / 'nix/store' / ('b' * 32 + '-nixos-system-wros-fresh')
        fresh_sys.mkdir(parents=True)
        with self.assertRaises(self.app.AppendError):
            self.app.build_archive(
                fresh_sys, fresh_out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=failing_fw, store_dir=self.root / 'nix/store',
            )
        self.assertFalse(fresh_out.exists())

        # Corrupting the published archive makes verified_firmware_prefix refuse reuse.
        tampered = bytearray(out.read_bytes())
        tampered[20] ^= 0xFF
        out.write_bytes(bytes(tampered))
        with self.assertRaises(self.app.AppendError):
            self.app.verified_firmware_prefix(out, self.receipts / f'{self.system.name}.json')

        # A FIFO substituted after the directory scan must be refused without blocking on open.
        out.unlink()
        os.mkfifo(out)
        real_open = os.open

        def checked_open(path, flags):
            if path == out:
                self.assertTrue(flags & os.O_NONBLOCK)
            return real_open(path, flags)

        with mock.patch.object(os, 'open', side_effect=checked_open):
            with self.assertRaisesRegex(self.app.AppendError, 'published archive size mismatch'):
                self.app.verified_firmware_prefix(out, self.receipts / f'{self.system.name}.json')

    def test_refresh_replaces_only_the_palette_tail(self):
        fw_bytes = make_fake_fw_archive(b'stable-fw-bytes')
        out = self.boot_kernels / (self.system.name + '-secrets')
        self.theme_file.write_text('name = "One"\naccent = "#111111"\n', encoding='utf-8')

        def ok_fw(argv, **kwargs):
            Path(argv[-1]).write_bytes(fw_bytes)
            return subprocess.CompletedProcess(argv, 0, '{}', '')

        self.app.build_archive(
            self.system, out, theme_path=self.theme_file, receipts_dir=self.receipts,
            run=ok_fw, store_dir=self.root / 'nix/store',
        )
        # Unreceipted legacy rc33 file is left untouched.
        legacy = self.boot_kernels / ('c' * 32 + '-nixos-system-wros-rc33-secrets')
        legacy_bytes = make_fake_fw_archive(b'legacy-rc33')
        legacy.write_bytes(legacy_bytes)

        # Change theme and run refresh_themes.
        self.theme_file.write_text('name = "Two"\naccent = "#abcdef"\n', encoding='utf-8')
        refreshed = self.app.refresh_themes(
            kernels_dir=self.boot_kernels, theme_path=self.theme_file,
            receipts_dir=self.receipts, grub_lock=self.locks / 'grub-writer.lock',
            update_lock=self.locks / 'update.lock',
        )
        self.assertEqual(refreshed, [self.system.name])
        new_data = out.read_bytes()
        self.assertTrue(new_data.startswith(fw_bytes))
        archives = parse_concatenated_newc(new_data)
        self.assertEqual(len(archives), 2)
        self.assertEqual(archives[0]['wros-firmware/test.bin'][1], b'stable-fw-bytes')
        self.assertIn('accent=#abcdef', archives[1]['wros-plymouth/palette.v1'][1].decode('ascii'))
        self.assertEqual(legacy.read_bytes(), legacy_bytes)

    def test_wros_boot_ok_clears_grubenv_and_records_booted_generation_safely(self):
        boot_ok = load_boot_ok()

        grub_dir = self.root / 'boot/grub'
        state_dir = self.root / 'var/lib/wros'
        booted_link = self.root / 'run/booted-system'
        booted_link.parent.mkdir(parents=True)
        booted_link.symlink_to(self.system)

        calls = []
        def fake_grub(argv, **kwargs):
            calls.append(argv)
            if argv[-1] == 'create':
                Path(argv[1]).write_bytes(b'# GRUB Environment Block\n')
            return subprocess.CompletedProcess(argv, 0, '', '')

        boot_ok.clear_boot_pending(grub_dir=grub_dir, grub_editenv='/bin/grub-editenv', run=fake_grub)
        self.assertEqual([c[-1] for c in calls], ['create', 'wros_boot_pending'])

        recorded = boot_ok.record_booted_generation(
            state_dir=state_dir, booted_system=booted_link, current_system=booted_link,
        )
        self.assertEqual(recorded, self.system.name)
        history = state_dir / 'booted-generations'
        self.assertEqual(history.read_text(encoding='utf-8').splitlines(), [self.system.name])

        # Symlinked history file is refused safely.
        outside = self.root / 'outside'
        outside.write_text('untouched', encoding='utf-8')
        history.unlink()
        history.symlink_to(outside)
        with self.assertRaises(OSError):
            boot_ok.record_booted_generation(
                state_dir=state_dir, booted_system=booted_link, current_system=booted_link,
            )
        self.assertEqual(outside.read_text(encoding='utf-8'), 'untouched')

        # Full history refuses to evict earlier entries.
        history.unlink()
        lines = [f'{"1" * 32}-nixos-system-wros-{i:05d}' for i in range(1149)]
        history.write_text('\n'.join(lines) + '\n', encoding='utf-8')
        before = history.read_bytes()
        with self.assertRaisesRegex(OSError, 'history file full'):
            boot_ok.record_booted_generation(
                state_dir=state_dir, booted_system=booted_link, current_system=booted_link,
            )
        self.assertEqual(history.read_bytes(), before)

    def test_wros_boot_ok_refuses_untrusted_grub_paths_before_running_grub_editenv(self):
        boot_ok = load_boot_ok()
        grub_dir = self.root / 'boot/grub'
        grub_dir.mkdir()
        grubenv = grub_dir / 'grubenv'
        grubenv.touch()
        run = mock.Mock()

        for directory_mode, file_mode, error in (
            (0o775, 0o600, 'untrusted GRUB directory'),
            (0o755, 0o602, 'untrusted grubenv'),
        ):
            with self.subTest(directory_mode=directory_mode, file_mode=file_mode):
                grub_dir.chmod(directory_mode)
                grubenv.chmod(file_mode)
                with self.assertRaisesRegex(RuntimeError, error):
                    boot_ok.clear_boot_pending(grub_dir=grub_dir, run=run)

        with mock.patch.object(boot_ok, 'TRUSTED_UID', os.geteuid() + 1):
            with self.assertRaisesRegex(RuntimeError, 'untrusted GRUB directory'):
                boot_ok.clear_boot_pending(grub_dir=grub_dir, run=run)

        wrong_owner = mock.Mock(st_mode=stat.S_IFREG | 0o600, st_uid=os.geteuid() + 1)
        with mock.patch.object(os, 'lstat', return_value=wrong_owner):
            with self.assertRaisesRegex(RuntimeError, 'untrusted grubenv'):
                boot_ok.clear_boot_pending(grub_dir=grub_dir, run=run)
        run.assert_not_called()

    def test_wros_boot_ok_records_generation_even_when_grub_unset_fails(self):
        import io

        boot_ok = load_boot_ok()
        grub_dir = self.root / 'boot/grub'
        grub_dir.mkdir()
        (grub_dir / 'grubenv').write_text('# GRUB Environment Block\n', encoding='utf-8')
        booted_link = self.root / 'booted-system'
        booted_link.symlink_to(self.system)
        state_dir = self.root / 'var/lib/wros'

        run = mock.Mock(return_value=subprocess.CompletedProcess([], 1, '', 'unset error'))
        clear_pending = boot_ok.clear_boot_pending
        record_generation = boot_ok.record_booted_generation
        stderr = io.StringIO()
        with (
            mock.patch.object(boot_ok, 'clear_boot_pending',
                              side_effect=lambda: clear_pending(grub_dir=grub_dir, run=run)),
            mock.patch.object(boot_ok, 'record_booted_generation',
                              side_effect=lambda: record_generation(state_dir=state_dir, booted_system=booted_link)),
            mock.patch('sys.stderr', stderr),
        ):
            self.assertEqual(boot_ok.main(), 1)

        self.assertEqual(run.call_args.args[0][-2:], ['unset', 'wros_boot_pending'])
        self.assertIn('grub-editenv unset failed: unset error', stderr.getvalue())
        self.assertEqual((state_dir / 'booted-generations').read_text(encoding='utf-8'),
                         self.system.name + '\n')

    def test_never_booted_older_generation_skips_only_when_explicitly_failed_and_no_published_archive(self):
        import io
        from unittest import mock

        default_sys = self.root / 'nix/store' / ('d' * 32 + '-nixos-system-wros-default')
        default_sys.mkdir(parents=True)
        older_sys = self.root / 'nix/store' / ('f' * 32 + '-nixos-system-wros-older')
        older_sys.mkdir(parents=True)
        profile = self.root / 'profiles/system'
        profile.parent.mkdir(parents=True)
        profile.symlink_to(default_sys)
        booted_file = self.root / 'var/lib/wros/booted-generations'
        booted_file.parent.mkdir(parents=True, exist_ok=True)
        booted_file.write_text(f'{default_sys.name}\n', encoding='utf-8')
        failed_file = self.root / 'var/lib/wros-update/failed-generations'
        failed_file.parent.mkdir(parents=True, exist_ok=True)
        failed_file.write_text(f'{older_sys.name}\n', encoding='utf-8')

        # GRUB passes a temporary output path; when a published archive exists, failure MUST still block
        # so GRUB's fallback preserves the existing verified archive.
        published = self.boot_kernels / (older_sys.name + '-secrets')
        published.write_bytes(make_fake_fw_archive(b'keep-me'))
        grub_tmp_out = self.boot_kernels / 'grub-tmp-1234'

        def failing_fw(argv, **kwargs):
            return subprocess.CompletedProcess(argv, 1, '', 'firmware set missing')

        with self.assertRaises(self.app.AppendError):
            self.app.build_archive(
                older_sys, grub_tmp_out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=failing_fw, store_dir=self.root / 'nix/store',
                profile=profile, kernels_dir=self.boot_kernels,
                current_system=default_sys, booted_system=default_sys,
                booted_file=booted_file, failed_file=failed_file,
            )

        # Missing or invalid boot history is treated conservatively (never skip).
        published.unlink()
        missing_history = self.root / 'var/lib/wros/no-history'
        with self.assertRaises(self.app.AppendError):
            self.app.build_archive(
                older_sys, grub_tmp_out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=failing_fw, store_dir=self.root / 'nix/store',
                profile=profile, kernels_dir=self.boot_kernels,
                current_system=default_sys, booted_system=default_sys,
                booted_file=missing_history, failed_file=failed_file,
            )

        # Only an explicitly failed, never-booted older generation with valid history and no archive skips.
        stderr = io.StringIO()
        with mock.patch('sys.stderr', stderr):
            result = self.app.build_archive(
                older_sys, grub_tmp_out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=failing_fw, store_dir=self.root / 'nix/store',
                profile=profile, kernels_dir=self.boot_kernels,
                current_system=default_sys, booted_system=default_sys,
                booted_file=booted_file, failed_file=failed_file,
            )
        self.assertTrue(result['skipped'])
        self.assertEqual(result['reason'], 'never-booted')
        self.assertFalse(grub_tmp_out.exists())
        self.assertIn('skipping secrets for never-booted older generation', stderr.getvalue())

        # Once a generation has booted, failure still blocks even if listed in failed_file.
        booted_file.write_text(f'{default_sys.name}\n{older_sys.name}\n', encoding='utf-8')
        with self.assertRaises(self.app.AppendError):
            self.app.build_archive(
                older_sys, grub_tmp_out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=failing_fw, store_dir=self.root / 'nix/store',
                profile=profile, kernels_dir=self.boot_kernels,
                current_system=default_sys, booted_system=default_sys,
                booted_file=booted_file, failed_file=failed_file,
            )

        # The default/installed generation always fails when firmware build fails.
        default_out = self.boot_kernels / (default_sys.name + '-secrets')
        with self.assertRaises(self.app.AppendError):
            self.app.build_archive(
                default_sys, default_out, theme_path=self.theme_file, receipts_dir=self.receipts,
                run=failing_fw, store_dir=self.root / 'nix/store',
                profile=profile, kernels_dir=self.boot_kernels,
                current_system=default_sys, booted_system=default_sys,
                booted_file=booted_file, failed_file=failed_file,
            )


if __name__ == '__main__':
    unittest.main()
