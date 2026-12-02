"""Unit tests for nixos/scripts/wros-session-lock supervision and --suspend idempotency."""
from contextlib import redirect_stderr
import importlib.machinery
import importlib.util
from io import StringIO
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'nixos/scripts/wros-session-lock'


def load_module():
    loader = importlib.machinery.SourceFileLoader('wros_session_lock', str(SCRIPT))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class SessionLockTests(unittest.TestCase):
    def _make_proc(self, root, *, swaylock_bin, uid=None, state=b'S',
                   env=b'WAYLAND_DISPLAY=wayland-1\0'):
        if uid is None:
            uid = os.geteuid()
        proc = root / 'proc'
        proc.mkdir(parents=True, exist_ok=True)
        entry = proc / '321'
        entry.mkdir()
        (entry / 'stat').write_bytes(b'321 (swaylock) ' + state + b' 1 321 321 0 -1 0\n')
        (entry / 'status').write_text(f'Uid:\t{uid}\t{uid}\t{uid}\t{uid}\n')
        (entry / 'environ').write_bytes(env)
        (entry / 'exe').symlink_to(swaylock_bin)
        return proc

    def test_suspend_runs_swaylock_f_when_not_already_locked(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cfg = root / 'config'
            cfg.write_text('color=121216\n')
            run_mock = mock.Mock(return_value=mock.Mock(returncode=0))
            with mock.patch.object(mod, 'swaylock_running', return_value=False), \
                 mock.patch.object(mod.subprocess, 'run', run_mock), \
                 mock.patch.dict(os.environ, {'XDG_RUNTIME_DIR': str(root), 'WAYLAND_DISPLAY': 'wayland-1'}), \
                 redirect_stderr(StringIO()) as err:
                rc = mod.run_lock(suspend=True, config=str(cfg))
            self.assertEqual(rc, 0)
            run_mock.assert_called_once()
            self.assertEqual(run_mock.call_args.args[0], [mod.SWAYLOCK, '-f', '--config', str(cfg)])
            self.assertIn('starting swaylock (suspend=1)', err.getvalue())

    def test_suspend_is_noop_when_swaylock_already_active(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run_mock = mock.Mock(side_effect=AssertionError('must not spawn a second swaylock'))
            with mock.patch.object(mod, 'swaylock_running', return_value=True), \
                 mock.patch.object(mod.subprocess, 'run', run_mock), \
                 mock.patch.dict(os.environ, {'XDG_RUNTIME_DIR': str(root), 'WAYLAND_DISPLAY': 'wayland-1'}), \
                 redirect_stderr(StringIO()) as err:
                rc = mod.run_lock(suspend=True, config='')
            self.assertEqual(rc, 0)
            run_mock.assert_not_called()
            self.assertIn('already active', err.getvalue())

    def test_suspend_propagates_failure_when_swaylock_fails(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run_mock = mock.Mock(return_value=mock.Mock(returncode=1))
            with mock.patch.object(mod, 'swaylock_running', return_value=False), \
                 mock.patch.object(mod.subprocess, 'run', run_mock), \
                 mock.patch.dict(os.environ, {'XDG_RUNTIME_DIR': str(root), 'WAYLAND_DISPLAY': 'wayland-1'}), \
                 redirect_stderr(StringIO()) as err:
                rc = mod.run_lock(suspend=True, config='')
            self.assertEqual(rc, 1)
            self.assertIn('failed with status 1', err.getvalue())

    def test_swaylock_running_checks_exact_executable_state_and_display(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            real_bin = root / 'swaylock'
            fake_bin = root / 'fake-swaylock'
            real_bin.touch()
            fake_bin.touch()

            proc_live = self._make_proc(root / 'live', swaylock_bin=real_bin)
            self.assertTrue(mod.swaylock_running(
                proc_root=proc_live, swaylock_bins=(real_bin,), uid=os.geteuid(),
                wayland_display='wayland-1',
            ))

            # Zombie swaylock does not count as active
            proc_zombie = self._make_proc(root / 'zombie', swaylock_bin=real_bin, state=b'Z')
            self.assertFalse(mod.swaylock_running(
                proc_root=proc_zombie, swaylock_bins=(real_bin,), uid=os.geteuid(),
                wayland_display='wayland-1',
            ))

            # Different binary path does not count
            proc_fake = self._make_proc(root / 'fake', swaylock_bin=fake_bin)
            self.assertFalse(mod.swaylock_running(
                proc_root=proc_fake, swaylock_bins=(real_bin,), uid=os.geteuid(),
                wayland_display='wayland-1',
            ))

            # Different WAYLAND_DISPLAY does not count
            self.assertFalse(mod.swaylock_running(
                proc_root=proc_live, swaylock_bins=(real_bin,), uid=os.geteuid(),
                wayland_display='wayland-2',
            ))

    def test_swaylock_running_sees_the_binary_behind_the_nixpkgs_wrapper(self):
        # bin/swaylock is a wrapper that execs bin/.swaylock-wrapped, so a running
        # locker's exe is the unwrapped binary.
        mod = load_module()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            wrapper = root / 'swaylock'
            unwrapped = root / '.swaylock-wrapped'
            wrapper.touch()
            unwrapped.touch()
            proc = self._make_proc(root / 'live', swaylock_bin=unwrapped)
            with mock.patch.object(mod, 'SWAYLOCK', str(wrapper)),                  mock.patch.object(mod, 'SWAYLOCK_UNWRAPPED', str(unwrapped)):
                self.assertTrue(mod.swaylock_running(
                    proc_root=proc, uid=os.geteuid(), wayland_display='wayland-1',
                ))

    def test_interactive_restarts_three_times_then_exits_sway(self):
        mod = load_module()
        calls = []

        def fake_run(argv, **kwargs):
            calls.append(argv)
            return mock.Mock(returncode=1 if argv[0] == mod.SWAYLOCK else 0)

        with mock.patch.object(mod, 'swaylock_running', return_value=False), \
             mock.patch.object(mod.subprocess, 'run', side_effect=fake_run), \
             mock.patch.object(mod.time, 'sleep'), \
             redirect_stderr(StringIO()) as err:
            rc = mod.run_lock(suspend=False, config='')
        self.assertEqual(rc, 1)
        self.assertEqual(sum(1 for c in calls if c[0] == mod.SWAYLOCK), 3)
        self.assertEqual(calls[-1], [mod.SWAYMSG, 'exit'])
        self.assertIn('3 consecutive failures', err.getvalue())

    def test_diagnostics_reach_syslog_as_well_as_stderr(self):
        mod = load_module()
        with mock.patch.object(mod.syslog, 'syslog') as sys_mock,              redirect_stderr(StringIO()) as err:
            mod._log('wros-session-lock: test marker')
        self.assertIn('test marker', err.getvalue())
        sys_mock.assert_called_once_with(mod.syslog.LOG_INFO, 'wros-session-lock: test marker')


    def test_live_session_refuses_lock_without_starting_swaylock_or_exiting_sway(self):
        mod = load_module()
        run_mock = mock.Mock(side_effect=AssertionError('must not invoke swaylock or swaymsg in live session'))
        for suspend in (False, True):
            with mock.patch.object(mod.subprocess, 'run', run_mock), \
                 mock.patch.object(mod, 'LIVE_MARKERS', ()), \
                 mock.patch.dict(os.environ, {'WROS_LIVE_SESSION': '1'}), \
                 redirect_stderr(StringIO()) as err:
                rc = mod.run_lock(suspend=suspend, config='')
            self.assertEqual(rc, 1)
            run_mock.assert_not_called()
            self.assertIn('refusing to lock live session', err.getvalue())

        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / 'session.json'
            marker.write_text('{}')
            with mock.patch.object(mod.subprocess, 'run', run_mock), \
                 mock.patch.object(mod, 'LIVE_MARKERS', (marker,)), \
                 mock.patch.dict(os.environ, {}, clear=False), \
                 redirect_stderr(StringIO()) as err:
                os.environ.pop('WROS_LIVE_SESSION', None)
                rc = mod.run_lock(suspend=False, config='')
            self.assertEqual(rc, 1)
            run_mock.assert_not_called()
            self.assertIn('refusing to lock live session', err.getvalue())

    def test_live_module_disables_wayland_idle_lock_while_default_stays_true(self):
        sway = (ROOT / 'nixos/modules/sway.nix').read_text()
        live = (ROOT / 'nixos/modules/live.nix').read_text()
        self.assertIn('idleLock = lib.mkOption', sway)
        self.assertIn('default = true;', sway)
        self.assertIn('lib.optionalString cfg.idleLock', sway)
        self.assertIn('wros.wayland.idleLock = false;', live)


if __name__ == '__main__':
    unittest.main()
