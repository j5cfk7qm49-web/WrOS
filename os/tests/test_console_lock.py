"""Pure privilege/argv/session validation; never opens or changes a host VT."""
from contextlib import redirect_stderr
import importlib.machinery
import os
from io import StringIO
import re
from pathlib import Path
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
module = importlib.machinery.SourceFileLoader('wros_lock', str(ROOT / 'os/scripts/wros-lock')).load_module()
WROS_LOCKER = '/usr/lib/wros/wros-lock-screen'
VLOCK_LOCKER = '/usr/sbin/vlock-main'


class ConsoleLockBoundary(unittest.TestCase):
    def test_wayland_still_needs_the_active_owned_tty1_and_a_verified_compositor(self):
        good = {'User': '1000', 'Active': 'yes', 'Remote': 'no', 'TTY': 'tty1',
                'VTNr': '1', 'Seat': 'seat0', 'Type': 'wayland', 'Class': 'user'}
        self.assertFalse(module.session_allowed(good, 1000))
        self.assertTrue(module.session_allowed(good, 1000, composited=True))
        for key, value in {'User': '1001', 'Active': 'no', 'Remote': 'yes', 'TTY': '',
                           'VTNr': '2', 'Seat': 'seat1', 'Type': 'x11', 'Class': 'greeter'}.items():
            self.assertFalse(module.session_allowed(good | {key: value}, 1000, composited=True))

    def test_sleep_requires_protected_vt_with_keyboard_disabled_and_reader_retired(self):
        with mock.patch.object(module, 'console_state', return_value=(8, 0, 0)), \
             mock.patch.object(module, 'keyboard_mode', return_value=module.K_OFF), \
             mock.patch.object(module, 'locker_ready', return_value=True), \
             mock.patch.object(module, 'input_reader_retired', return_value=True):
            self.assertTrue(module.can_sleep(42, 99, 8, WROS_LOCKER))
            for guard in ('locker_ready', 'input_reader_retired'):
                with mock.patch.object(module, guard, return_value=False):
                    self.assertFalse(module.can_sleep(42, 99, 8, WROS_LOCKER))
            with mock.patch.object(module, 'keyboard_mode', return_value=module.K_UNICODE):
                self.assertFalse(module.can_sleep(42, 99, 8, WROS_LOCKER))

    def test_slow_suspend_keeps_its_proof_until_logind_finishes(self):
        with tempfile.TemporaryDirectory() as temp:
            run = Path(temp)
            states = iter(('b true', 'b true', 'b false'))

            def query(argv):
                self.assertEqual((run / 'suspend').read_text(), '42 99\n')
                if argv[0] == '/usr/bin/systemctl':
                    self.assertEqual(argv[1:], ['suspend'])
                    return ''
                self.assertEqual(argv[-1], 'PreparingForSleep')
                return next(states)

            with mock.patch.object(module, 'RUN', run), \
                 mock.patch.object(module, 'tty8', return_value=8), \
                 mock.patch.object(module, 'can_sleep', return_value=True), \
                 mock.patch.object(module, 'query', side_effect=query), \
                 mock.patch.object(module.time, 'monotonic', side_effect=(0, 21, 200)), \
                 mock.patch.object(module.time, 'sleep') as wait, \
                 mock.patch.object(module.os, 'close'):
                self.assertIsNone(module.suspend(42, 99, WROS_LOCKER))
            self.assertEqual(wait.call_count, 2)
            self.assertFalse((run / 'suspend').exists())

    def test_a_sleep_that_never_ends_fails_the_lock(self):
        # Time asleep doesn't count: CLOCK_MONOTONIC stands still then.
        now = 0

        def query(argv):
            nonlocal now
            now += 30
            self.assertLess(now, 3600, 'it waits forever')
            return '' if argv[0] == '/usr/bin/systemctl' else 'b true'

        with tempfile.TemporaryDirectory() as temp, \
             mock.patch.object(module, 'RUN', Path(temp)), \
             mock.patch.object(module, 'tty8', return_value=8), \
             mock.patch.object(module, 'can_sleep', return_value=True), \
             mock.patch.object(module, 'query', side_effect=query), \
             mock.patch.object(module.time, 'monotonic', side_effect=lambda: now), \
             mock.patch.object(module.time, 'sleep'), \
             mock.patch.object(module.os, 'close') as closed:
            with self.assertRaisesRegex(ValueError, 'sleep did not end'):
                module.suspend(42, 99, WROS_LOCKER)
            self.assertFalse((Path(temp) / 'suspend').exists())
        closed.assert_called_once_with(8)

    def test_a_refused_request_can_restore_input_only_after_a_confirmed_idle_state(self):
        refused = module.subprocess.CalledProcessError(1, ['/usr/bin/systemctl', 'suspend'])
        with tempfile.TemporaryDirectory() as temp, \
             mock.patch.object(module, 'RUN', Path(temp)), \
             mock.patch.object(module, 'tty8', return_value=8), \
             mock.patch.object(module, 'can_sleep', return_value=True), \
             mock.patch.object(module.os, 'close'):
            with mock.patch.object(module, 'query', side_effect=(refused, 'b false')):
                self.assertIs(module.suspend(42, 99, WROS_LOCKER), refused)
            with mock.patch.object(module, 'query', side_effect=(refused, 'unknown')):
                with self.assertRaisesRegex(ValueError, 'suspend completion'):
                    module.suspend(42, 99, WROS_LOCKER)
            self.assertFalse((Path(temp) / 'suspend').exists())

    def test_suspend_unit_requires_the_proof_without_holding_the_lock_unit_loaded(self):
        # A unit dependency on the lock service keeps its finished run loaded, and systemd-run then
        # refuses the next lock of the same boot (#93). assert-suspend checks the running service.
        unit = (ROOT / 'os/config/wros-suspend.conf').read_text()
        settings = [line for line in unit.splitlines() if line and not line.startswith('#')]
        self.assertEqual(settings, ['[Service]', 'ExecStartPre=/usr/libexec/wros-lock assert-suspend'])
        self.assertIn('--unit=wros-console-lock.service', module.systemd_command(1000, 42, '12345', 176))

    def test_sleep_needs_the_running_lock_service_to_own_the_locker(self):
        service = '0::/system.slice/wros-console-lock.service\n'
        with tempfile.TemporaryDirectory() as temp:
            run, proc = Path(temp, 'run'), Path(temp, 'proc')
            run.mkdir()
            (run / 'suspend').write_text('42 99\n')
            (proc / '99').mkdir(parents=True)
            cgroup, owns = proc / '99/cgroup', module.lock_service_owns

            def check(state, group, choice='wros'):
                cgroup.write_text(group)
                with mock.patch.object(module, 'RUN', run), mock.patch.object(module, 'trusted_file'), \
                     mock.patch.object(module, 'query', return_value=state) as query, \
                     mock.patch.object(module, 'lock_service_owns', lambda pid: owns(pid, proc)), \
                     mock.patch.object(module, 'locker_choice', return_value=choice), \
                     mock.patch.object(module, 'tty8', return_value=8), mock.patch.object(module.os, 'close'), \
                     mock.patch.object(module, 'can_sleep', return_value=True) as can_sleep:
                    module.assert_suspend()
                    self.assertEqual(query.call_args.args[0][-1], 'wros-console-lock.service')
                    return can_sleep

            for choice, executable in (('wros', WROS_LOCKER), ('vlock', VLOCK_LOCKER)):
                with self.subTest(choice=choice):
                    check('active', service, choice).assert_called_once_with(42, 99, 8, executable)
            for state, group in (('inactive', service),
                                 ('active', '0::/user.slice/user-1000.slice/session-3.scope\n')):
                with self.subTest(state=state, group=group), self.assertRaises(ValueError):
                    check(state, group)

    def test_the_lock_service_owns_only_lockers_in_its_own_control_group(self):
        with tempfile.TemporaryDirectory() as temp:
            proc = Path(temp)
            (proc / '99').mkdir()
            (proc / '99/cgroup').write_text('0::/system.slice/wros-console-lock.service\n')
            self.assertTrue(module.lock_service_owns(99, proc))
            (proc / '99/cgroup').write_text('0::/system.slice/wros-console-lock.service/x\n')
            self.assertFalse(module.lock_service_owns(99, proc))

    def test_lock_service_never_starts_while_the_editor_reader_is_alive(self):
        with mock.patch.object(module, 'validate_caller'), \
             mock.patch.object(module, 'input_reader_retired', return_value=False), \
             mock.patch.object(module, 'secure_process', side_effect=AssertionError('must refuse before setting up the service')):
            with self.assertRaises(ValueError):
                module.client()

    def test_session_must_match_the_callers_active_local_seat_and_console(self):
        good = {'User': '1000', 'Active': 'yes', 'Remote': 'no', 'TTY': 'tty1',
                'VTNr': '1', 'Seat': 'seat0', 'Type': 'tty', 'Class': 'user'}
        self.assertTrue(module.session_allowed(good, 1000))
        for key, value in {'User': '1001', 'Active': 'no', 'Remote': 'yes', 'TTY': 'tty2',
                           'VTNr': '2', 'Seat': 'seat1', 'Type': 'x11', 'Class': 'greeter'}.items():
            with self.subTest(key=key):
                self.assertFalse(module.session_allowed(good | {key: value}, 1000))
                missing = good.copy()
                del missing[key]
                self.assertFalse(module.session_allowed(missing, 1000))

    def test_missing_locker_choice_defaults_to_wros(self):
        with tempfile.TemporaryDirectory() as temp:
            self.assertEqual(module.locker_choice(Path(temp) / 'locker'), 'wros')

    def test_dangling_locker_choice_is_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / 'locker'
            path.symlink_to('missing')
            with self.assertRaisesRegex(module.LockRefused, 'could not read /etc/wros/locker'):
                module.locker_choice(path)

    def test_locker_choice_accepts_only_the_two_exact_words(self):
        with tempfile.TemporaryDirectory() as temp, \
             mock.patch.object(module, 'trusted_file') as trusted:
            path = Path(temp) / 'locker'
            for content, choice in ((b'wros', 'wros'), (b'wros\n', 'wros'),
                                    (b'vlock', 'vlock'), (b'vlock\n', 'vlock')):
                with self.subTest(content=content):
                    path.write_bytes(content)
                    self.assertEqual(module.locker_choice(path), choice)
                    trusted.assert_called_with(path)
            for content in (b'', b'other\n', b'vlock wros', b'wros ', b'vlock\n\n', b'\xff'):
                with self.subTest(content=content):
                    path.write_bytes(content)
                    with self.assertRaisesRegex(module.LockRefused, 'must contain wros or vlock'):
                        module.locker_choice(path)

    def test_locker_choice_refuses_an_untrusted_file_before_reading_it(self):
        info = mock.Mock(st_mode=module.stat.S_IFREG | 0o644, st_uid=1000)
        with mock.patch.object(Path, 'stat', return_value=info), \
             mock.patch.object(Path, 'read_bytes') as read:
            with self.assertRaisesRegex(module.LockRefused, 'trusted root-owned file'):
                module.locker_choice()
            read.assert_not_called()

    def test_caller_checks_only_the_selected_locker_and_its_dependencies(self):
        for choice, executable, modules in (
                ('wros', WROS_LOCKER, []),
                ('vlock', VLOCK_LOCKER,
                 ['/bin/sh', '/usr/lib/vlock/modules/all.so',
                  '/usr/lib/vlock/modules/nosysrq.so'])):
            with self.subTest(choice=choice), mock.patch.object(module, 'trusted_file') as trusted:
                module.trusted_locker_files(choice)
                paths = ['/usr/bin/openvt', executable, '/usr/bin/systemd-run', '/usr/bin/chvt']
                self.assertEqual(trusted.call_args_list, [
                    *(mock.call(path, executable=True) for path in paths + modules),
                    mock.call('/etc/pam.d/vlock', executable=False)])

    def test_only_a_root_owned_proof_holding_exactly_unlocked_proves_an_unlock(self):
        with tempfile.TemporaryDirectory() as directory:
            proof = Path(directory) / 'run' / 'unlocked'
            module.fresh_proof(proof)
            self.assertEqual(proof.read_bytes(), b'')
            self.assertEqual(proof.stat().st_mode & 0o777, 0o600)
            # A killed lock screen leaves the proof empty: no unlock.
            owner = os.getuid() == 0
            self.assertFalse(module.unlock_proven(proof))
            self.assertFalse(proof.exists(), 'the proof is removed once read')
            for written in (b'unlocked', b'unlocked\nmore', b'UNLOCKED\n'):
                module.fresh_proof(proof)
                proof.write_bytes(written)
                self.assertFalse(module.unlock_proven(proof), written)
            module.fresh_proof(proof)
            proof.write_bytes(module.UNLOCKED)
            # Only root's own file counts; the tests usually run unprivileged.
            self.assertEqual(module.unlock_proven(proof), owner)
            target = Path(directory) / 'target'
            target.write_bytes(module.UNLOCKED)
            proof.symlink_to(target)
            self.assertFalse(module.unlock_proven(proof), 'a symlink is never followed')
            self.assertFalse(module.unlock_proven(Path(directory) / 'missing'))

    def test_wros_command_uses_only_the_fixed_lock_screen_and_environment(self):
        arguments, environment = module.fixed_command('writer')
        self.assertEqual(arguments, ['/usr/bin/openvt', '-c', '8', '-s', '-w', '--',
                                     WROS_LOCKER, '--user', 'writer'])
        self.assertEqual(environment, module.ENV | {'USER': 'writer'})

    def test_fixed_command_cannot_source_a_user_vlockrc_or_accept_plugins_from_environment(self):
        arguments, environment = module.fixed_command('writer', choice='vlock')
        self.assertEqual(arguments, ['/usr/bin/openvt', '-c', '8', '-s', '-w', '--', '/bin/sh',
                                     '-c', VLOCK_LOCKER + " all nosysrq && printf 'unlocked\\n'"
                                     " > /run/wros-lock/unlocked"])
        self.assertEqual(environment, module.ENV | {
            'USER': 'writer', 'VLOCK_ALL_MESSAGE': module.LOCK_MESSAGE})

    def test_ready_finds_only_the_selected_openvt_child(self):
        for executable, other in ((WROS_LOCKER, VLOCK_LOCKER), (VLOCK_LOCKER, WROS_LOCKER)):
            children = {'/proc/98/exe': other, '/proc/99/exe': executable}
            with self.subTest(executable=executable), \
                 mock.patch.object(Path, 'read_text', return_value='98 99'), \
                 mock.patch.object(module.os.path, 'samefile',
                                   side_effect=lambda path, expected: children[path] == expected), \
                 mock.patch.object(module, 'tty8', return_value=8) as tty8, \
                 mock.patch.object(module, 'locker_ready', return_value=True) as locker_ready, \
                 mock.patch.object(module.os, 'close') as close:
                self.assertEqual(module.ready(mock.Mock(pid=42), executable), 99)
                tty8.assert_called_once_with()
                locker_ready.assert_called_once_with('99', 8, executable)
                close.assert_called_once_with(8)

    def test_ready_finds_vlock_under_its_proof_writing_shell(self):
        children = {'/proc/42/task/42/children': '50', '/proc/50/task/50/children': '99'}
        exes = {'/proc/50/exe': '/bin/sh', '/proc/99/exe': VLOCK_LOCKER}
        with mock.patch.object(Path, 'read_text', autospec=True,
                               side_effect=lambda path: children[str(path)]), \
             mock.patch.object(module.os.path, 'samefile',
                               side_effect=lambda path, expected: exes[path] == expected), \
             mock.patch.object(module, 'tty8', return_value=8), \
             mock.patch.object(module, 'locker_ready', return_value=True) as locker_ready, \
             mock.patch.object(module.os, 'close'):
            self.assertEqual(module.ready(mock.Mock(pid=42), VLOCK_LOCKER), 99)
            locker_ready.assert_called_once_with('99', 8, VLOCK_LOCKER)

    def test_locker_ready_requires_the_selected_executable(self):
        mode = module.struct.pack('BBhhh', 1, 0, 0, 0, 0)
        for executable, other in ((WROS_LOCKER, VLOCK_LOCKER), (VLOCK_LOCKER, WROS_LOCKER)):
            with self.subTest(executable=executable), \
                 mock.patch.object(module.os.path, 'samefile') as samefile, \
                 mock.patch.object(module.fcntl, 'ioctl', return_value=mode), \
                 mock.patch.object(module, 'console_state', return_value=(8, 0, 0)), \
                 mock.patch.object(module.termios, 'tcgetattr', return_value=[0, 0, 0, 0]), \
                 mock.patch.object(Path, 'read_text', return_value='0\n'):
                samefile.side_effect = lambda _, target: target == executable
                self.assertTrue(module.locker_ready(99, 8, executable))
                samefile.assert_called_once_with('/proc/99/exe', executable)
                self.assertFalse(module.locker_ready(99, 8, other))

    def test_lock_clock_is_prepared_once_by_the_fixed_write_only_packaged_program(self):
        message = '\x1b[2J\x1b[3J\x1b[HWrOS - writing session locked\nLocked at 12:34\n███\nPress Enter to unlock.'
        reply = mock.Mock(stdout=message.encode(), stderr=b'')
        with mock.patch.object(module, 'trusted_file') as trusted, \
             mock.patch.object(module.subprocess, 'run', return_value=reply) as run:
            self.assertEqual(module.lock_message(), message)
            trusted.assert_called_once_with('/usr/lib/wros/wros-greeter', True)
            run.assert_called_once_with(['/usr/lib/wros/wros-greeter', '--lock-message'],
                stdin=module.subprocess.DEVNULL, capture_output=True, env=module.ENV,
                timeout=1, check=True)
            _, environment = module.fixed_command('writer', message, choice='vlock')
            self.assertEqual(environment['VLOCK_ALL_MESSAGE'], message)

    def test_unavailable_or_invalid_clock_cannot_prevent_the_maintained_locker_starting(self):
        for failure in (OSError(), module.subprocess.TimeoutExpired('clock', 1),
                        module.subprocess.CalledProcessError(1, 'clock')):
            with mock.patch.object(module, 'trusted_file'), \
                 mock.patch.object(module.subprocess, 'run', side_effect=failure):
                self.assertEqual(module.lock_message(), module.LOCK_MESSAGE)
        with mock.patch.object(module, 'trusted_file', side_effect=ValueError), \
             mock.patch.object(module.subprocess, 'run') as run:
            self.assertEqual(module.lock_message(), module.LOCK_MESSAGE)
            run.assert_not_called()
        for output in (b'', b'x' * 8193, b'\xff', module.LOCK_MESSAGE.encode() + b'\x1b[6n',
                       module.LOCK_MESSAGE.encode() + b'\x00',
                       module.LOCK_MESSAGE.replace('Press Enter', '▀Press Enter').encode()):
            with self.subTest(output=output[:30]), mock.patch.object(module, 'trusted_file'), \
                 mock.patch.object(module.subprocess, 'run', return_value=mock.Mock(stdout=output)):
                self.assertEqual(module.lock_message(), module.LOCK_MESSAGE)

    def test_account_identity_cannot_be_an_option_ambiguous_or_nonlogin(self):
        self.assertEqual(module.account_name(1000, 'writer:x:1000:1000::/home/writer:/bin/bash\n'), 'writer')
        for text in ('-root:x:1000:1000::/home/writer:/bin/bash\n',
                     'writer:x:1000:1000::/home/writer:/usr/sbin/nologin\n',
                     'writer:x:1001:1001::/home/other:/bin/bash\n',
                     'a:x:1000:1000::/home/a:/bin/bash\nb:x:1000:1000::/home/b:/bin/bash\n'):
            with self.assertRaises(ValueError):
                module.account_name(1000, text)

    def test_unprivileged_direct_invocation_is_rejected_before_any_console_or_account_read(self):
        with mock.patch.object(module.os, 'geteuid', return_value=1000), \
             mock.patch.object(module.os, 'isatty', side_effect=AssertionError('must not inspect a host terminal')):
            with self.assertRaises(ValueError):
                module.validate_caller()

    def test_packaged_pam_policy_is_exact_and_does_not_replace_login_or_account_setup(self):
        self.assertEqual((ROOT / 'os/config/vlock.pam').read_text(), module.PAM)
        self.assertNotIn('pam_permit', module.PAM)

    def test_systemd_owns_the_service_and_only_fixed_worker_and_cleanup_commands(self):
        args = module.systemd_command(1000, 42, '12345', 176)
        self.assertEqual(args[0], '/usr/bin/systemd-run')
        for flag in ('--wait', '--collect', '--service-type=exec', '--property=KillMode=control-group'):
            self.assertIn(flag, args)
        self.assertIn('--property=ExecStopPost=/usr/libexec/wros-lock cleanup 176', args)
        self.assertEqual(args[-5:], ['/usr/libexec/wros-lock', 'worker', '1000', '42', '12345'])
        for values in ((0, 42, '12345', 176), (1000, 1, '12345', 176),
                       (1000, 42, '1\n/bin/sh', 176), (1000, 42, '12345', '1; sh'),
                       (True, 42, '12345', 176), (1000, 42, '12345', -1)):
            with self.subTest(values=values), self.assertRaises(ValueError):
                module.systemd_command(*values)

    def test_service_roles_cannot_be_called_from_a_pkexec_or_ordinary_parent(self):
        for parent, environment in ((42, {}), (1, {'PKEXEC_UID': '1000'})):
            with self.subTest(parent=parent), \
                 mock.patch.object(module.sys, 'argv', ['wros-lock', 'worker', '1000', '42', '12345']), \
                 mock.patch.object(module.os, 'geteuid', return_value=0), \
                 mock.patch.object(module.os, 'getppid', return_value=parent), \
                 mock.patch.dict(module.os.environ, environment, clear=True), \
                 mock.patch.object(module, 'worker', side_effect=AssertionError('must not run a service role')):
                with self.assertRaises(ValueError):
                    module.main()

    def test_reader_detection_matches_the_actual_worker_argument(self):
        with tempfile.TemporaryDirectory(prefix="wros-lock-sleep-") as tmp:
            proc = Path(tmp) / "proc"
            task_dir = proc / "42" / "task" / "42"
            task_dir.mkdir(parents=True)
            # A process-wide child can be missed by a task's children listing.
            (task_dir / "children").write_text("")
            worker_dir = proc / "99"
            worker_dir.mkdir(parents=True)
            process_stat = worker_dir / "stat"
            process_stat.write_text("99 (wros)input) S 42\n")
            # The argument the editor really starts its input reader with (crates/wros-input).
            rust = (ROOT / 'crates/wros-input/src/linux.rs').read_text()
            argument = re.search(r'pub const WORKER_ARGUMENT: &str = "([^"]+)";', rust).group(1)
            (worker_dir / "cmdline").write_bytes(b"/usr/bin/grimoire\0" + argument.encode() + b"\x0042\0")
            self.assertFalse(module.input_reader_retired(42, proc_root=proc))
            process_stat.write_text("99 (wros)input) S 7\n")
            self.assertTrue(module.input_reader_retired(42, proc_root=proc))
            process_stat.unlink()
            self.assertTrue(module.input_reader_retired(42, proc_root=proc))

    def test_worker_logs_the_failed_step_without_command_output(self):
        error = module.subprocess.CalledProcessError(2, ['loginctl'], stderr=b'private output')
        with mock.patch.object(module, 'secure_process'), \
             mock.patch.object(module.os, 'pidfd_open', return_value=9), \
             mock.patch.object(module.os, 'close'), \
             mock.patch.object(module, 'birth', return_value='1234'), \
             mock.patch.object(module.os.path, 'samefile', return_value=True), \
             mock.patch.object(module, 'input_reader_retired', return_value=True), \
             mock.patch.object(Path, 'read_text', return_value='Uid:\t1000\t1000\t1000\t1000\n'), \
             mock.patch.object(module, 'caller_session', return_value='3'), \
             mock.patch.object(module, 'query', side_effect=error), \
             redirect_stderr(StringIO()) as journal:
            self.assertEqual(module.worker('1000', '42', '1234', sleep=True), 1)
        self.assertEqual(journal.getvalue(),
                         'WrOS console lock: checking the logind session: command exited with status 2\n')

    def test_refused_assert_suspend_does_not_print_client_close_message(self):
        script = str(ROOT / 'os/scripts/wros-lock')
        result = module.subprocess.run(
            [module.sys.executable, script, 'assert-suspend'],
            stdin=module.subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('the writing session will close safely', result.stderr)


class WaylandSleepProof(unittest.TestCase):
    SESSION = {'User': '1000', 'Active': 'yes', 'Remote': 'no', 'TTY': 'tty1',
               'VTNr': '1', 'Seat': 'seat0', 'Type': 'wayland', 'Class': 'user'}
    NONCE = b'f' * 32

    def setUp(self):
        self.socket = self.enterContext(mock.patch.object(module.socket, 'socket'))
        self.stream = self.socket.return_value.__enter__.return_value
        self.stream.recv.return_value = self.NONCE
        self.paths = self.enterContext(mock.patch.object(
            module, '_proof_sockets', return_value=[(Path('proof'), 201, 1000)]))
        self.preparing = self.enterContext(mock.patch.object(
            module, '_preparing_for_sleep', return_value=True))
        self.locker = self.enterContext(mock.patch.object(
            module, '_pinned_peer', return_value=(201, 1000, 61, 62)))
        self.sway = self.enterContext(mock.patch.object(
            module, '_wayland_peer', return_value=(200, 1000, 71, 72)))
        self.launcher = self.enterContext(mock.patch.object(module, '_writing_sway', return_value=True))
        self.alive = self.enterContext(mock.patch.object(module, '_alive', return_value=True))
        self.process = self.enterContext(mock.patch.object(module, '_matches_process', return_value=True))
        self.enterContext(mock.patch.object(module.os, 'urandom', return_value=self.NONCE))
        self.enterContext(mock.patch.object(module, 'trusted_file'))

    def active(self, session_lookup=lambda _: '5', session_info=None):
        return module.wayland_lock_active(
            session_lookup=session_lookup, session_info=session_info or (lambda _, deadline: self.SESSION))

    def test_confirmed_live_locker_is_challenged_then_revalidated(self):
        self.assertTrue(self.active())
        self.stream.sendall.assert_called_once_with(self.NONCE)
        self.assertEqual(self.preparing.call_count, 2)
        self.process.assert_any_call(62, 1000, module.WAYLAND_LOCKER)
        self.process.assert_any_call(72, 1000, module.SWAY_UNWRAPPED)

    def test_no_challenge_without_preparation(self):
        self.preparing.return_value = False
        self.assertFalse(self.active())
        self.socket.assert_not_called()

    def test_no_challenge_to_wrong_locker_pid_or_uid(self):
        for credentials in ((202, 1000, 61, 62), (201, 1001, 61, 62)):
            with self.subTest(credentials=credentials):
                self.locker.return_value = credentials
                self.assertFalse(self.active())
                self.stream.sendall.assert_not_called()

    def test_no_challenge_to_untrusted_wayland_peer_or_launcher(self):
        self.sway.return_value = (200, 1001, 71, 72)
        self.assertFalse(self.active())
        self.sway.return_value = (200, 1000, 71, 72)
        self.launcher.return_value = False
        self.assertFalse(self.active())
        self.stream.sendall.assert_not_called()

    def test_no_challenge_on_other_session_inactive_vt_or_ambiguity(self):
        self.assertFalse(self.active(session_lookup=lambda pid: str(pid)))
        self.assertFalse(self.active(session_info=lambda *_: self.SESSION | {'Active': 'no'}))
        self.assertFalse(self.active(session_info=lambda *_: self.SESSION | {'TTY': 'tty2'}))
        self.paths.return_value *= 2
        self.assertFalse(self.active())
        self.stream.sendall.assert_not_called()

    def test_stale_replayed_or_already_unlocking_proofs_are_refused(self):
        for reply in (b'', b'o' * 32):
            with self.subTest(reply=reply):
                self.stream.recv.return_value = reply
                self.assertFalse(self.active())
        self.stream.recv.return_value = self.NONCE
        self.alive.side_effect = [True, True, False]
        self.assertFalse(self.active())

    def test_preparation_completed_or_identity_changed_while_waiting(self):
        self.preparing.side_effect = [True, False]
        self.assertFalse(self.active())
        self.preparing.side_effect = None
        self.stream.sendall.reset_mock()

        def change_identity(_):
            self.process.return_value = False
            return self.NONCE

        self.stream.recv.side_effect = change_identity
        self.assertFalse(self.active())
        self.stream.sendall.assert_called_once_with(self.NONCE)

    def test_slow_validation_and_final_rechecks_share_the_nonce_deadline(self):
        now = 0
        self.preparing.side_effect = lambda deadline: deadline == 1.5

        def session_info(_, deadline):
            nonlocal now
            self.assertEqual(deadline, 1.5)
            now += 1.125 if now == 0 else 0.125
            return self.SESSION

        def reply(_):
            nonlocal now
            self.assertEqual(now, 1.125)
            self.assertEqual(self.stream.settimeout.call_args.args, (0.375,))
            now += 0.125
            return self.NONCE

        def send(_):
            self.assertEqual(self.stream.settimeout.call_args.args, (0.375,))

        self.stream.recv.side_effect = reply
        self.stream.sendall.side_effect = send
        with mock.patch.object(module.time, 'monotonic', side_effect=lambda: now):
            self.assertTrue(self.active(session_info=session_info))
        self.stream.sendall.assert_called_once_with(self.NONCE)

    def test_candidate_scan_expiry_refuses_to_send_the_nonce(self):
        now = 0

        def paths(*_):
            nonlocal now
            yield Path('proof'), 201, 1000
            now = 1.5

        self.paths.side_effect = paths
        with mock.patch.object(module.time, 'monotonic', side_effect=lambda: now):
            self.assertFalse(self.active())
        self.stream.sendall.assert_not_called()

    def test_final_checks_finishing_after_the_deadline_refuse_the_proof(self):
        now = 0

        def preparing(_):
            nonlocal now
            now += 1
            return True

        self.preparing.side_effect = preparing
        with mock.patch.object(module.time, 'monotonic', side_effect=lambda: now):
            self.assertFalse(self.active())
        self.stream.sendall.assert_called_once_with(self.NONCE)

    def test_missing_console_proof_logs_a_wayland_refusal(self):
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(module, 'RUN', Path(temp)), \
                mock.patch.object(module, 'wayland_lock_active', return_value=False), \
                redirect_stderr(StringIO()) as journal:
            module.trusted_file.side_effect = FileNotFoundError
            with self.assertRaises(FileNotFoundError):
                module.assert_suspend()
        self.assertEqual(journal.getvalue(),
                         'WrOS console lock: refused: Wayland lock could not be verified\n')


class WaylandProcIdentity(unittest.TestCase):
    def test_real_executable_kernel_uid_and_live_state_are_all_required(self):
        with tempfile.TemporaryDirectory() as temp:
            parent = Path(temp)
            package, forged = parent / 'package', parent / 'forged'
            package.touch()
            forged.touch()
            proc = parent / '201'
            proc.mkdir()
            (proc / 'exe').symlink_to(package)
            (proc / 'stat').write_bytes(b'201 (locker) S 200 0 0\n')
            (proc / 'status').write_bytes(b'Uid:\t1000\t1000\t1000\t1000\n')
            fd = os.open(proc, os.O_PATH | os.O_DIRECTORY)
            try:
                # Ownership of this fixture directory is not the UID shown in the status.
                self.assertTrue(module._matches_process(fd, 1000, package))
                self.assertFalse(module._matches_process(fd, 1001, package))
                self.assertFalse(module._matches_process(fd, 1000, forged))
                for state in b'TZD':
                    (proc / 'stat').write_bytes(b'201 (locker) ' + bytes([state]) + b' 200 0 0\n')
                    self.assertEqual(module._matches_process(fd, 1000, package), state == ord('D'))
                (proc / 'status').rename(proc / 'status-old')
                (proc / 'status').symlink_to(proc / 'status-old')
                with self.assertRaises(OSError):
                    module._matches_process(fd, 1000, package)
            finally:
                os.close(fd)
