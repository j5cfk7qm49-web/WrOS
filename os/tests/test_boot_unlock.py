"""The Ratatui disk password in the boot image (docs/archive/RATATUI_BOOT.md): the askpass
wrapper always ends at Debian's prompt unless wros-boot gave a password, and the
hook never breaks the boot image."""
import gzip
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
WRAPPER = ROOT / 'os/initramfs/askpass'
HOOK = ROOT / 'os/initramfs/wros-boot-hook'


def script(path, body):
    path.write_text('#!/bin/sh\n' + body)
    path.chmod(0o755)
    return path


class Wrapper(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix='wros-askpass-'))
        self.addCleanup(shutil.rmtree, self.tmp)
        self.ran = self.tmp / 'wros-boot-ran'
        self.debian = script(self.tmp / 'askpass.debian', 'printf "debian-password:%s" "$1"\n')
        self.cmdline = self.tmp / 'cmdline'
        self.cmdline.write_text('BOOT_IMAGE=/vmlinuz root=/dev/mapper/root ro quiet splash\n')
        self.reset_ran = self.tmp / 'reset-ran'
        self.reset = script(self.tmp / 'reset', f'touch "{self.reset_ran}"\n')

    def boot(self, body):
        return script(self.tmp / 'wros-boot', f'touch "{self.ran}"\n' + body)

    def run_wrapper(self, boot=None, prompt='Please unlock disk root_crypt: '):
        env = dict(os.environ, WROS_CMDLINE=str(self.cmdline), WROS_ASKPASS_DEBIAN=str(self.debian),
                   WROS_BOOT_BINARY=str(boot or self.tmp / 'missing'), WROS_CONSOLE_RESET=str(self.reset))
        return subprocess.run(['sh', str(WRAPPER), prompt], env=env, capture_output=True, timeout=20)

    def test_a_password_from_the_start_screen_passes_through_unchanged(self):
        boot = self.boot('[ "$1" = unlock ] && [ "$2" = "Please unlock disk root_crypt: " ] || exit 30\n'
                         'printf "pässwort with spaces"\n')
        done = self.run_wrapper(boot)
        self.assertEqual((done.returncode, done.stdout), (0, 'pässwort with spaces'.encode()))

    def test_every_other_ending_goes_to_debians_prompt(self):
        endings = {
            'esc': 'exit 10\n',
            'could not run': 'exit 20\n',
            'crash': 'kill -SEGV $$\n',
            'unexpected code': 'exit 1\n',
        }
        for name, body in endings.items():
            with self.subTest(name):
                done = self.run_wrapper(self.boot(body))
                self.assertEqual(done.stdout, b'debian-password:Please unlock disk root_crypt: ')
                self.assertTrue(self.ran.exists())
                self.assertTrue(self.reset_ran.exists())
                self.reset_ran.unlink()
                self.ran.unlink()

    def test_a_missing_or_unrunnable_start_screen_goes_to_debians_prompt(self):
        self.assertEqual(self.run_wrapper().stdout, b'debian-password:Please unlock disk root_crypt: ')
        broken = self.tmp / 'not-executable'
        broken.write_text('#!/bin/sh\nprintf nope\n')
        self.assertEqual(self.run_wrapper(broken).stdout, b'debian-password:Please unlock disk root_crypt: ')
        garbage = self.tmp / 'garbage'
        garbage.write_bytes(b'\x7fELF not really')
        garbage.chmod(0o755)
        self.assertEqual(self.run_wrapper(garbage).stdout, b'debian-password:Please unlock disk root_crypt: ')

    def test_wros_unlock_text_skips_the_start_screen(self):
        boot = self.boot('printf should-not-run\n')
        self.cmdline.write_text('root=/dev/mapper/root ro wros.unlock=text quiet\n')
        done = self.run_wrapper(boot)
        self.assertEqual(done.stdout, b'debian-password:Please unlock disk root_crypt: ')
        self.assertFalse(self.ran.exists())
        # Only the exact word: wros.unlock=textual is not a request for the text prompt.
        self.cmdline.write_text('wros.unlock=textual\n')
        self.assertEqual(self.run_wrapper(boot).stdout, b'should-not-run')


class Hook(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix='wros-hook-'))
        self.addCleanup(shutil.rmtree, self.tmp)
        self.dest = self.tmp / 'image'
        (self.dest / 'usr/lib/cryptsetup').mkdir(parents=True)
        self.askpass = self.dest / 'usr/lib/cryptsetup/askpass'
        self.askpass.write_bytes(b'DEBIAN ASKPASS BINARY')
        self.askpass.chmod(0o755)
        self.switch = self.tmp / 'boot-screen'
        self.binary = script(self.tmp / 'wros-boot', 'exit 0\n')
        self.reset = script(self.tmp / 'wros-console-reset', 'exit 0\n')
        self.theme = self.tmp / 'boot-theme.toml'
        self.theme.write_text('name = "Gruvbox"\n')
        self.copy_fails = self.tmp / 'copy-fails'
        # Stand-ins for initramfs-tools' copy_exec: copies into the image, or fails on demand.
        self.functions = self.tmp / 'hook-functions'
        self.functions.write_text(
            'copy_exec() {\n'
            f'    [ -e "{self.copy_fails}" ] && return 1\n'
            '    mkdir -p "$DESTDIR$(dirname "$2")" && cp "$1" "$DESTDIR$2"\n'
            '}\n')

    def run_hook(self, *args):
        env = dict(os.environ, DESTDIR=str(self.dest), WROS_HOOK_FUNCTIONS=str(self.functions),
                   WROS_BOOT_SWITCH=str(self.switch), WROS_BOOT_BINARY=str(self.binary),
                   WROS_BOOT_WRAPPER=str(WRAPPER), WROS_BOOT_THEME=str(self.theme), WROS_CONSOLE_RESET=str(self.reset))
        return subprocess.run(['sh', str(HOOK), *args], env=env, capture_output=True, text=True, timeout=20)

    def unchanged(self):
        self.assertEqual(self.askpass.read_bytes(), b'DEBIAN ASKPASS BINARY')
        self.assertFalse((self.dest / 'usr/lib/cryptsetup/askpass.debian').exists())
        self.assertFalse((self.dest / 'usr/lib/wros/wros-boot').exists())

    def test_it_runs_after_cryptsetups_hook(self):
        self.assertEqual(self.run_hook('prereqs').stdout.strip(), 'cryptroot')

    def test_with_the_switch_off_the_image_is_debians(self):
        for content in ('', 'text\n', 'Ratatui\n'):
            with self.subTest(content=content):
                if content is None:
                    self.switch.unlink(missing_ok=True)
                else:
                    self.switch.write_text(content)
                done = self.run_hook()
                self.assertEqual(done.returncode, 0)
                self.unchanged()

    def test_missing_switch_installs_graphics_by_default(self):
        done = self.run_hook()
        self.assertEqual(done.returncode, 0)
        self.assertEqual(self.askpass.read_bytes(), WRAPPER.read_bytes())

    def test_with_the_switch_on_the_wrapper_stands_in_front_of_debians_prompt(self):
        self.switch.write_text('ratatui\n')
        for _ in range(2):  # a second run over the same image changes nothing more
            done = self.run_hook()
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertEqual((self.dest / 'usr/lib/cryptsetup/askpass.debian').read_bytes(), b'DEBIAN ASKPASS BINARY')
            self.assertEqual(self.askpass.read_bytes(), WRAPPER.read_bytes())
            self.assertTrue(self.askpass.stat().st_mode & stat.S_IXUSR)
            self.assertTrue((self.dest / 'usr/lib/wros/wros-boot').is_file())
            self.assertEqual((self.dest / 'etc/wros/boot-theme.toml').read_text(), 'name = "Gruvbox"\n')
        self.assertEqual(done.stderr, '')

    def test_any_missing_piece_leaves_debians_prompt_and_succeeds(self):
        self.switch.write_text('ratatui\n')
        cases = {
            'no start screen': lambda: self.binary.unlink(),
            'no recovery helper': lambda: self.reset.unlink(),
            'unrunnable recovery helper': lambda: self.reset.chmod(0o644),
            'copy fails': lambda: self.copy_fails.touch(),
        }
        for name, breaks in cases.items():
            with self.subTest(name):
                self.setUp()
                self.switch.write_text('ratatui\n')
                breaks()
                done = self.run_hook()
                self.assertEqual(done.returncode, 0)
                self.assertIn("keeps Debian's disk prompt", done.stderr)
                self.unchanged()

    def test_an_image_without_an_encrypted_disk_is_left_alone(self):
        self.switch.write_text('ratatui\n')
        self.askpass.unlink()
        done = self.run_hook()
        self.assertEqual((done.returncode, done.stderr), (0, ''))
        self.assertFalse((self.dest / 'usr/lib/wros').exists())

    def test_without_a_theme_the_start_screen_uses_the_default(self):
        self.switch.write_text('ratatui\n')
        self.theme.unlink()
        self.assertEqual(self.run_hook().returncode, 0)
        self.assertFalse((self.dest / 'etc/wros/boot-theme.toml').exists())
        self.assertEqual(self.askpass.read_bytes(), WRAPPER.read_bytes())


class ProgressScreen(unittest.TestCase):
    """wros-boot-splash.service hands tty1 to the login screen and stays out of plain starts."""

    def setUp(self):
        self.unit = {}
        for line in (ROOT / 'os/systemd/wros-boot-splash.service').read_text().splitlines():
            if '=' in line and not line.startswith('#'):
                key, value = line.split('=', 1)
                self.unit.setdefault(key, []).append(value)

    def words(self, key):
        return ' '.join(self.unit.get(key, [])).split()

    def test_the_login_screen_stops_it_and_nothing_conflicts_with_the_login(self):
        # Seen in the VM (vm4): Conflicts=greetd.service let systemd drop the login screen's start
        # job at boot, and tty1 never showed the login.
        self.assertEqual(self.words('Conflicts'), ['shutdown.target'])
        # Seen in the VM too: ordered Before=greetd.service, the stop in greetd's ExecStartPre
        # was refused and the progress screen outlived the login's start.
        self.assertEqual(self.words('Before'), ['shutdown.target'])
        # A packaged drop-in, because updates never carry greetd.service itself (seen in the VM:
        # the stop never reached an updated system).
        dropin = (ROOT / 'os/config/greetd-start-screen.conf').read_text()
        self.assertIn('[Service]\nExecStartPre=-/usr/bin/systemctl stop wros-boot-splash.service', dropin)
        manifest = (ROOT / 'packaging/manifest.json').read_text()
        self.assertIn('"dest": "usr/lib/systemd/system/greetd.service.d/60-wros-start-screen.conf"', manifest)
        self.assertNotIn('wros-boot-splash', (ROOT / 'os/config/greetd.service').read_text())

    def test_it_runs_only_with_the_switch_on_and_never_on_a_plain_text_start(self):
        self.assertNotIn('ConditionPathExists', self.unit)
        self.assertEqual(self.unit['ConditionKernelCommandLine'], ['!wros.unlock=text'])
        self.assertIn('= ratatui', self.unit['ExecCondition'][0])
        self.assertEqual(self.unit['ExecStart'], ['/usr/lib/wros/wros-boot splash --tty /dev/tty1'])
        self.assertEqual(self.unit['WantedBy'], ['sysinit.target'])
        self.assertEqual(self.unit['DefaultDependencies'], ['no'])



PLYMOUTH_PLAN = ROOT / 'nixos/scripts/wros-plymouth-plan'
DEFAULT_PLYMOUTH_PALETTE = {
    'accent': '#d6ad60',
    'text': '#dedcd4',
    'dim': '#6c6c7a',
    'border': '#4a4a55',
    'warning': '#d96b6b',
}
# Grimoire's W r O S start-up tiles (#178), the same four wros-shell's tile_colours test pins.
DEFAULT_PLYMOUTH_TILES = {'w': '#4a76f8', 'r': '#4af863', 'o': '#f8ba4a', 's': '#f84a84'}


def run_plymouth_plan(*, cmdline_path, keyboard_path, boot_screen_path, palette_path,
                      template_path=None, output_script=None, tiles_path=None):
    import json
    cmd = [
        '/bin/sh', str(PLYMOUTH_PLAN),
        '--cmdline', str(cmdline_path),
        '--keyboard', str(keyboard_path),
        '--boot-screen', str(boot_screen_path),
        '--palette', str(palette_path),
        # Never the build machine's own /wros-plymouth/tiles.v1.
        '--tiles', str(tiles_path if tiles_path is not None else Path(palette_path).with_name('no-tiles.v1')),
    ]
    if template_path is not None and output_script is not None:
        cmd.extend(['--template', str(template_path), '--output-script', str(output_script)])
    done = subprocess.run(cmd, capture_output=True, text=True, check=True, timeout=15)
    return json.loads(done.stdout)


class PlymouthPlanTests(unittest.TestCase):
    def test_plymouth_plan_uses_posix_shell_without_python(self):
        first_line = PLYMOUTH_PLAN.read_text(encoding='utf-8').splitlines()[0]
        self.assertRegex(first_line, r'^#!(?:/nix/store/[^/\s]+)?/bin/sh$')
        plymouth_nix = (ROOT / 'nixos/modules/plymouth.nix').read_text(encoding='utf-8')
        self.assertNotIn('pkgs.python3', plymouth_nix)
        self.assertNotIn('wrosPkgs.wros-helpers', plymouth_nix)

    def test_plymouth_plan_accepts_only_fixed_layouts_and_palette(self):
        with tempfile.TemporaryDirectory(prefix='wros-plymouth-plan-') as tmp:
            root = Path(tmp)
            cmdline = root / 'cmdline'
            cmdline.write_text('quiet loglevel=3\n', encoding='utf-8')
            kb = root / 'keyboard.json'
            pal = root / 'palette.v1'
            pal.write_text(
                'format=1\naccent=#D4A373\ntext=#f4efe6\ndim=#8a8680\nborder=#55524d\nwarning=#e06c75\n',
                encoding='utf-8',
            )
            for layout, xkb_variant in (
                ('qwerty', ''),
                ('colemak', 'colemak'),
                ('colemak-dh-ansi', 'colemak_dh'),
                ('colemak-dh-iso', 'colemak_dh_iso'),
            ):
                with self.subTest(layout=layout):
                    kb.write_text(f'{{"layout": "{layout}"}}\n', encoding='utf-8')
                    plan = run_plymouth_plan(
                        cmdline_path=cmdline, keyboard_path=kb,
                        boot_screen_path=root / 'boot-screen', palette_path=pal,
                    )
                    self.assertTrue(plan['use_plymouth'])
                    self.assertEqual(plan['layout'], layout)
                    self.assertEqual(plan['xkb_variant'], xkb_variant)
                    self.assertEqual(plan['palette']['accent'], '#d4a373')

            # Top-level multi-field JSON is accepted; nested layout and invalid JSON fall back to qwerty.
            kb.write_text('{"version": 1, "layout": "colemak-dh-ansi", "generation": "initial"}\n', encoding='utf-8')
            plan_multi = run_plymouth_plan(
                cmdline_path=cmdline, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=pal,
            )
            self.assertEqual(plan_multi['layout'], 'colemak-dh-ansi')

            # Valid escaped JSON string alongside layout is accepted.
            kb.write_text('{"note": "a \\"quoted\\" \\\\ value", "layout": "colemak-dh-ansi"}\n', encoding='utf-8')
            plan_esc = run_plymouth_plan(
                cmdline_path=cmdline, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=pal,
            )
            self.assertEqual(plan_esc['layout'], 'colemak-dh-ansi')

            # Raw-byte limit: 8212 bytes (trailing newlines) and NUL bytes must fall back to qwerty.
            kb.write_bytes(b'{"layout":"colemak"}' + b'\n' * 8192)
            plan_oversize = run_plymouth_plan(
                cmdline_path=cmdline, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=pal,
            )
            self.assertEqual(plan_oversize['layout'], 'qwerty')

            kb.write_bytes(b'{"layout":"colemak"}\x00')
            plan_nul = run_plymouth_plan(
                cmdline_path=cmdline, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=pal,
            )
            self.assertEqual(plan_nul['layout'], 'qwerty')

            for bad_json in (
                '{"nested":{"layout":"colemak"},"layout":"qwerty"}\n',
                '{"layout":"colemak",garbage}\n',
                '{"layout":"colemak",}\n',
                '{"layout":"colemak","extra":{garbage}}\n',
                '{"layout":"colemak","extra":..}\n',
            ):
                kb.write_text(bad_json, encoding='utf-8')
                plan_bad = run_plymouth_plan(
                    cmdline_path=cmdline, keyboard_path=kb,
                    boot_screen_path=root / 'boot-screen', palette_path=pal,
                )
                self.assertEqual(plan_bad['layout'], 'qwerty', bad_json)

            # Unknown layout and malformed palette fall back to safe defaults.
            kb.write_text('{"layout": "evil;rm -rf /"}\n', encoding='utf-8')
            pal.write_text('format=1\naccent=javascript:alert(1)\n', encoding='utf-8')
            tpl = root / 'wros.script.in'
            tpl.write_text('Window.SetBackgroundTopColor(@ACCENT_R@, @ACCENT_G@, @ACCENT_B@);\n', encoding='utf-8')
            out = root / 'out' / 'wros.script'
            plan = run_plymouth_plan(
                cmdline_path=cmdline, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=pal,
                template_path=tpl, output_script=out,
            )
            self.assertTrue(plan['use_plymouth'])
            self.assertEqual(plan['layout'], 'qwerty')
            self.assertEqual(plan['xkb_variant'], '')
            self.assertEqual(plan['palette'], DEFAULT_PLYMOUTH_PALETTE)

            # Materialized script has no unreplaced placeholders and uses numeric floats.
            script = out.read_text(encoding='utf-8')
            self.assertNotIn('@ACCENT_', script)
            self.assertIn('Window.SetBackgroundTopColor(0.8392, 0.6784, 0.3765);', script)

            # Symlinked palette is rejected and falls back to defaults.
            real_pal = root / 'real.palette'
            real_pal.write_text(
                'format=1\naccent=#112233\ntext=#f4efe6\ndim=#8a8680\nborder=#55524d\nwarning=#e06c75\n',
                encoding='utf-8',
            )
            link_pal = root / 'link.palette'
            link_pal.symlink_to(real_pal)
            plan_link = run_plymouth_plan(
                cmdline_path=cmdline, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=link_pal,
            )
            self.assertEqual(plan_link['palette'], DEFAULT_PLYMOUTH_PALETTE)

    def test_nested_json_keeps_the_top_level_layout(self):
        with tempfile.TemporaryDirectory(prefix='wros-plymouth-json-') as tmp:
            root = Path(tmp)
            kb = root / 'keyboard.json'
            for text in (
                '{"extra":{},"layout":"colemak"}',
                '{"extra":[["nested"],{"layout":"qwerty"}],"layout":"colemak"}',
                '{"layout":"colemak","extra":{"layout":"qwerty"}}',
            ):
                with self.subTest(text=text):
                    kb.write_text(text, encoding='utf-8')
                    plan = run_plymouth_plan(
                        cmdline_path=root / 'cmdline', keyboard_path=kb,
                        boot_screen_path=root / 'boot-screen', palette_path=root / 'palette.v1',
                    )
                    self.assertEqual(plan['layout'], 'colemak')
                    self.assertEqual(plan['xkb_variant'], 'colemak')

    def test_raw_control_bytes_in_a_json_string_invalidate_the_layout(self):
        with tempfile.TemporaryDirectory(prefix='wros-plymouth-json-') as tmp:
            root = Path(tmp)
            kb = root / 'keyboard.json'
            for control in range(0x20):
                with self.subTest(control=control):
                    kb.write_bytes(b'{"layout":"colemak","note":"raw %c byte"}' % control)
                    plan = run_plymouth_plan(
                        cmdline_path=root / 'cmdline', keyboard_path=kb,
                        boot_screen_path=root / 'boot-screen', palette_path=root / 'palette.v1',
                    )
                    self.assertEqual(plan['layout'], 'qwerty')

    def test_missing_template_still_prints_the_layout_and_text_unlock_choice(self):
        import json

        with tempfile.TemporaryDirectory(prefix='wros-plymouth-render-') as tmp:
            root = Path(tmp)
            cmdline = root / 'cmdline'
            cmdline.write_text('quiet wros.unlock=text\n', encoding='utf-8')
            kb = root / 'keyboard.json'
            kb.write_text('{"layout":"colemak"}', encoding='utf-8')
            output = root / 'wros.script'
            done = subprocess.run(
                ['/bin/sh', str(PLYMOUTH_PLAN), '--cmdline', str(cmdline), '--keyboard', str(kb),
                 '--boot-screen', str(root / 'boot-screen'), '--palette', str(root / 'palette.v1'),
                 '--tiles', str(root / 'tiles.v1'), '--template', str(root / 'missing.script'),
                 '--output-script', str(output)],
                capture_output=True, text=True, check=False,
            )
            self.assertNotEqual(done.returncode, 0)
            self.assertIn('missing.script', done.stderr)
            self.assertFalse(output.exists())
            plan = json.loads(done.stdout)
            self.assertFalse(plan['use_plymouth'])
            self.assertEqual(plan['layout'], 'colemak')
            self.assertEqual(plan['xkb_variant'], 'colemak')

    def test_plymouth_plan_reads_the_four_tile_colours_or_grimoires(self):
        with tempfile.TemporaryDirectory(prefix='wros-plymouth-tiles-') as tmp:
            root = Path(tmp)
            (root / 'cmdline').write_text('quiet\n', encoding='utf-8')
            tiles = root / 'tiles.v1'
            tpl = root / 'wros.script.in'
            tpl.write_text('ink = @TILE_W_R@, @TILE_W_G@, @TILE_W_B@, @TILE_S_R@, @TILE_S_G@, @TILE_S_B@;\n',
                           encoding='utf-8')
            out = root / 'wros.script'

            def plan(text=None):
                if text is None:
                    tiles.unlink(missing_ok=True)
                else:
                    tiles.write_text(text, encoding='utf-8')
                return run_plymouth_plan(
                    cmdline_path=root / 'cmdline', keyboard_path=root / 'keyboard.json',
                    boot_screen_path=root / 'boot-screen', palette_path=root / 'palette.v1',
                    template_path=tpl, output_script=out, tiles_path=tiles,
                )

            self.assertEqual(plan()['tiles'], DEFAULT_PLYMOUTH_TILES)
            self.assertEqual(out.read_text(encoding='utf-8'),
                             'ink = 0.2902, 0.4627, 0.9725, 0.9725, 0.2902, 0.5176;\n')
            good = 'format=1\nw=#112233\nr=#445566\no=#778899\ns=#AABBCC\n'
            self.assertEqual(plan(good)['tiles'], {'w': '#112233', 'r': '#445566', 'o': '#778899', 's': '#aabbcc'})
            self.assertEqual(out.read_text(encoding='utf-8'),
                             'ink = 0.0667, 0.1333, 0.2000, 0.6667, 0.7333, 0.8000;\n')
            for bad in (good.replace('s=#AABBCC\n', ''), good + 'w=#000000\n', good.replace('#778899', 'teal'),
                        good.replace('format=1', 'format=2'), good + 'accent=#000000\n'):
                with self.subTest(bad=bad):
                    self.assertEqual(plan(bad)['tiles'], DEFAULT_PLYMOUTH_TILES)

    def test_the_start_up_script_has_every_tile_placeholder_and_the_four_steps(self):
        script = (ROOT / 'nixos/plymouth/wros.script.in').read_text(encoding='utf-8')
        for tile in 'WROS':
            for channel in 'RGB':
                self.assertIn(f'@TILE_{tile}_{channel}@', script)
        for words in ('Unlock the disk', 'Opening the disk', 'Starting WrOS', 'Opening sign-in'):
            self.assertIn(f'"{words}"', script)
        for hook in ('SetRefreshFunction', 'SetRootMountedFunction', 'SetUpdateStatusFunction',
                     'SetDisplayPasswordFunction'):
            self.assertIn(f'Plymouth.{hook}(', script)

    def test_the_start_up_tiles_use_the_writing_desk_letter_pixels(self):
        script = (ROOT / 'nixos/plymouth/wros.script.in').read_text(encoding='utf-8')
        with gzip.open(ROOT / 'assets/fonts/unifont-18.0.02.hex.gz', 'rt', encoding='ascii') as font:
            glyphs = dict(line.strip().split(':') for line in font)
        for i, letter in enumerate('WrOS'):
            rows = bytes.fromhex(glyphs[f'{ord(letter):04X}'])[3:15]
            bits = ''.join(f'{row:08b}' for row in rows).translate(str.maketrans('01', '.#'))
            self.assertIn(f'letter[{i}] = "{bits}";', script)

    def test_text_choice_bypasses_plymouth_even_with_a_palette(self):
        with tempfile.TemporaryDirectory(prefix='wros-plymouth-text-') as tmp:
            root = Path(tmp)
            kb = root / 'keyboard.json'
            kb.write_text('{"layout": "colemak"}\n', encoding='utf-8')
            pal = root / 'palette.v1'
            pal.write_text(
                'format=1\naccent=#d4a373\ntext=#f4efe6\ndim=#8a8680\nborder=#55524d\nwarning=#e06c75\n',
                encoding='utf-8',
            )
            cmdline_text = root / 'cmdline-text'
            cmdline_text.write_text('quiet wros.unlock=text loglevel=3\n', encoding='utf-8')
            plan = run_plymouth_plan(
                cmdline_path=cmdline_text, keyboard_path=kb,
                boot_screen_path=root / 'boot-screen', palette_path=pal,
            )
            self.assertFalse(plan['use_plymouth'])
            self.assertEqual(plan['layout'], 'colemak')

            # Saved boot-screen=text bypasses Plymouth even without kernel param.
            cmdline_plain = root / 'cmdline-plain'
            cmdline_plain.write_text('quiet loglevel=3\n', encoding='utf-8')
            bs = root / 'boot-screen'
            bs.write_text('text\n', encoding='utf-8')
            plan2 = run_plymouth_plan(
                cmdline_path=cmdline_plain, keyboard_path=kb,
                boot_screen_path=bs, palette_path=pal,
            )
            self.assertFalse(plan2['use_plymouth'])

if __name__ == '__main__':
    unittest.main()
