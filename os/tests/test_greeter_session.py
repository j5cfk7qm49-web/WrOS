"""Unit tests for nixos/scripts/wros-greeter-session startup timeout, VT reset, and fallback."""
import importlib.machinery
import importlib.util
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'nixos/scripts/wros-greeter-session'


def load_module():
    loader = importlib.machinery.SourceFileLoader('wros_greeter_session', str(SCRIPT))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class ExecCalled(Exception):
    pass


class FakeProc:
    def __init__(self, *, polls, returncode=0, on_start=None):
        self._polls = list(polls)
        self.returncode = returncode
        self.terminated = False
        self.killed = False
        if on_start:
            on_start()

    def poll(self):
        if self._polls:
            return self._polls.pop(0)
        return self.returncode

    def wait(self, timeout=None):
        return self.returncode

    def terminate(self):
        self.terminated = True

    def kill(self):
        self.killed = True


class GreeterSessionTests(unittest.TestCase):
    def test_cmdline_console_flag_execs_console_greeter_directly(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            cmdline = Path(tmp) / 'cmdline'
            cmdline.write_text('quiet wros.session=console\n')
            execs = []

            def fake_execve(path, argv, env):
                execs.append((path, argv, env))
                raise ExecCalled

            with self.assertRaises(ExecCalled):
                mod.launch(
                    environ={'XDG_RUNTIME_DIR': tmp, 'WAYLAND_DISPLAY': 'wayland-1'},
                    cmdline=cmdline,
                    execve=fake_execve,
                )
            self.assertEqual(execs[0][0], mod.GREETER)
            self.assertNotIn('WAYLAND_DISPLAY', execs[0][2])

    def test_sway_writes_ready_file_and_exits_cleanly_without_fallback(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            cmdline = Path(tmp) / 'cmdline'
            cmdline.write_text('quiet\n')

            def fake_popen(argv, env, stdin):
                Path(env['WROS_GREETER_READY_FILE']).write_text('')
                return FakeProc(polls=[None, 0], returncode=0)

            rc = mod.launch(
                environ={'XDG_RUNTIME_DIR': tmp},
                cmdline=cmdline,
                tty=None,
                popen=fake_popen,
                execve=mock.Mock(side_effect=AssertionError('must not fall back')),
            )
            self.assertEqual(rc, 0)

    def test_early_sway_failure_resets_vt_and_execs_console_greeter(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            cmdline = Path(tmp) / 'cmdline'
            cmdline.write_text('quiet\n')
            execs = []

            def fake_execve(path, argv, env):
                execs.append((path, argv, env))
                raise ExecCalled

            with mock.patch.object(mod, 'restore_console') as vt_mock, \
                 mock.patch.object(mod, '_log'), self.assertRaises(ExecCalled):
                mod.launch(
                    environ={'XDG_RUNTIME_DIR': tmp},
                    cmdline=cmdline,
                    tty=0,
                    popen=lambda argv, env, stdin: FakeProc(polls=[1], returncode=1),
                    execve=fake_execve,
                )
            vt_mock.assert_called_once_with(0)
            self.assertEqual(execs[0][0], mod.GREETER)
            self.assertNotIn('WROS_GREETER_READY_FILE', execs[0][2])
            self.assertNotIn('XDG_SESSION_TYPE', execs[0][2])

    def test_hung_sway_startup_times_out_terminates_sway_resets_vt_and_falls_back(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            cmdline = Path(tmp) / 'cmdline'
            cmdline.write_text('quiet\n')
            execs = []
            procs = []
            clock = [0.0]

            def fake_monotonic():
                return clock[0]

            def fake_sleep(dt):
                clock[0] += dt

            def fake_popen(argv, env, stdin):
                p = FakeProc(polls=[None] * 100, returncode=-15)
                procs.append(p)
                return p

            def fake_execve(path, argv, env):
                execs.append((path, argv, env))
                raise ExecCalled

            with mock.patch.object(mod, 'restore_console') as vt_mock, \
                 mock.patch.object(mod, '_log'), self.assertRaises(ExecCalled):
                mod.launch(
                    environ={'XDG_RUNTIME_DIR': tmp},
                    cmdline=cmdline,
                    tty=0,
                    popen=fake_popen,
                    execve=fake_execve,
                    startup_timeout=0.5,
                    poll_interval=0.2,
                    monotonic=fake_monotonic,
                    sleep=fake_sleep,
                )
            self.assertTrue(procs[0].terminated)
            vt_mock.assert_called_once_with(0)
            self.assertEqual(execs[0][0], mod.GREETER)


if __name__ == '__main__':
    unittest.main()
