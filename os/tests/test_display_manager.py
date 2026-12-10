"""Normal-user transaction tests with real state files and a fake display/timer."""
import importlib.machinery
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
module = importlib.machinery.SourceFileLoader('wros_display', str(ROOT / 'os/scripts/wros-display')).load_module()


class WaylandDisplayTests(unittest.TestCase):
    def setUp(self):
        self.night = importlib.machinery.SourceFileLoader(
            'wros_night_light', str(ROOT / 'os/scripts/wros-night-light')).load_module()
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.config = self.root / 'settings.json'
        self.legacy = self.root / 'display.json'
        self.localtime = self.root / 'localtime'
        self.device = self.root / 'backlight'
        self.device.mkdir()
        (self.device / 'brightness').write_text('50\n')
        (self.device / 'max_brightness').write_text('100\n')
        self.proxy = self.root / 'proxy'
        self.zoneinfo = Path(os.environ.get('WROS_TEST_ZONEINFO', '/usr/share/zoneinfo'))
        self.table = self.root / 'zone.tab'
        self.table.write_text('US\t+340308-1181434\tAmerica/Los_Angeles\n')
        self.now = 100.0
        self.luma, self.video = 0.0, 3
        self.events = []
        self.active = {}

        def start(name, config):
            self.assertNotIn(name, self.active)
            self.events.append(('start', name, config))
            process = object()
            self.active[name] = process
            return process

        def stop(process):
            name = next(name for name, child in self.active.items() if child is process)
            del self.active[name]
            self.events.append(('stop', name))

        self.start, self.stop = start, stop
        self.display = self.open_display()

    def open_display(self):
        def brightness(target):
            self.events.append(('brightness', target))
            (self.device / 'brightness').write_text(target.removesuffix('%') + '\n')

        return self.night.Display(
            self.config, self.legacy, self.localtime, start=self.start, stop=self.stop,
            clock=lambda: self.now, brightness=brightness,
            backlight=lambda: ('eDP-1', self.device), proxy=self.proxy,
            reset_gamma=lambda: self.events.append(('identity',)),
            sample=lambda output: self.luma, camera=lambda: self.video,
            wluma_data=self.root / 'data',
            table=self.table, wall_clock=lambda: datetime(2026, 1, 1, 23, tzinfo=timezone.utc),
        )

    def test_equal_temperatures_stay_warm_all_day(self):
        settings = self.night.DEFAULT.copy()
        self.assertEqual(settings['day_kelvin'], 6500)
        settings.update(day_kelvin=3300, night_kelvin=3300)
        for daytime in (True, False):
            config = self.night.sunsetr_config(settings, daytime)
            self.assertEqual(config['day_temp'], 3300)
            self.assertEqual(config['night_temp'], 3300)

    def test_a_saved_warmth_setting_migrates_to_constant_warmth(self):
        self.legacy.write_text(json.dumps({
            'version': 1, 'enabled': True, 'kelvin': 2200, 'strength': 40, 'generation': 'a' * 32,
        }))
        self.display = self.open_display()
        self.assertTrue(self.display.status()['night']['enabled'])
        night = self.display.status()['night']
        self.assertEqual(night['day_kelvin'], night['night_kelvin'])
        self.assertEqual(night['strength'], 40)
        config = self.night.sunsetr_config(night, None)
        self.assertEqual(config['day_temp'], config['night_temp'])
        self.assertGreater(config['day_temp'], 2200)
        self.assertLess(config['day_temp'], 6500)
        self.assertFalse(self.config.exists())

    def test_timezone_schedule_handles_dst_and_missing_zone(self):
        zonefile = self.zoneinfo / 'America/Los_Angeles'
        self.localtime.symlink_to(zonefile)
        zone, coords = self.night.location(self.localtime, self.table)
        self.assertEqual(zone, 'America/Los_Angeles')
        self.assertIsNotNone(coords)
        before = datetime(2026, 3, 8, 9, 59, tzinfo=timezone.utc)
        after = datetime(2026, 3, 8, 10, 1, tzinfo=timezone.utc)
        with zonefile.open('rb') as source:
            tz = self.night.ZoneInfo.from_file(source)
        self.assertEqual(before.astimezone(tz).hour, 1)
        self.assertEqual(after.astimezone(tz).hour, 3)
        schedule = self.night.Schedule(self.localtime, self.table)
        schedule.current(datetime(2026, 3, 7, 16, tzinfo=timezone.utc))
        winter_rise = schedule.events[0].astimezone(tz)
        self.assertEqual(schedule.current(before), (False, 'Schedule follows local sunrise and sunset.'))
        self.assertEqual(schedule.current(after), (False, 'Schedule follows local sunrise and sunset.'))
        summer_rise = schedule.events[0].astimezone(tz)
        local_shift = (summer_rise.replace(tzinfo=None) - winter_rise.replace(tzinfo=None)).total_seconds() - 86400
        self.assertTrue(50 * 60 < local_shift < 70 * 60)
        self.assertTrue(schedule.current(datetime(2026, 3, 8, 16, tzinfo=timezone.utc))[0])
        self.table.write_text('')
        fallback = self.night.Schedule(self.localtime, self.table)
        self.assertFalse(fallback.current(datetime(2026, 3, 7, 14, 30, tzinfo=timezone.utc))[0])
        self.assertTrue(fallback.current(datetime(2026, 3, 8, 14, 30, tzinfo=timezone.utc))[0])
        self.localtime.unlink()
        self.assertIn('07:00', self.display.status()['message'])
        self.assertIn('19:00', self.display.status()['message'])

    def test_preview_reverts_without_the_editor(self):
        self.display.tick(outputs=(('eDP-1', True),))
        self.display.preview({**self.night.DEFAULT, 'night_kelvin': 3000})
        self.assertEqual(self.events[-1][2]['night_temp'], 3000)
        self.now += 16
        self.display.tick(outputs=(('eDP-1', True),))
        self.assertEqual(self.events[-1][2]['night_temp'], self.night.DEFAULT['night_kelvin'])
        self.assertFalse(self.config.exists())
        self.assertEqual(self.display.status()['night'], self.night.DEFAULT)

    def test_resume_and_hotplug_reapply_without_a_second_gamma_owner(self):
        internal = (('eDP-1', True),)
        for outputs, resumed in [(internal, False), (internal, True),
                                 (internal + (('HDMI-A-1', True),), False)]:
            self.display.tick(outputs=outputs, resumed=resumed)
            self.assertEqual(list(self.active), ['sunsetr'])
        self.assertEqual([event[0] for event in self.events], ['start', 'stop', 'start', 'stop', 'start'])

    def test_disabling_night_light_and_closing_the_session_reset_after_releasing_sunsetr(self):
        self.display.tick(outputs=(('eDP-1', True),))
        preview = self.display.preview({**self.night.DEFAULT, 'enabled': False})
        self.assertEqual(self.events[-2:], [('stop', 'sunsetr'), ('identity',)])
        self.display.resolve(preview['token'], keep=False)
        self.assertIn('sunsetr', self.active)
        self.display.close()
        self.assertEqual(self.events[-2:], [('stop', 'sunsetr'), ('identity',)])
        self.display.close()
        self.assertEqual(self.events.count(('identity',)), 2)

    def test_finish_returns_promptly_when_the_display_service_does_not_reply(self):
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(self.root / 'wros-night-light-wayland-1.sock'))
            server.listen(1)
            server.settimeout(3)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(self.root), WAYLAND_DISPLAY='wayland-1',
                       SWAYSOCK=str(self.root / 'sway.sock'))
            with subprocess.Popen([sys.executable, '-I', str(ROOT / 'os/scripts/wros-night-light'),
                                   '--finish'], env=env, stderr=subprocess.PIPE, text=True) as client:
                try:
                    connection, _ = server.accept()
                    with connection, connection.makefile('rb') as request:
                        connection.settimeout(1)
                        self.assertEqual(request.readline(), b'["finish"]\n')
                        # The service may be stalled in a request to the compositor.
                        _, log = client.communicate(timeout=3)
                finally:
                    client.kill()
            self.assertEqual(client.returncode, 0)
            self.assertIn('could not confirm gamma restore at sign-out: timed out', log)

    def test_wluma_off_by_default_and_webcam_requires_its_own_control(self):
        self.display.tick(outputs=(('eDP-1', True),))
        self.assertNotIn('wluma', self.active)
        self.display.automatic(enabled=True, webcam=False)
        self.assertNotIn('wluma', self.active)
        self.display.automatic(enabled=True, webcam=True)
        config = self.events[-1][2]
        self.assertIn('[als.webcam]\nvideo = 3', config)
        self.assertIn('capturer = "none"', config)
        self.assertIn(str(self.proxy).replace('\\', '\\\\'), config)
        self.display.automatic(enabled=True, webcam=False)
        self.assertNotIn('wluma', self.active)
        self.display.automatic(enabled=False, webcam=False)
        self.assertNotIn('wluma', self.active)

    def test_screen_content_works_without_training_or_a_camera(self):
        self.display.tick(outputs=(('eDP-1', True),))
        self.video = None
        self.display.automatic(enabled=True, webcam=False)
        brightness = self.device / 'brightness'
        self.luma, self.now = 1.0, 105.0
        self.display.tick()
        self.assertEqual(int(brightness.read_text()), 65)
        self.display.manual('55%')
        self.assertEqual(int(brightness.read_text()), 55)
        self.luma, self.now = 0.0, 110.0
        self.display.tick()
        self.assertEqual(int(brightness.read_text()), 38)
        self.assertNotIn('wluma', self.active)

    def test_manual_brightness_is_mirrored_for_wluma_and_wins_over_pending_writes(self):
        self.display.tick(outputs=(('eDP-1', True),))
        self.display.automatic(enabled=True, webcam=True)
        brightness = self.device / 'brightness'
        proposed = self.proxy / 'brightness'
        offset = 1000  # The stand-in's numbers are the real ones plus 10 to the digits in the maximum.
        proposed.write_text(f'{offset + 60}\n')
        self.display.tick()
        self.assertEqual(int(brightness.read_text()), 60)
        brightness.write_text('70\n')  # Another brightnessctl client or a physical key.
        proposed.write_text(f'{offset + 35}\n')
        self.display.tick()
        self.assertEqual(int(brightness.read_text()), 70)
        self.assertEqual(int(proposed.read_text()), offset + 70)
        self.display.manual('55%')
        self.assertEqual(int(proposed.read_text()), offset + 55)
        self.assertIn('wluma', self.active)
        proposed.write_text(f'{offset + 1}\n')
        self.display.tick()
        self.assertEqual(int(brightness.read_text()), 5)

    def test_webcam_failure_falls_back_to_screen_and_resume_can_retry_camera(self):
        self.display.tick(outputs=(('eDP-1', True),))
        self.display.automatic(enabled=True, webcam=True)
        self.display.failed.add('wluma')
        self.display.tick()
        self.assertNotIn('wluma', self.active)
        self.assertIn('Webcam unavailable', self.display.status()['message'])
        self.luma, self.now = 1.0, 105
        self.display.tick()
        self.assertEqual(int((self.device / 'brightness').read_text()), 65)
        self.display.tick(resumed=True)
        self.assertIn('wluma', self.active)
        self.assertEqual(int((self.proxy / 'brightness').read_text()), 1065)
        self.assertNotIn('Webcam unavailable', self.display.status()['message'])

    def wluma_writes(self, value):
        # wluma opens the brightness file once for reading and writing, writes the number over
        # the first characters and seeks back. It never truncates (it expects a kernel file).
        with (self.proxy / 'brightness').open('r+') as stand_in:
            stand_in.write(str(value))

    def test_a_shorter_number_from_wluma_cannot_leave_digits_behind_and_jump_to_full_brightness(self):
        (self.device / 'brightness').write_text('14400\n')
        (self.device / 'max_brightness').write_text('96000\n')
        self.display.tick(outputs=(('eDP-1', True),))
        self.display.automatic(enabled=True, webcam=True)
        offset = int((self.proxy / 'max_brightness').read_text()) - 96000
        real = self.device / 'brightness'
        # wluma fades the backlight down to a dark room's level, passing through four digits.
        for level in (13200, 10200, 9800, 9000, 7400, 4800):
            self.wluma_writes(offset + level)
            self.display.tick()
            self.assertEqual(int(real.read_text()), level, f'after wluma wrote {level}')

    def test_a_first_camera_start_gives_every_room_light_a_starting_brightness(self):
        (self.device / 'max_brightness').write_text('96000\n')
        (self.device / 'brightness').write_text('14400\n')
        self.display.tick(outputs=(('eDP-1', True),))
        self.display.automatic(enabled=True, webcam=True)
        offset = int((self.proxy / 'max_brightness').read_text()) - 96000
        data = (self.root / 'data' / 'eDP-1-proxy.yaml').read_text()
        self.assertIn('output_name: eDP-1-proxy\n', data)
        levels = {}
        for entry in data.split('- lux: ')[1:]:
            lux, luma, brightness = entry.replace('  luma: ', '').replace('  brightness: ', '').split()
            self.assertEqual(luma, '0')
            levels[lux] = int(brightness) - offset
        self.assertEqual(list(levels), ['dark', 'dim', 'normal', 'bright'])
        self.assertEqual(sorted(levels.values()), list(levels.values()))
        self.assertGreaterEqual(min(levels.values()), 96000 // 20)
        self.assertLessEqual(max(levels.values()), 96000)
        config = self.events[-1][2]
        self.assertIn('name = "eDP-1-proxy"', config)
        self.assertIn(f'min_brightness = {offset + 1}', config)

    def test_what_wluma_has_learned_is_never_replaced_by_the_starting_brightness(self):
        folder = self.root / 'data'
        folder.mkdir()
        learned = 'output_name: eDP-1-proxy\nentries: []\n'
        (folder / 'eDP-1-proxy.yaml').write_text(learned)
        self.display.tick(outputs=(('eDP-1', True),))
        self.display.automatic(enabled=True, webcam=True)
        self.assertEqual((folder / 'eDP-1-proxy.yaml').read_text(), learned)

    def test_a_failed_first_write_leaves_no_partial_data_and_the_camera_still_starts(self):
        folder = self.root / 'data'
        real_link = os.link
        def fail(*args):
            raise OSError(28, 'No space left on device')
        os.link = fail
        try:
            self.display.tick(outputs=(('eDP-1', True),))
            self.display.automatic(enabled=True, webcam=True)
        finally:
            os.link = real_link
        self.assertEqual(list(folder.iterdir()), [])  # nothing counts as learned data
        self.assertIn('wluma', self.active)  # the camera still runs
        self.display.automatic(enabled=False, webcam=False)
        self.display.automatic(enabled=True, webcam=True)
        self.assertTrue((folder / 'eDP-1-proxy.yaml').exists())  # the next camera start tries again

    def test_small_rgb_sample_reads_only_pixel_luminance(self):
        self.assertEqual(self.night.frame_luma(b'P6\n1 1\n255\n\xff\xff\xff'), 1.0)
        self.assertEqual(self.night.frame_luma(b'P6\n1 1\n255\n\0\0\0'), 0.0)
        self.assertAlmostEqual(self.night.frame_luma(b'P6\n1 1\n255\n\xff\0\0'), 0.299)
        with self.assertRaises(ValueError):
            self.night.frame_luma(b'P6\n2 1\n255\n\0\0\0')


def snapshot():
    values = (0, 10000, 30000, 65535, 0, 11000, 32000, 60000, 0, 12000, 33000, 58000)
    return b'WrOSGM1\0' + struct.pack('<I7I12H', 1, 0, 100, 640, 480, 4, 11, 12, *values)


class FakeHardware:
    def __init__(self, events):
        self.events, self.current = events, snapshot()
        self.failed_apply = self.unavailable = False
        self.missing_captures = 0  # captures that fail before the driver shows the display

    def capture(self):
        self.events.append('capture')
        if self.unavailable:
            raise RuntimeError('display driver unsupported')
        if self.missing_captures:
            self.missing_captures -= 1
            raise RuntimeError('No active supported DRM display is available')
        return self.current

    def apply(self, data):
        module.decode(data)
        self.events.append('apply')
        if self.failed_apply:
            self.failed_apply = False
            self.current = data
            raise RuntimeError('fixture incomplete hardware restoration')
        self.current = data


class DisplayTransactions(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='wros-display-state-')
        self.root = Path(self.temporary.name)
        self.events, self.now = [], 100.0
        self.hardware = FakeHardware(self.events)
        self.fail_start = self.fail_stop = False

        def runner(arguments):
            verb = arguments[1]
            self.events.append(verb)
            if (verb == 'restart' and self.fail_start) or (verb == 'stop' and self.fail_stop):
                raise subprocess.CalledProcessError(1, arguments)

        self.on_sleep = None

        def sleeper(seconds):
            self.events.append('sleep')
            self.now += seconds
            if self.on_sleep:
                self.on_sleep(self.events.count('sleep'))

        self.sysfs = self.root / 'sys'
        self.console('i915drmfb')
        self.manager = module.Manager(self.root / 'etc/display.json', self.root / 'run',
                                      self.hardware, runner, lambda: self.now, owner=42, sleeper=sleeper,
                                      sysfs=self.sysfs)

    def console(self, name):
        fb = self.sysfs / 'class/graphics/fb0'
        if name is None:
            if (fb / 'name').exists():
                (fb / 'name').unlink()
            return
        fb.mkdir(parents=True, exist_ok=True)
        (fb / 'name').write_text(name + '\n')

    def tearDown(self):
        self.temporary.cleanup()

    def preview(self, kelvin=2200, strength=100, enabled=True):
        return self.manager.preview(enabled, kelvin, strength)['token']

    def confirm(self, token):
        return self.manager.resolve(token, True)

    def test_timer_is_armed_before_real_state_changes_and_cancel_restores_exact_calibration(self):
        before = self.hardware.current
        token = self.preview()
        self.assertLess(self.events.index('restart'), self.events.index('apply'))
        self.assertNotEqual(self.hardware.current, before)
        self.assertFalse(self.manager.config.exists())
        self.manager.resolve(token, False)
        self.assertEqual(self.hardware.current, before)
        self.assertFalse(self.manager.pending.exists())

    def test_temperature_strength_and_disable_preserve_original_curves_without_compounding(self):
        before = self.hardware.current
        self.assertEqual(module.transform(before, module.preference(True, 6500, 100)), before)
        self.assertEqual(module.transform(before, module.preference(True, 1000, 0)), before)
        self.assertEqual(module.transform(before, module.preference(False, 1000, 100)), before)
        red, green, blue = module.factors(2200, 100)
        self.assertEqual(red, 1)
        self.assertLess(blue, green)
        self.assertLess(green, 1)
        self.confirm(self.preview(2200))
        self.confirm(self.preview(1800))
        self.assertEqual(self.hardware.current, module.transform(before, module.preference(True, 1800, 100)))
        self.assertEqual(module.decode(self.hardware.current)[0][1][:4], module.decode(before)[0][1][:4])

    def test_expired_and_wrong_user_confirmations_cannot_commit(self):
        token = self.preview()
        self.manager.owner = 43
        with self.assertRaises(PermissionError):
            self.confirm(token)
        self.assertTrue(self.manager.pending.exists())
        self.manager.owner = 42
        self.now = 116
        with self.assertRaisesRegex(ValueError, 'expired'):
            self.confirm(token)
        self.assertEqual(self.hardware.current, snapshot())
        self.assertFalse(self.manager.config.exists())

    def test_confirm_is_durable_and_a_late_timer_never_reverts_it(self):
        token = self.preview()
        pending = self.manager.pending.read_bytes()
        restore = self.manager.restore.read_bytes()
        self.confirm(token)
        wanted = self.hardware.current
        # Crash boundary after durable config rename but before pending unlink.
        module.atomic(self.manager.pending, pending)
        module.atomic(self.manager.restore, restore)
        applied = self.events.count('apply')
        self.manager.rollback()
        self.assertEqual(self.events.count('apply'), applied)
        self.assertEqual(self.hardware.current, wanted)
        self.assertEqual(self.manager.saved()['generation'], token)

    def test_failed_timer_arm_never_changes_colors(self):
        self.fail_start = True
        with self.assertRaises(subprocess.CalledProcessError):
            self.preview()
        self.assertNotIn('apply', self.events)
        self.assertEqual(self.hardware.current, snapshot())
        self.assertFalse(self.manager.pending.exists())

    def test_incomplete_hardware_failure_keeps_independent_recovery_state(self):
        self.hardware.failed_apply = True
        with self.assertRaisesRegex(RuntimeError, 'incomplete'):
            self.preview()
        self.assertTrue(self.manager.pending.exists())
        self.assertTrue(self.manager.restore.exists())
        self.assertIn('restart', self.events)
        self.manager.rollback()
        self.assertEqual(self.hardware.current, snapshot())

    def test_missing_driver_is_unavailable_and_creates_no_preview(self):
        self.hardware.unavailable = True
        self.assertFalse(self.manager.status()['available'])
        with self.assertRaisesRegex(RuntimeError, 'unsupported'):
            self.preview()
        self.assertFalse(self.manager.pending.exists())
        self.assertNotIn('apply', self.events)

    def test_off_preview_cancel_and_commit_restore_the_exact_original(self):
        self.confirm(self.preview())
        warm = self.hardware.current
        token = self.preview(enabled=False)
        self.assertEqual(self.hardware.current, snapshot())
        self.manager.resolve(token, False)
        self.assertEqual(self.hardware.current, warm)
        self.confirm(self.preview(enabled=False))
        self.assertEqual(self.hardware.current, snapshot())
        self.assertFalse(self.manager.saved()['enabled'])
        self.assertFalse(self.manager.baseline.exists())

    def test_future_config_is_preserved_and_does_not_block_physical_preview_rollback(self):
        future = b'{"version":99,"future":"preserved"}\n'
        module.atomic(self.manager.config, future)
        with self.assertRaises(ValueError):
            self.preview()
        self.assertEqual(self.events, [])
        self.manager.config.unlink()
        token = self.preview()
        module.atomic(self.manager.config, future)
        with self.assertRaisesRegex(ValueError, 'changed externally'):
            self.confirm(token)
        self.manager.rollback()
        self.assertEqual(self.hardware.current, snapshot())
        self.assertEqual(self.manager.config.read_bytes(), future)

    def test_external_color_changes_and_preference_changes_are_not_overwritten(self):
        self.confirm(self.preview())
        external = module.transform(snapshot(), module.preference(True, 3500, 30))
        self.hardware.current = external
        before = self.events.count('apply')
        with self.assertRaisesRegex(ValueError, 'changed externally'):
            self.preview(1800)
        self.assertEqual(self.hardware.current, external)
        self.assertEqual(self.events.count('apply'), before)

    def test_invalid_choices_and_state_are_rejected_before_color_io(self):
        for args in ((True, 999, 100), (True, 6501, 100), (True, 2200, -1),
                     (True, 2200, 101), (True, 2200.0, 50), ('on', 2200, 50), (True, 2200, True)):
            with self.subTest(args=args), self.assertRaises(ValueError):
                self.manager.preview(*args)
        self.assertEqual(self.events, [])
        self.manager.runtime.mkdir()
        self.manager.baseline.symlink_to(self.root / 'missing')
        with self.assertRaises(ValueError):
            self.preview()
        self.assertNotIn('apply', self.events)

    def test_boot_reapplies_only_confirmed_preferences_and_retains_recovery_on_failure(self):
        saved = {'version': 1, **module.preference(True, 2200, 100), 'generation': 'a' * 32}
        module.json_write(self.manager.config, saved)
        self.hardware.failed_apply = True
        with self.assertRaises(RuntimeError):
            self.manager.boot()
        self.assertTrue(self.manager.pending.exists())
        self.manager.rollback()
        self.assertEqual(self.hardware.current, snapshot())
        self.assertEqual(self.manager.saved(), saved)
        self.assertFalse(self.manager.status()['applied'])
        self.manager.boot()
        self.assertEqual(self.hardware.current, module.transform(snapshot(), saved))
        self.assertFalse(self.manager.pending.exists())

    def test_boot_waits_for_a_graphics_driver_that_loads_after_the_unit_starts(self):
        # The HP laptop's i915 is not in the initramfs: its screen appeared 2.6 s after this ran.
        self.hardware.missing_captures = 6
        self.assertEqual(self.manager.wait_for_display(), snapshot())
        self.assertEqual(self.events.count('sleep'), 6)
        self.assertNotIn('apply', self.events)
        self.assertFalse(self.manager.runtime.exists())  # read-only until the display is there

    def test_boot_leaves_the_display_alone_until_the_graphics_driver_owns_the_console(self):
        # Seen on the laptop: capturing takes the display over for a moment; doing it again and
        # again while i915 took the console over from the firmware left the screen black until
        # a switch to another console. Nothing may touch the display before the takeover ends.
        self.console('EFI VGA')
        def takeover(sleeps):
            if sleeps == 3:
                self.console(None)          # the firmware console is gone, the driver is loading
            if sleeps == 6:
                self.console('i915drmfb')   # the driver's console is up
        self.on_sleep = takeover
        self.assertEqual(self.manager.wait_for_display(), snapshot())
        self.assertEqual(self.events, ['sleep'] * 6 + ['capture'])

    def test_a_basic_firmware_driver_console_is_not_the_takeover_either(self):
        self.console('simpledrmdrmfb')
        self.on_sleep = lambda sleeps: sleeps == 2 and self.console('amdgpudrmfb')
        self.manager.wait_for_display()
        self.assertEqual(self.events, ['sleep'] * 2 + ['capture'])

    def test_without_any_graphics_console_the_wait_ends_and_capture_decides(self):
        self.console(None)
        start = self.now
        self.assertEqual(self.manager.wait_for_display(), snapshot())
        self.assertEqual(self.events[-1], 'capture')
        self.assertEqual(self.events.count('capture'), 1)
        self.assertGreaterEqual(self.now - start, module.BOOT_WAIT)

    def test_boot_gives_up_with_the_reason_once_the_wait_is_over(self):
        self.hardware.missing_captures = 10 ** 6
        start = self.now
        with self.assertRaisesRegex(RuntimeError, 'No active supported DRM display'):
            self.manager.wait_for_display()
        self.assertGreaterEqual(self.now - start, module.BOOT_WAIT)
        self.assertLess(self.now - start, module.BOOT_WAIT + 1)

    def test_boot_unit_waits_without_holding_up_the_login_screen(self):
        unit = (ROOT / 'os/systemd/wros-display.service').read_text(encoding='utf-8')
        self.assertNotIn('greetd.service', unit)
        self.assertNotIn('getty@tty1.service', unit)
        timeout = int(next(line for line in unit.splitlines()
                           if line.startswith('TimeoutStartSec=')).split('=')[1].rstrip('s'))
        self.assertGreaterEqual(timeout, module.BOOT_WAIT + 10)

    def test_timer_stop_failure_cannot_undo_a_durable_commit(self):
        token = self.preview()
        self.fail_stop = True
        self.confirm(token)
        before = self.hardware.current
        self.manager.rollback()
        self.assertEqual(self.hardware.current, before)
        self.assertEqual(self.manager.saved()['generation'], token)
