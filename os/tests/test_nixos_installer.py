"""The NixOS installer's session, screens backend and install core, as found installing rc14 on
the HP Stream (#132-#139). Pure tests: no disk, terminal or namespace is touched."""
import importlib.machinery
import importlib.util
import io
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]


def load(name):
    loader = importlib.machinery.SourceFileLoader(name.replace('-', '_'), str(ROOT / 'nixos/scripts' / name))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(module)
    return module


session = load('wros-install-session')
backend = load('wros-installer-backend')
core = load('wros-install-core')
IDENTITY = {'dev': '179:0', 'size': '61071360', 'diskseq': '3'}


class Session(unittest.TestCase):
    def test_the_worker_has_no_private_ipc_namespace(self):
        # cryptsetup waits for udev on a System V semaphore; in a private IPC namespace udev
        # can never release it, and opening the new disk hung for ten minutes (#136).
        command = session.worker_command('unit', Path('/x/wros-install-session'), 1000, 42, '7')
        self.assertIn('unshare', command)
        self.assertNotIn('--ipc', command)
        self.assertIn('--mount', command)
        self.assertNotIn('--ipc', session.UNSHARE)
        unshare = command.index('unshare')
        self.assertEqual(command[unshare + len(session.UNSHARE):],
                         ['/x/wros-install-session', 'worker', '1000', '42', '7'])

    def test_the_run_folder_lets_nixos_install_through(self):
        # nixos-install refuses a target under a folder others cannot enter (#137).
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp) / 'wros-installer'
            run.mkdir(mode=0o700)
            (run / 'baseline.json').write_text('{}')
            (run / 'baseline.json').chmod(0o600)
            session.prepare_run_dir(run)
            self.assertEqual(stat.S_IMODE(run.stat().st_mode), 0o755)
            self.assertEqual(stat.S_IMODE((run / 'baseline.json').stat().st_mode), 0o600)
            fresh = Path(tmp) / 'fresh'
            session.prepare_run_dir(fresh)
            self.assertEqual(stat.S_IMODE(fresh.stat().st_mode), 0o755)

    def test_a_new_attempt_forgets_the_last_result(self):
        # A leftover failure marker stopped every later attempt at once (#138).
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            for name in session.RUN_MARKERS + ('baseline.json', 'owner'):
                (run / name).write_text('x')
            session.clear_run_markers(run)
            self.assertEqual(sorted(p.name for p in run.iterdir()), ['baseline.json', 'owner'])
            self.assertIn('wros-target-failed', session.RUN_MARKERS)

    def test_the_backend_reason_reaches_the_outcome(self):
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / 'wros-target-failed'
            marker.write_text('cryptsetup failed (1): No key available\n')
            self.assertEqual(session.failure_reason(marker),
                             'installation failed: cryptsetup failed (1): No key available')
            marker.write_text('x' * 5000)
            self.assertLessEqual(len(session.failure_reason(marker)), 450)
            marker.write_text('')
            self.assertEqual(session.failure_reason(marker), 'installer finish step failed')

            class Proc:
                def poll(self):
                    return None
            marker.write_text('nixos-install failed (1): path should have permissions 755\n')
            outcome, reason, proof = session.supervise_installer(
                Proc(), Proc(), lambda: False, {}, di_root=Path(tmp), verify=lambda *a: None)
            self.assertEqual(outcome, 'failed')
            self.assertIn('permissions 755', reason)

    def test_session_allowed_accepts_tty_and_trusted_wayland_only(self):
        base = {
            'User': '1000',
            'Active': 'yes',
            'Remote': 'no',
            'TTY': 'tty1',
            'VTNr': '1',
            'Seat': 'seat0',
            'Type': 'tty',
            'Class': 'user',
        }
        self.assertTrue(session.session_allowed(base, 1000))
        wl = dict(base, Type='wayland')
        self.assertFalse(session.session_allowed(wl, 1000))
        self.assertTrue(session.session_allowed(wl, 1000, trusted_wayland=True))
        self.assertFalse(session.session_allowed(dict(wl, TTY='tty2'), 1000, trusted_wayland=True))
        self.assertFalse(session.session_allowed(dict(wl, Type='x11'), 1000, trusted_wayland=True))

    def test_trusted_compositor_requires_packaged_sway_in_same_session_and_uid(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sway_bin = root / 'sway'
            sway_bin.write_text('#!/bin/sh\n')
            sway_bin.chmod(0o755)
            other_bin = root / 'other'
            other_bin.write_text('#!/bin/sh\n')
            other_bin.chmod(0o755)

            proc = root / 'proc'
            for pid, ppid, uid, exe in (
                (200, 100, 1000, other_bin),
                (100, 1, 1000, sway_bin),
            ):
                pdir = proc / str(pid)
                pdir.mkdir(parents=True)
                (pdir / 'status').write_text(f'PPid:\t{ppid}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n')
                (pdir / 'exe').symlink_to(exe)

            noop_trust = lambda path, executable=False: None
            self.assertTrue(session.trusted_compositor(
                200, 1000, proc_root=proc, compositors=(sway_bin,),
                session_lookup=lambda pid: 'c1', trust_check=noop_trust))
            # Different logind session must be refused.
            self.assertFalse(session.trusted_compositor(
                200, 1000, proc_root=proc, compositors=(sway_bin,),
                session_lookup=lambda pid: 'c1' if pid == 200 else 'c2', trust_check=noop_trust))
            # Wrong UID on ancestor must be refused.
            (proc / '100/status').write_text('PPid:\t1\nUid:\t0\t0\t0\t0\n')
            self.assertFalse(session.trusted_compositor(
                200, 1000, proc_root=proc, compositors=(sway_bin,),
                session_lookup=lambda pid: 'c1', trust_check=noop_trust))

    def test_frontend_socket_accepts_expected_peer_and_refuses_wrong_uid(self):
        import socket as pysock
        uid, gid = os.geteuid(), os.getegid()
        with tempfile.TemporaryDirectory() as tmp:
            fdir = Path(tmp) / 'frontend'
            session.prepare_frontend_dir(fdir, uid, gid, chown=lambda *a: None)
            sock_path = fdir / 'debconf.sock'
            listener = session.bind_frontend_socket(sock_path, uid, gid, chown=lambda *a: None)
            try:
                client1 = pysock.socket(pysock.AF_UNIX, pysock.SOCK_STREAM)
                client1.connect(str(sock_path))
                try:
                    conn = session.accept_frontend_peer(listener, uid, gid, timeout=1.0)
                    self.assertIsNotNone(conn)
                    conn.close()
                finally:
                    client1.close()

                client2 = pysock.socket(pysock.AF_UNIX, pysock.SOCK_STREAM)
                client2.connect(str(sock_path))
                try:
                    with self.assertRaises(ValueError):
                        session.accept_frontend_peer(listener, uid + 1, gid, timeout=1.0)
                finally:
                    client2.close()
            finally:
                listener.close()

    def test_frontend_dir_and_socket_permissions_and_refuses_symlinks(self):
        uid, gid = os.geteuid(), os.getegid()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fdir = root / 'frontend'
            session.prepare_frontend_dir(fdir, uid, gid, chown=lambda *a: None)
            self.assertEqual(stat.S_IMODE(fdir.lstat().st_mode), 0o700)

            sock_path = fdir / 'debconf.sock'
            listener = session.bind_frontend_socket(sock_path, uid, gid, chown=lambda *a: None)
            try:
                self.assertEqual(stat.S_IMODE(sock_path.lstat().st_mode), 0o600)
            finally:
                listener.close()

            # Pre-existing symlink at frontend dir must be refused.
            real_target = root / 'real'
            real_target.mkdir()
            sym_dir = root / 'sym-frontend'
            sym_dir.symlink_to(real_target)
            with self.assertRaises(ValueError):
                session.prepare_frontend_dir(sym_dir, uid, gid, chown=lambda *a: None)

            # Pre-existing symlink at socket path must be refused.
            sock_path.unlink()
            sock_path.symlink_to(root / 'elsewhere')
            with self.assertRaises(ValueError):
                session.bind_frontend_socket(sock_path, uid, gid, chown=lambda *a: None)

    def test_frontend_dir_stays_root_owned_until_the_socket_is_set_up(self):
        # Root binds, chowns and chmods the socket by path. If _wros-installer already owned the
        # directory, one of its processes could swap the socket for a symlink in between and
        # root would chown the link's target. So the directory belongs to root until then.
        uid, gid = os.geteuid(), os.getegid()
        account = type('Acct', (), {
            'pw_uid': uid, 'pw_gid': gid, 'pw_dir': '/var/empty', 'pw_name': '_wros-installer',
        })()
        calls = []

        class FakeSway:
            pid = 42425
            def poll(self):
                return None

        with tempfile.TemporaryDirectory() as tmp:
            fdir = Path(tmp) / 'frontend'
            sock = fdir / 'debconf.sock'
            session.start_wayland_frontend(
                account,
                frontend_dir=fdir,
                sock_path=sock,
                ready_path=fdir / 'ready',
                exit_code_path=fdir / 'exit-code',
                startup_timeout=0.0,
                popen=lambda *a, **kw: FakeSway(),
                chown=lambda path, u, g: calls.append((Path(path), u, g)),
                chvt=lambda: None,
                tty_open=None,
                restore_console=lambda: None,
                stop_pg=lambda proc: None,
                accept_peer=lambda *a, **kw: None,
                clock=lambda: 0.0,
                sleep=lambda dt: None,
            )
        dir_calls = [c for c in calls if c[0] == fdir]
        sock_calls = [c for c in calls if c[0] == sock]
        self.assertEqual(dir_calls[0], (fdir, 0, 0), calls)
        self.assertEqual(sock_calls, [(sock, uid, gid)], calls)
        handover = calls.index((fdir, uid, gid))
        self.assertGreater(handover, calls.index((sock, uid, gid)), calls)

    def test_wayland_installer_falls_back_to_console_on_sway_timeout(self):
        uid, gid = os.geteuid(), os.getegid()
        account = type('Acct', (), {
            'pw_uid': uid, 'pw_gid': gid, 'pw_dir': '/var/empty', 'pw_name': '_wros-installer',
        })()
        stopped = []
        restored = []
        console_started = []

        class FakeSway:
            pid = 42424
            def poll(self):
                return None

        now = [0.0]
        def fake_clock():
            return now[0]
        def fake_accept(listener, expected_uid, expected_gid, timeout=0.05):
            now[0] += timeout
            return None

        with tempfile.TemporaryDirectory() as tmp:
            fdir = Path(tmp) / 'frontend'
            res = session.start_wayland_frontend(
                account,
                frontend_dir=fdir,
                sock_path=fdir / 'debconf.sock',
                ready_path=fdir / 'ready',
                exit_code_path=fdir / 'exit-code',
                startup_timeout=0.2,
                popen=lambda *a, **kw: FakeSway(),
                chown=lambda *a: None,
                chvt=lambda: None,
                tty_open=None,
                restore_console=lambda: restored.append(True),
                stop_pg=lambda proc: stopped.append(proc.pid),
                accept_peer=fake_accept,
                clock=fake_clock,
                sleep=lambda dt: now.__setitem__(0, now[0] + dt),
            )
            self.assertIsNone(res)
            self.assertEqual(stopped, [42424])
            self.assertEqual(restored, [True])

            # start_frontend must fall back to console installer when Wayland returns None.
            chosen = session.start_frontend(
                account,
                wayland_available=lambda: True,
                start_wayland=lambda acct: None,
                start_console=lambda acct: console_started.append(acct.pw_name) or ('console-proc', 77),
            )
            self.assertEqual(chosen, ('console-proc', 77))
            self.assertEqual(console_started, ['_wros-installer'])

    def test_wayland_frontend_groups_keeps_only_video_and_render(self):
        account = type('Acct', (), {
            'pw_uid': 998, 'pw_gid': 998, 'pw_dir': '/var/empty', 'pw_name': '_wros-installer',
        })()
        groups = {
            'video': type('Grp', (), {'gr_gid': 26, 'gr_mem': ['wros-live', '_wros-installer']})(),
            'render': type('Grp', (), {'gr_gid': 303, 'gr_mem': ['_wros-installer']})(),
            'wheel': type('Grp', (), {'gr_gid': 1, 'gr_mem': ['_wros-installer']})(),
            'input': type('Grp', (), {'gr_gid': 104, 'gr_mem': ['_wros-installer']})(),
        }
        gids = session.wayland_frontend_groups(account, getgrnam=lambda n: groups[n])
        self.assertEqual(gids, [26, 303])

        # Missing render group or non-member is skipped cleanly without failing.
        partial = {'video': type('Grp', (), {'gr_gid': 26, 'gr_mem': ['wros-live']})()}
        self.assertEqual(session.wayland_frontend_groups(account, getgrnam=lambda n: partial[n]), [])

        # Console frontend keeps os.setgroups([]), while live.nix gates extraGroups behind wros.wayland.enable.
        source = (ROOT / 'nixos/scripts/wros-install-session').read_text()
        console_block = source.split('def start_console_frontend(', 1)[1].split('def wayland_frontend_groups(', 1)[0]
        self.assertIn('os.setgroups([])', console_block)
        live_nix = (ROOT / 'nixos/modules/live.nix').read_text()
        self.assertIn('extraGroups = lib.mkIf config.wros.wayland.enable [ "video" "render" ];', live_nix)

    def test_the_backend_log_goes_to_the_journal(self):
        source = (ROOT / 'nixos/scripts/wros-install-session').read_text()
        block = source.split('backend = subprocess.Popen(', 1)[1].split('start_new_session', 1)[0]
        self.assertIn('stderr=None', block)
        self.assertNotIn('stderr=subprocess.DEVNULL', block)


class Channel:
    """The installer screens, answering from a script of answers per question."""

    def __init__(self, answers):
        self.answers = {tag: list(values) for tag, values in answers.items()}
        self.asked = []
        self.sent = []
        self.defined = {}

    def send(self, command):
        self.sent.append(command)
        return 0, ''

    def define(self, tag, kind, description, detail, **kwargs):
        self.defined[tag] = (description, detail)

    def ask(self, tag, kind, description, detail, choices=None, values=None, default=None):
        self.asked.append((tag, detail))
        queue = self.answers.get(tag)
        if queue:
            return queue.pop(0)
        return default or ''


GOOD = {'wros/keyboard_layout': ['colemak'], 'wros/user_password': ['writer-secret'],
        'wros/luks_passphrase': ['disk-secret-1'], 'wros/confirm_erase': ['true']}


class Dialog(unittest.TestCase):
    def run_dialog(self, answers, core_runner=None):
        channel = Channel({**GOOD, **answers})
        layouts = []
        payloads = []
        runner = core_runner or (lambda payload: payloads.append(payload) or {'passed': True})
        backend.run_dialog(channel, 'mmcblk0', '0' * 32, core_runner=runner,
                           target_identity=dict(IDENTITY), layout_runner=lambda layout: layouts.append(layout) or True)
        return channel, layouts, payloads

    def test_a_bad_hostname_or_username_is_asked_again_before_anything_is_erased(self):
        channel, _, payloads = self.run_dialog({
            'wros/hostname': ['My Laptop', 'hp-stream'],
            'wros/username': ['Alan', 'root', 'alan'],
        })
        hosts = [detail for tag, detail in channel.asked if tag == 'wros/hostname']
        users = [detail for tag, detail in channel.asked if tag == 'wros/username']
        self.assertEqual(len(hosts), 2)
        self.assertIn('lowercase letters, numbers and hyphens only', hosts[1])
        self.assertEqual(len(users), 3)
        self.assertIn('reserved', users[2])
        self.assertEqual((payloads[0]['hostname'], payloads[0]['username']), ('hp-stream', 'alan'))
        # Every answer the dialog accepts, the core accepts (#139).
        self.assertIsNotNone(core.HOSTNAME_RE.fullmatch(payloads[0]['hostname']))
        self.assertIsNotNone(core.USERNAME_RE.fullmatch(payloads[0]['username']))
        self.assertEqual(backend.HOSTNAME_RE.pattern, core.HOSTNAME_RE.pattern)
        self.assertEqual(backend.USERNAME_RE.pattern, core.USERNAME_RE.pattern)

    def test_reserved_keys_account_reprompts(self):
        channel, _, payloads = self.run_dialog({'wros/username': ['wros-keys', 'writer']})
        questions = [tag for tag, _ in channel.asked]
        self.assertEqual(questions[:questions.index('wros/user_password')].count('wros/username'), 2)
        self.assertEqual([p['username'] for p in payloads], ['writer'])

    def test_failed_layout_stops_before_passwords(self):
        channel = Channel(GOOD)
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / 'wros-target-failed'
            with mock.patch.object(backend, 'FAILED_OUT', marker), \
                    self.assertRaisesRegex(RuntimeError, 'keyboard layout'):
                backend.run_dialog(channel, 'mmcblk0', '0' * 32, core_runner=lambda _: self.fail('reached core'),
                                   target_identity=dict(IDENTITY), layout_runner=lambda _: False)
            self.assertIn('keyboard layout', marker.read_text())
        # The writer is told, and nothing else is asked.
        self.assertEqual([tag for tag, _ in channel.asked], ['wros/keyboard_layout', 'wros/failed'])
        self.assertIn('the disk is unchanged', channel.asked[-1][1])

    def test_a_short_password_is_asked_again(self):
        channel, _, payloads = self.run_dialog({'wros/user_password': ['short', 'long-enough']})
        asked = [d for t, d in channel.asked if t == 'wros/user_password']
        self.assertEqual(len(asked), 2)
        self.assertEqual(payloads[0]['user_password'], 'long-enough')

    def test_the_chosen_layout_applies_before_the_passwords_are_typed(self):
        channel, layouts, _ = self.run_dialog({})
        self.assertEqual(layouts, ['colemak'])
        order = [tag for tag, _ in channel.asked]
        self.assertLess(order.index('wros/keyboard_layout'), order.index('wros/user_password'))

    def test_dialog_logs_each_step_name_without_any_answers_or_passwords(self):
        err = io.StringIO()
        answers = {
            'wros/keyboard_layout': ['colemak'],
            'wros/hostname': ['secret-host-name'],
            'wros/full_name': ['Ada Lovelace'],
            'wros/username': ['adalovelace'],
            'wros/user_password': ['writer-super-secret-pw'],
            'wros/luks_passphrase': ['disk-super-secret-luks'],
            'wros/confirm_erase': ['true'],
        }
        with mock.patch.object(sys, 'stderr', err):
            self.run_dialog(answers)
        log = err.getvalue()
        expected = [
            'wros-installer-backend: starting installer dialog',
            'wros-installer-backend: asking step keyboard-layout',
            'wros-installer-backend: asking step hostname',
            'wros-installer-backend: asking step display-name',
            'wros-installer-backend: asking step username',
            'wros-installer-backend: asking step user-password',
            'wros-installer-backend: asking step disk-passphrase',
            'wros-installer-backend: asking step confirm-erase',
            'wros-installer-backend: starting installation',
            'wros-installer-backend: installation complete',
        ]
        positions = [log.find(line) for line in expected]
        for line, pos in zip(expected, positions):
            self.assertNotEqual(pos, -1, f'missing log line: {line!r} in {log!r}')
        self.assertEqual(positions, sorted(positions))
        for secret in (
            'colemak', 'secret-host-name', 'Ada Lovelace', 'adalovelace',
            'writer-super-secret-pw', 'disk-super-secret-luks',
        ):
            self.assertNotIn(secret, log)

    def test_the_install_shows_its_steps(self):
        # The bar sat at 20% for the whole install (#134).
        channel = Channel(GOOD)

        def runner(payload):
            backend.show_step(channel, 35, 'Copying WrOS onto the disk')
            return {'passed': True}
        backend.run_dialog(channel, 'mmcblk0', '0' * 32, core_runner=runner,
                           target_identity=dict(IDENTITY), layout_runner=lambda layout: True)
        self.assertIn('PROGRESS INFO wros/step', channel.sent)
        self.assertIn('PROGRESS SET 35', channel.sent)
        self.assertEqual(channel.defined['wros/step'][0], 'Copying WrOS onto the disk')

    def test_a_failure_is_shown_then_handed_to_the_session_without_passwords(self):
        def fail(payload):
            raise RuntimeError('chpasswd failed (1): writer-secret was rejected')
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / 'wros-target-failed'
            with mock.patch.object(backend, 'FAILED_OUT', marker):
                channel = Channel(GOOD)
                with self.assertRaises(RuntimeError) as raised:
                    backend.run_dialog(channel, 'mmcblk0', '0' * 32, core_runner=fail,
                                       target_identity=dict(IDENTITY), layout_runner=lambda layout: True)
                self.assertNotIn('writer-secret', str(raised.exception))
                text = marker.read_text()
            self.assertIn('[hidden] was rejected', text)
            shown = [d for t, d in channel.asked if t == 'wros/failed']
            self.assertEqual(len(shown), 1)
            self.assertIn('chpasswd failed', shown[0])
            self.assertNotIn('writer-secret', shown[0])

    def test_a_failure_still_reaches_the_session_when_the_screens_are_gone(self):
        class Gone(Channel):
            def ask(self, tag, *args, **kwargs):
                if tag == 'wros/failed':
                    raise RuntimeError('frontend closed passthrough channel')
                return super().ask(tag, *args, **kwargs)

        def fail(payload):
            raise RuntimeError('nixos-install failed (1)')
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / 'wros-target-failed'
            with mock.patch.object(backend, 'FAILED_OUT', marker):
                with self.assertRaises(RuntimeError):
                    backend.run_dialog(Gone(GOOD), 'mmcblk0', '0' * 32, core_runner=fail,
                                       target_identity=dict(IDENTITY), layout_runner=lambda layout: True)
                self.assertIn('nixos-install failed', marker.read_text())


class Backend(unittest.TestCase):
    def test_core_steps_go_to_the_screen_and_the_rest_to_the_log(self):
        steps = []
        err = io.StringIO()
        lines = [b'wros-step 22 Partitioning the disk\n', b'something odd: disk-secret-1\n',
                 b'wros-step 35 Copying WrOS onto the disk\n', b'wros-install-core: boom\n']
        with mock.patch.object(sys, 'stderr', err):
            kept = backend.follow_core(lines, lambda p, t: steps.append((p, t)), secrets=('disk-secret-1',))
        self.assertEqual(steps, [(22, 'Partitioning the disk'), (35, 'Copying WrOS onto the disk')])
        self.assertEqual(kept, ['something odd: [hidden]', 'wros-install-core: boom'])
        self.assertNotIn('disk-secret-1', err.getvalue())

    def test_the_layout_loads_on_the_installer_console(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / 'colemak.map').write_text('keymaps 0-127\n')
            calls = []

            def run(argv, **kwargs):
                calls.append(argv)
                return subprocess.CompletedProcess(argv, 0)
            with mock.patch.object(backend, 'KEYMAPS_DIR', Path(tmp)):
                self.assertTrue(backend.apply_live_layout('colemak', run=run))
                self.assertFalse(backend.apply_live_layout('dvorak', run=run))
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0][0], backend.LOADKEYS)
        self.assertIn('--console=/dev/tty7', calls[0])
        self.assertEqual(calls[0][-1], str(Path(tmp) / 'colemak.map'))


class Core(unittest.TestCase):
    def test_a_failed_command_keeps_what_it_printed_on_stdout(self):
        # nixos-install reports on stdout; only stderr was kept, so the reason was lost (#137).
        res = subprocess.CompletedProcess([], 1, stdout=b'path /run/wros-installer should have permissions 755\n',
                                          stderr=b'')
        self.assertIn('permissions 755', core.command_output(res))
        long = subprocess.CompletedProcess([], 1, stdout=b'x' * 5000 + b' the reason', stderr=b'warning')
        self.assertTrue(core.command_output(long).endswith('the reason'))
        self.assertLessEqual(len(core.command_output(long)), 601)

    def test_the_install_announces_each_step_in_order_and_allows_an_hour_to_copy(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / 'target'
            closure = Path(tmp) / 'closure'
            closure.write_text('/nix/store/0000000000000000000000000000000-wros-system\n')
            timeouts = {}

            def runner(argv, *, input_bytes=None, timeout=600):
                timeouts[argv[0]] = timeout
                if argv[0] == '/run/current-system/sw/bin/wros-firmware':
                    return '{"packages": [], "missing": [], "unknown": []}'
                if 'switch-to-configuration' in ' '.join(argv):
                    (target / 'boot/EFI/BOOT').mkdir(parents=True, exist_ok=True)
                    (target / 'boot/EFI/BOOT/BOOTX64.EFI').write_bytes(b'grub')
                return 'uuid'
            params = {'target_disk': 'mmcblk0', 'target_identity': IDENTITY, 'username': 'writer',
                      'full_name': 'W', 'hostname': 'wros', 'keyboard_layout': 'colemak',
                      'timezone': 'UTC', 'luks_passphrase': 'p' * 8, 'user_password': 'q' * 8,
                      'session_nonce': '0' * 32}
            err = io.StringIO()
            with mock.patch.object(sys, 'stderr', err):
                core.install_target(params, target_root=target, closure_file=closure, runner=runner,
                                    check_disk=lambda disk, identity: None)
        steps = [line.split(' ', 2) for line in err.getvalue().splitlines() if line.startswith('wros-step ')]
        percents = [int(p) for _, p, _ in steps]
        self.assertEqual(percents, sorted(percents))
        self.assertGreaterEqual(len(steps), 5)
        self.assertTrue(any('Copying WrOS' in text for *_, text in steps))
        self.assertGreaterEqual(timeouts['nixos-install'], 3600)
        self.assertEqual(core.COPY_TIMEOUT, timeouts['nixos-install'])


class LiveMedium(unittest.TestCase):
    def test_a_stick_written_by_copying_files_still_mounts(self):
        # Rufus's default ISO mode copies the files onto FAT32 under the same label (#132).
        live = (ROOT / 'nixos/modules/live.nix').read_text()
        # The whole entry is replaced: nixpkgs's own entry (priority 60) drops a one-field
        # override, which is how the first attempt at this fix did nothing.
        self.assertIn('fileSystems."/iso" = lib.mkForce {', live)
        self.assertIn('fsType = "auto";', live)
        # And the build fails if the override is ever lost again.
        assertion = live.split('assertions = [{', 1)[1].split('}];', 1)[0]
        self.assertIn('config.fileSystems."/iso"', assertion)
        self.assertIn('fsType == "auto"', assertion)
        hardware = (ROOT / 'nixos/modules/hardware.nix').read_text()
        for module in ('"vfat"', '"nls_cp437"'):
            self.assertIn(module, hardware)


if __name__ == '__main__':
    unittest.main()


class LiveSession(unittest.TestCase):
    def test_live_session_greeter_cmd_validation_and_render(self):
        live = load('wros-live-session')
        self.assertEqual(live.parse_greeter_cmd(['wros-live-session']), live.DEFAULT_GREETER)
        wl_cmd = '/nix/store/abc123-wros-greeter-session/libexec/wros-greeter-session'
        self.assertEqual(live.parse_greeter_cmd(['wros-live-session', '--greeter-cmd', wl_cmd]), wl_cmd)
        for bad in (
            ['wros-live-session', '--greeter-cmd', '/tmp/evil'],
            ['wros-live-session', '--greeter-cmd', '/nix/store/a/../b'],
            ['wros-live-session', '--greeter-cmd', '/nix/store/a"b'],
            ['wros-live-session', '--other', wl_cmd],
        ):
            with self.assertRaises(ValueError):
                live.parse_greeter_cmd(bad)
        files = live.render('quiet wros.live=1', '12345678-1234-1234-1234-1234567890ab', greeter_cmd=wl_cmd)
        toml = files['greetd.toml'][0].decode('utf-8')
        self.assertIn(f'command = "{wl_cmd}"', toml)
        self.assertIn('user = "wros-live"', toml)
