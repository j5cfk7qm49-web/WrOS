"""The login session launcher (os/scripts/wros-session): console or graphical, and the fallback.

Nothing here starts sway or Grimoire: running and exec'ing go through recording fakes.
"""
import importlib.machinery
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
session = importlib.machinery.SourceFileLoader('wros_session', str(ROOT / 'os/scripts/wros-session')).load_module()


class Exec(Exception):
    """The fake execve: the launcher never comes back from it."""


class Machine:
    """A writer's home, /run and /etc under one temporary folder, with recording fakes."""

    def __init__(self, temp, *, installed=True, choice=None, draws=True):
        self.temp = Path(temp)
        self.home = self.temp / 'home'
        self.runtime = self.temp / 'run/user/1000'
        self.runtime.mkdir(parents=True)
        self.etc = self.temp / 'etc'
        self.etc.mkdir()
        self.cmdline = self.temp / 'cmdline'
        self.cmdline.write_text('BOOT_IMAGE=/vmlinuz root=UUID=x ro quiet\n')
        self.flag = self.temp / 'run/wros-session/console'
        self.installed, self.draws = installed, draws
        self.runs, self.execs = [], []
        if choice:
            self.write(self.home / '.config/wros/session.json', {'version': 1, 'session': choice})

    @staticmethod
    def write(path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value) if not isinstance(value, str) else value)

    def exists(self, path):
        if path in (session.SWAY, session.SWAY_WRITING_CONFIG, session.WAYLAND_EGL):
            return self.installed
        return Path(path).exists()

    def run(self, argv, *, env, stdin, check):
        self.runs.append((list(argv), dict(env)))
        if self.draws:
            Path(env['WROS_READY_FILE']).touch()

    def execve(self, path, argv, env):
        self.execs.append((path, list(argv), dict(env)))
        raise Exec

    def launcher(self, environ=None):
        return session.Launcher(environ or {'HOME': str(self.home), 'PATH': '/usr/bin'}, self.home, 1000,
                                self.runtime, exists=self.exists, run=self.run, execve=self.execve,
                                cmdline=self.cmdline, console_flag=self.flag,
                                keyboard=self.etc / 'wros/keyboard.json',
                                debian_keyboard=self.etc / 'default/keyboard')

    def start(self, environ=None):
        try:
            return self.launcher(environ).start()
        except Exec:
            return 'exec'

    def failures(self):
        path = self.home / '.local/state/wros/session.json'
        return json.loads(path.read_text())['failures'] if path.exists() else 0

    def notice(self):
        return self.execs[-1][2].get('WROS_SESSION_NOTICE')


class Launcher(unittest.TestCase):
    def test_wgpu_without_wayland_egl_opens_the_native_session_and_says_why(self):
        # rc12 shipped without libwayland-egl1: the window panicked before its first screen.
        m = self.machine()
        m.write(m.home / '.config/wros/session.json', {'session': 'graphical', 'backend': 'wgpu'})
        m.exists = lambda path: path == session.SWAY or (path != session.WAYLAND_EGL and Path(path).exists())
        self.assertEqual(m.start(), 'exec')
        path, _, env = m.execs[-1]
        self.assertEqual(path, session.GRIMOIRE)
        self.assertEqual(env['WROS_SESSION'], 'drm')
        self.assertIn('window', env['WROS_SESSION_NOTICE'])
        self.assertEqual(m.runs, [])

    def test_failure_counts_belong_to_the_selected_compositor_backend(self):
        m = self.machine(draws=False)
        m.start()
        m.start()
        self.assertEqual(m.failures(), 2)
        m.write(m.home / '.config/wros/session.json', {'session': 'graphical', 'backend': 'wgpu'})
        m.draws = True
        self.assertEqual(m.start(), 0)
        self.assertEqual(m.runs[-1][1]['WROS_SESSION'], 'wgpu')

    def machine(self, **kwargs):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        return Machine(temp.name, **kwargs)

    def test_an_explicit_console_choice_is_respected(self):
        for kwargs in ({'choice': 'console'},):
            with self.subTest(**kwargs):
                m = self.machine(**kwargs)
                self.assertEqual(m.start(), 'exec')
                self.assertEqual(m.runs, [])
                path, argv, env = m.execs[-1]
                self.assertEqual((path, argv), ('/usr/bin/grimoire', ['/usr/bin/grimoire']))
                self.assertEqual((env['TERM'], env['WROS_SESSION'], env['WROS_OS']), ('linux', 'console', '1'))
                self.assertIsNone(m.notice())

    def test_fresh_and_upgraded_writers_start_wayland(self):
        for backend in (None, 'drm', 'foot'):
            for live in (False, True):
                with self.subTest(backend=backend, live=live):
                    m = self.machine(choice=None)
                    original_exists = m.exists
                    m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG) or original_exists(path)
                    if backend is not None:
                        m.write(m.home / '.config/wros/session.json',
                                {'version': 1, 'session': 'graphical', 'backend': backend})
                    self.assertEqual(m.start({'WROS_LIVE_SESSION': '1'} if live else None), 0)
                    self.assertEqual(m.execs, [])
                    self.assertEqual(m.runs[-1][0][0], session.SWAY)
                    self.assertEqual(m.runs[-1][1]['WROS_SESSION'], 'wayland')

    def test_saved_foot_session_starts_the_graphical_desk(self):
        for saved in (
            {'version': 1, 'session': 'graphical', 'backend': 'foot'},
            {'version': 1, 'backend': 'foot'},
            {'version': 1, 'session': 'foot'},
        ):
            with self.subTest(saved=saved):
                m = self.machine(choice=None)
                original_exists = m.exists
                m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG) or original_exists(path)
                m.write(m.home / '.config/wros/session.json', saved)
                self.assertEqual(m.start(), 0)
                self.assertEqual(m.execs, [])
                self.assertEqual(m.runs[-1][0][0], session.SWAY)
                self.assertEqual(m.runs[-1][1]['WROS_SESSION'], 'wayland')

    def test_explicit_backends_keep_their_renderer(self):
        for backend, expected in (('console', 'console'), ('drm-native', 'drm'),
                                  ('wgpu', 'wgpu')):
            with self.subTest(backend=backend):
                m = self.machine(choice=None)
                original_exists = m.exists
                m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG) or original_exists(path)
                m.write(m.home / '.config/wros/session.json',
                        {'version': 1, 'backend': backend})
                self.assertEqual(m.start(), 'exec' if backend in ('console', 'drm-native') else 0)
                env = m.execs[-1][2] if m.execs else m.runs[-1][1]
                self.assertEqual(env['WROS_SESSION'], expected)
                if m.runs:
                    self.assertEqual(m.runs[-1][0][0], session.SWAY)

    def test_the_graphical_session_runs_sway(self):
        m = self.machine()
        self.assertEqual(m.start(), 0)
        self.assertEqual(m.execs, [])
        argv, env = m.runs[0]
        self.assertEqual(argv, [session.SWAY, '--unsupported-gpu', '--config', session.SWAY_WRITING_CONFIG])
        self.assertEqual(env['WROS_SESSION'], 'wayland')
        self.assertEqual(env['WROS_READY_FILE'], str(m.runtime / 'wros-session-ready'))
        self.assertNotIn('TERM', env)
        self.assertEqual(m.failures(), 0)

    def test_text_start_forces_text_writing_even_without_a_saved_session_choice(self):
        m = self.machine(choice=None)
        m.cmdline.write_text('root=UUID=x wros.unlock=text\n')
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')
        self.assertEqual(m.runs, [])

    def test_a_graphical_session_that_never_draws_falls_back_to_the_console_at_once(self):
        m = self.machine(draws=False)
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(len(m.runs), 1)
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')
        self.assertEqual(m.notice(), session.FAILED_ONCE)
        self.assertEqual(m.failures(), 1)
        # The second failure in a row says so, and the next login stays on the console.
        m.start()
        self.assertEqual(m.notice(), session.FAILED_TWICE)
        self.assertEqual(m.failures(), 2)
        m.runs.clear()
        m.start()
        self.assertEqual(m.runs, [])
        self.assertEqual(m.notice(), session.FAILED_TWICE)

    def test_a_session_that_drew_clears_the_failure_count(self):
        m = self.machine(draws=False)
        m.start()
        m.draws = True
        self.assertEqual(m.start(), 0)
        self.assertEqual(m.failures(), 0)

    def test_a_stale_ready_file_from_an_earlier_login_does_not_count(self):
        m = self.machine(draws=False)
        (m.runtime / 'wros-session-ready').touch()
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.failures(), 1)

    def test_sway_that_cannot_start_falls_back_too(self):
        m = self.machine()

        def broken(argv, **kwargs):
            raise FileNotFoundError(argv[0])
        m.run = broken
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.notice(), session.FAILED_ONCE)

    def test_recovery_or_the_boot_line_can_ask_for_the_console(self):
        m = self.machine()
        m.flag.parent.mkdir(parents=True)
        m.flag.touch()
        self.assertEqual(m.start(), 'exec')
        self.assertEqual((m.runs, m.notice()), ([], session.RECOVERY_CHOSE))
        m.flag.unlink()
        m.cmdline.write_text('BOOT_IMAGE=/vmlinuz ro quiet wros.session=console\n')
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.runs, [])
        # Choosing the console does not count as the graphical session failing.
        self.assertEqual(m.failures(), 0)

    def test_the_login_screen_can_ask_for_the_console_for_one_login(self):
        m = self.machine()
        launcher = session.Launcher({'HOME': str(m.home)}, m.home, 1000, m.runtime, exists=m.exists, run=m.run,
                                    execve=m.execve, cmdline=m.cmdline, console_flag=m.flag, login_console=True)
        with self.assertRaises(Exec):
            launcher.start()
        self.assertEqual((m.runs, m.notice(), m.failures()), ([], None, 0))
        # The writer's own choice is unchanged, so the next login is graphical again.
        self.assertEqual(m.start(), 0)

    def test_no_runtime_folder_means_the_console(self):
        m = self.machine()
        launcher = session.Launcher({'HOME': str(m.home)}, m.home, 1000, None, exists=m.exists, run=m.run,
                                    execve=m.execve, cmdline=m.cmdline, console_flag=m.flag)
        with self.assertRaises(Exec):
            launcher.start()
        self.assertEqual(m.runs, [])

    def test_unreadable_choice_or_count_files_mean_the_console_and_no_count(self):
        m = self.machine(choice=None)
        m.write(m.home / '.config/wros/session.json', '{not json')
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.runs, [])
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')
        m = self.machine(draws=False)
        m.write(m.home / '.local/state/wros/session.json', {'failures': 'lots'})
        m.start()
        self.assertEqual(m.failures(), 1)


    def test_wayland_backend_runs_kiosk_sway_and_checks_ready_file(self):
        import subprocess
        m = self.machine(choice=None)
        m.write(m.home / '.config/wros/session.json', {'version': 1, 'session': 'graphical', 'backend': 'wayland'})
        m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG, session.DISPLAY) or Path(path).exists()
        seen = []
        def run(argv, **kwargs):
            seen.append((list(argv), dict(kwargs.get('env') or {})))
            if argv[0] == session.PKEXEC:
                return subprocess.CompletedProcess(argv, 0)
            self.assertEqual(argv, [session.SWAY, '--unsupported-gpu', '--config', session.SWAY_WRITING_CONFIG])
            self.assertEqual(kwargs['env']['WROS_SESSION'], 'wayland')
            self.assertEqual(kwargs['env']['WROS_NIGHT_LIGHT_HANDOFF'], 'ready')
            self.assertNotIn('WROS_COMPOSITOR_WARMTH', kwargs['env'])
            Path(kwargs['env']['WROS_READY_FILE']).touch()
            return subprocess.CompletedProcess(argv, 0)
        m.run = run
        self.assertEqual(m.start(), 0)
        self.assertEqual(seen[0][0][-1], 'prepare-compositor')
        # Sign-in follows a sway session, so the console's colour table must not be applied.
        self.assertNotIn('finish-compositor', [argv[-1] for argv, _ in seen])
        self.assertEqual(m.failures(), 0)

    def test_console_and_drm_native_sessions_apply_the_console_warmth_before_starting(self):
        import subprocess
        for backend, session_kind in (('console', 'console'), ('drm-native', 'drm')):
            with self.subTest(backend=backend):
                m = self.machine(choice=None)
                m.write(m.home / '.config/wros/session.json', {'version': 1, 'session': 'graphical', 'backend': backend})
                m.exists = lambda path: path == session.DISPLAY or Path(path).exists()
                handoffs = []
                def run(argv, **kwargs):
                    handoffs.append(argv[-1])
                    self.assertEqual(m.execs, [])  # before the app starts
                    return subprocess.CompletedProcess(argv, 0)
                m.run = run
                m.start()
                self.assertEqual(handoffs, ['finish-compositor'])
                self.assertEqual(m.execs[-1][2]['WROS_SESSION'], session_kind)

    def test_failed_wayland_session_applies_the_console_warmth_once_for_the_console(self):
        import subprocess
        m = self.machine(choice=None, draws=False)
        m.write(m.home / '.config/wros/session.json', {'version': 1, 'session': 'graphical', 'backend': 'wayland'})
        m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG, session.DISPLAY) or Path(path).exists()
        handoffs = []
        def run(argv, **kwargs):
            if argv[0] == session.PKEXEC:
                handoffs.append(argv[-1])
            return subprocess.CompletedProcess(argv, 0)
        m.run = run
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(handoffs, ['prepare-compositor', 'finish-compositor'])
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')

    def test_wayland_failure_without_ready_file_falls_back_to_console_and_counts_failure(self):
        m = self.machine(choice=None, draws=False)
        m.write(m.home / '.config/wros/session.json', {'version': 1, 'session': 'graphical', 'backend': 'wayland'})
        m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG) or Path(path).exists()
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')
        self.assertEqual(m.failures(), 1)

    def test_drm_native_diagnostic_selects_drm_even_when_sway_exists(self):
        m = self.machine(choice=None)
        m.write(m.home / '.config/wros/session.json', {'version': 1, 'session': 'graphical', 'backend': 'drm-native'})
        m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG) or Path(path).exists()
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'drm')

    def _wayland_machine(self, *, draws=False):
        m = self.machine(choice=None, draws=draws)
        orig_exists = m.exists
        m.exists = lambda path: path in (session.SWAY, session.SWAY_WRITING_CONFIG) or orig_exists(path)
        return m

    def test_wayland_first_and_second_startup_failures_latch_to_console(self):
        m = self._wayland_machine(draws=False)
        # First failure: FAILED_ONCE and count=1
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.failures(), 1)
        self.assertEqual(m.notice(), session.FAILED_ONCE)
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')
        # Second failure: FAILED_TWICE and count=2 (latched)
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(m.failures(), 2)
        self.assertEqual(m.notice(), session.FAILED_TWICE)
        # Third login: skips sway entirely and opens console with FAILED_TWICE
        runs_before = len(m.runs)
        self.assertEqual(m.start(), 'exec')
        self.assertEqual(len(m.runs), runs_before)
        self.assertEqual(m.notice(), session.FAILED_TWICE)

    def test_wayland_hung_sway_startup_times_out_terminates_and_falls_back(self):
        m = self._wayland_machine(draws=False)
        clock = [0.0]

        class HungProc:
            terminated = False
            killed = False
            def poll(self):
                return None
            def terminate(self):
                self.terminated = True
            def kill(self):
                self.killed = True
            def wait(self, timeout=None):
                return -15

        proc = HungProc()
        launcher = session.Launcher(
            {'HOME': str(m.home), 'PATH': '/usr/bin'}, m.home, 1000, m.runtime,
            exists=m.exists, run=m.run, execve=m.execve, cmdline=m.cmdline,
            console_flag=m.flag, keyboard=m.etc / 'wros/keyboard.json',
            debian_keyboard=m.etc / 'default/keyboard',
            popen=lambda argv, env, stdin: proc,
            startup_timeout=0.5, poll_interval=0.2,
            monotonic=lambda: clock[0],
            sleep=lambda dt: clock.__setitem__(0, clock[0] + dt),
        )
        with self.assertRaises(Exec):
            launcher.start()
        self.assertTrue(proc.terminated)
        self.assertEqual(m.failures(), 1)
        self.assertEqual(m.notice(), session.FAILED_ONCE)

    def test_live_session_defaults_to_wayland_when_sway_is_enabled(self):
        m = self._wayland_machine(draws=True)
        self.assertEqual(m.start({'HOME': str(m.home), 'PATH': '/usr/bin', 'WROS_LIVE_SESSION': '1'}), 0)
        self.assertEqual(m.execs, [])
        argv, env = m.runs[-1]
        self.assertEqual(argv, [session.SWAY, '--unsupported-gpu', '--config', session.SWAY_WRITING_CONFIG])
        self.assertEqual(env['WROS_SESSION'], 'wayland')
        self.assertEqual(env['WROS_LIVE_SESSION'], '1')

    def test_live_session_uses_console_when_wayland_is_unavailable(self):
        m = self.machine(choice=None, installed=False)
        self.assertEqual(m.start({'HOME': str(m.home), 'PATH': '/usr/bin', 'WROS_LIVE_SESSION': '1'}), 'exec')
        self.assertEqual(m.runs, [])
        self.assertEqual(m.execs[-1][2]['WROS_SESSION'], 'console')
        self.assertEqual(m.execs[-1][2]['WROS_LIVE_SESSION'], '1')

    def test_wayland_mid_session_crash_after_ready_returns_to_greetd_without_second_editor(self):
        m = self._wayland_machine(draws=True)

        class CrashedAfterReadyProc:
            def __init__(self, ready_path):
                Path(ready_path).touch()
            def poll(self):
                return None
            def wait(self, timeout=None):
                return -9

        launcher = session.Launcher(
            {'HOME': str(m.home), 'PATH': '/usr/bin'}, m.home, 1000, m.runtime,
            exists=m.exists, run=m.run, execve=m.execve, cmdline=m.cmdline,
            console_flag=m.flag, keyboard=m.etc / 'wros/keyboard.json',
            debian_keyboard=m.etc / 'default/keyboard',
            popen=lambda argv, env, stdin: CrashedAfterReadyProc(env['WROS_READY_FILE']),
        )
        self.assertEqual(launcher.start(), 0)
        self.assertEqual(m.execs, [])
        self.assertEqual(m.failures(), 0)


class Keyboard(unittest.TestCase):
    def xkb(self, keyboard=None, debian=None):
        with tempfile.TemporaryDirectory() as temp:
            k, d = Path(temp, 'keyboard.json'), Path(temp, 'keyboard')
            if keyboard is not None:
                k.write_text(json.dumps(keyboard))
            if debian is not None:
                d.write_text(debian)
            return session.xkb_environment(k, d)

    def test_the_layout_chosen_in_wros_is_the_one_sway_uses(self):
        for layout, variant in (('colemak', 'colemak'), ('colemak-dh-ansi', 'colemak_dh'),
                                ('colemak-dh-iso', 'colemak_dh_iso')):
            env = self.xkb({'version': 1, 'layout': layout, 'generation': 'abc'})
            self.assertEqual(env, {'XKB_DEFAULT_LAYOUT': 'us', 'XKB_DEFAULT_VARIANT': variant})
        self.assertEqual(self.xkb({'version': 1, 'layout': 'qwerty', 'generation': 'installer'}),
                         {'XKB_DEFAULT_LAYOUT': 'us'})

    def test_before_a_choice_debians_installer_layout_is_kept(self):
        debian = 'XKBMODEL="pc105"\nXKBLAYOUT="de"\nXKBVARIANT="nodeadkeys"\nXKBOPTIONS=""\nBACKSPACE="guess"\n'
        env = self.xkb({'version': 1, 'layout': 'qwerty', 'generation': 'initial'}, debian)
        self.assertEqual(env, {'XKB_DEFAULT_MODEL': 'pc105', 'XKB_DEFAULT_LAYOUT': 'de',
                               'XKB_DEFAULT_VARIANT': 'nodeadkeys'})
        self.assertEqual(self.xkb(None, 'XKBLAYOUT=us\nXKBVARIANT=colemak\n'),
                         {'XKB_DEFAULT_LAYOUT': 'us', 'XKB_DEFAULT_VARIANT': 'colemak'})

    def test_odd_debian_values_fall_back_to_us(self):
        for debian in ('XKBLAYOUT="us;reboot"\n', 'XKBLAYOUT=us\nXKBLAYOUT=de\n', 'XKBVARIANT=colemak\n', ''):
            with self.subTest(debian=debian):
                self.assertEqual(self.xkb(None, debian), {'XKB_DEFAULT_LAYOUT': 'us'})

    def test_the_graphical_session_gets_the_layout(self):
        with tempfile.TemporaryDirectory() as temp:
            m = Machine(temp)
            m.write(m.etc / 'wros/keyboard.json', {'version': 1, 'layout': 'colemak', 'generation': 'x'})
            m.start()
            env = m.runs[0][1]
            self.assertEqual((env['XKB_DEFAULT_LAYOUT'], env['XKB_DEFAULT_VARIANT']), ('us', 'colemak'))

if __name__ == '__main__':
    unittest.main()
