"""Offline tests of the writer's lock rendezvous and private child channel."""
import importlib.machinery
import os
from pathlib import Path
import socket
import struct
import tempfile
import threading
import unittest
from contextlib import closing
from types import SimpleNamespace
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
lock = importlib.machinery.SourceFileLoader(
    'wros_session_lock', str(ROOT / 'nixos/scripts/wros-session-lock')).load_module()


class SessionLock(unittest.TestCase):
    def setUp(self):
        self.work = self.enterContext(tempfile.TemporaryDirectory())
        self.path = Path(self.work) / 'socket'
        self.listener = self.enterContext(socket.socket(socket.AF_UNIX, socket.SOCK_STREAM))
        self.listener.bind(str(self.path))
        self.listener.listen(16)
        self.waiters = lock.Waiters(self.listener)
        self.pidfd, self.dead = os.pipe()
        self.addCleanup(os.close, self.pidfd)
        self.addCleanup(os.close, self.dead)
        self.owner, self.locker = socket.socketpair()
        self.addCleanup(self.owner.close)
        self.addCleanup(self.locker.close)
        self.locker.settimeout(2)
        self.child = mock.Mock(pid=1234)
        self.exit_status = None
        self.enterContext(mock.patch.object(lock, 'retired', side_effect=lambda _: self.exit_status))

    def client(self, verb):
        peer = self.enterContext(lock.connect(self.path, timeout=2))
        peer.sendall(verb)
        return peer

    def finish(self):
        self.exit_status = SimpleNamespace(si_code=os.CLD_EXITED, si_status=0)
        self.locker.close()

    def test_manual_idle_and_suspend_join_one_attempt_and_suspend_leaves_it_running(self):
        manual, idle, sleep = self.client(b'W'), self.client(b'W'), self.client(b'S')
        result = []
        owner = threading.Thread(target=lambda: result.append(
            lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters)), daemon=True)
        owner.start()
        self.locker.sendall(b'L')
        self.assertEqual(self.locker.recv(1), b'R')
        self.locker.sendall(b'HR')
        self.assertEqual(sleep.recv(1), b'L')
        self.assertTrue(owner.is_alive())
        self.assertEqual(result, [])
        self.locker.sendall(b'BU')
        self.finish()
        owner.join(timeout=2)
        self.assertEqual(result, [b'U'])
        self.waiters.finish_unlock()
        self.assertEqual(manual.recv(1), b'U')
        self.assertEqual(idle.recv(1), b'U')

    def test_authenticated_exit_answers_pending_and_queued_joiners(self):
        manual = self.client(b'W')
        self.locker.sendall(b'LBU')
        self.finish()
        select_now = lock.select.select
        first_poll = True

        def ready(readers, *args):
            nonlocal first_poll
            if self.owner in readers and first_poll:
                first_poll = False
                return [self.owner], [], []
            return select_now(readers, *args)

        # The owner sees locker EOF in the same poll that accepts Grimoire.
        with mock.patch.object(lock.select, 'select', side_effect=ready):
            self.assertEqual(lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters), b'U')
        self.assertEqual(len(self.waiters.pending), 1)
        queued = self.client(b'W')
        sleep = self.client(b'S')
        self.waiters.finish_unlock()
        self.assertEqual(manual.recv(1), b'U')
        self.assertEqual(queued.recv(1), b'U')
        self.assertEqual(sleep.recv(1), b'F')
        self.assertFalse(self.path.exists())

    def test_readiness_in_same_receive_as_begin_unlock_is_not_acknowledged(self):
        sleep = self.client(b'S')
        result = []
        owner = threading.Thread(target=lambda: result.append(
            lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters)), daemon=True)
        owner.start()
        self.locker.sendall(b'L')
        self.assertEqual(self.locker.recv(1), b'R')
        self.locker.sendall(b'RBU')
        self.finish()
        owner.join(timeout=2)
        self.assertEqual(result, [b'U'])
        self.waiters.finish_unlock()
        self.assertEqual(sleep.recv(1), b'F')

    def test_owner_watch_ends_session_on_eof_and_disarms_on_completion(self):
        for completion in (b'', b'X'):
            with self.subTest(completion=completion), \
                    mock.patch.object(lock, 'terminate_compositor') as end:
                read, write = os.pipe()
                with os.fdopen(read, 'rb') as reader, os.fdopen(write, 'wb') as writer:
                    writer.write(completion)
                    writer.close()
                    self.assertEqual(lock.watch_owner(reader.fileno(), self.owner, self.pidfd), 0)
                if completion:
                    end.assert_not_called()
                else:
                    end.assert_called_once_with(self.owner, self.pidfd)

    def test_pre_suspend_desk_deadline_allows_recovery_before_asking_logind(self):
        clock = mock.Mock()
        clock.side_effect = [0, lock.STARTUP + lock.RETRY]
        with mock.patch.dict(lock.os.environ, {'XDG_RUNTIME_DIR': str(self.path.parent)}), \
                mock.patch.object(lock.os, 'geteuid', return_value=1000), \
                mock.patch.object(Path, 'lstat', return_value=SimpleNamespace(st_mode=0o40700, st_uid=1000)), \
                mock.patch.object(lock, 'is_live_session', return_value=False), \
                mock.patch.object(lock, 'compositor', return_value=(
                    200, self.pidfd, '1', self.path, mock.Mock(), mock.Mock())), \
                mock.patch.object(lock, 'peer', return_value=(200, 1000)), \
                mock.patch.object(lock.time, 'monotonic', clock), \
                mock.patch.object(lock, 'connect') as connect:
            waiter = connect.return_value
            waiter.recv.return_value = b'L'
            self.assertEqual(lock.main(['--suspend-from-desk']), 0)
            waiter.sendall.assert_called_once_with(b'S')
            waiter.settimeout.assert_called_once_with(lock.DESK_SUSPEND_WAIT - lock.STARTUP - lock.RETRY)
            clock.side_effect = [0, lock.STARTUP + lock.RETRY]
            waiter.reset_mock()
            self.assertEqual(lock.main(['--suspend']), 1)
            waiter.sendall.assert_not_called()

    def test_desk_sleep_reports_coverage_then_waits_for_the_unlock(self):
        for answer, expected in ((b'U', 0), (b'F', 1), (b'', 1)):
            with self.subTest(answer=answer):
                sleep, unlock = mock.MagicMock(), mock.MagicMock()
                unlock.__enter__.return_value = unlock
                sleep.recv.return_value = b'L'
                unlock.recv.return_value = answer
                order = mock.Mock()
                order.attach_mock(sleep.sendall, 'sleep')
                order.attach_mock(unlock.sendall, 'unlock')
                order.attach_mock(unlock.recv, 'unlocked')
                with mock.patch.dict(lock.os.environ, {'XDG_RUNTIME_DIR': str(self.path.parent)}), \
                        mock.patch.object(lock.os, 'geteuid', return_value=1000), \
                        mock.patch.object(Path, 'lstat', return_value=SimpleNamespace(st_mode=0o40700, st_uid=1000)), \
                        mock.patch.object(lock, 'is_live_session', return_value=False), \
                        mock.patch.object(lock, 'compositor', return_value=(
                            200, self.pidfd, '1', self.path, mock.Mock(), mock.Mock())), \
                        mock.patch.object(lock, 'peer', return_value=(200, 1000)), \
                        mock.patch.object(lock.os, 'write') as write, \
                        mock.patch.object(lock, 'connect', side_effect=[sleep, unlock]):
                    order.attach_mock(write, 'report')
                    self.assertEqual(lock.main(['--sleep-from-desk']), expected)
                self.assertEqual(order.mock_calls, [
                    mock.call.unlock(b'W'), mock.call.sleep(b'S'),
                    mock.call.report(1, lock.COVERED), mock.call.unlocked(1)])

    def test_zero_exit_without_authenticated_unlock_is_a_failure(self):
        self.locker.sendall(b'L')
        self.finish()
        self.assertEqual(lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters), b'F')

    def test_forged_unlock_without_locked_and_begin_unlock_is_a_failure(self):
        self.locker.sendall(b'U')
        self.finish()
        self.assertEqual(lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters), b'F')

    def test_pending_and_stalled_lockers_time_out(self):
        for events in (b'H', b'LH'):
            with self.subTest(events=events), mock.patch.multiple(lock, STARTUP=.01, WATCHDOG=.01):
                owner, locker = socket.socketpair()
                with owner, locker:
                    locker.sendall(events)
                    self.assertEqual(lock.run_attempt(self.pidfd, self.child, owner, self.waiters), b'F')

    def test_display_loss_ends_attempt_even_if_locker_is_running(self):
        self.locker.sendall(b'LD')
        self.assertEqual(lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters), b'D')
        os.write(self.dead, b'x')
        self.assertEqual(lock.run_attempt(self.pidfd, self.child, self.owner, self.waiters), b'D')

    def test_exit_command_goes_over_original_ipc_and_escalates_through_pidfd(self):
        self.enterContext(mock.patch.object(lock.select, 'select', return_value=([], [], [])))
        sig = self.enterContext(mock.patch.object(lock.signal, 'pidfd_send_signal'))
        lock.terminate_compositor(self.owner, self.pidfd)
        self.assertEqual(self.locker.recv(18), struct.pack('<6sII', b'i3-ipc', 4, 0) + b'exit')
        sig.assert_called_once_with(self.pidfd, lock.signal.SIGKILL)

    def test_authenticated_unlock_requests_focus_before_releasing_waiters(self):
        command = b'[app_id="^wros[.]grimoire$"] focus'
        get_tree = struct.pack('<6sII', b'i3-ipc', 0, 4)
        focus_request = struct.pack('<6sII', b'i3-ipc', len(command), 0) + command
        outside_pair = b'{"nodes":[{"focused":true},{"app_id":"wros.grimoire.view-1","focused":false}]}'
        companion = b'{"nodes":[{"app_id":"wros.grimoire.view-1","focused":true,"fullscreen_mode":1}]}'
        third_view = b'{"nodes":[{"nodes":[{"app_id":"wros.grimoire.view-3","focused":true}]}]}'
        old_companion = b'{"nodes":[{"app_id":"wros.grimoire.companion","focused":true}]}'
        success = b'[{"success":true}]'
        restored = 'restored writing focus after unlock'
        failed = 'could not restore writing focus after unlock:'
        for tree, reply, message in (
            (outside_pair, success, restored),
            (outside_pair, b'[{"success":false}]', failed),
            (outside_pair, None, failed),
            (b'invalid JSON', success, restored),
            (companion, None, 'kept companion focus after unlock'),
            (third_view, None, 'kept companion focus after unlock'),
            (old_companion, None, 'kept companion focus after unlock'),
        ):
            with self.subTest(tree=tree, reply=reply), \
                    mock.patch.object(lock.ctypes, 'CDLL') as native, \
                    mock.patch.object(lock, 'peer', return_value=(200, os.geteuid())), \
                    mock.patch.object(lock, 'run_attempt', return_value=b'U'), \
                    mock.patch.object(lock, 'reap_attempt', return_value=True), \
                    mock.patch.object(lock, 'terminate_compositor') as end, \
                    mock.patch.object(lock, '_log') as log, \
                    mock.patch.object(lock.subprocess, 'Popen', return_value=self.child):
                native.return_value.prctl.return_value = 0
                first, display = socket.socketpair()
                ipc, sway = socket.socketpair()
                with first, display, ipc, sway:
                    sway.settimeout(1)
                    sway.sendall(struct.pack('<6sII', b'i3-ipc', len(tree), 4) + tree)
                    if reply is None:
                        sway.shutdown(socket.SHUT_WR)
                    else:
                        sway.sendall(struct.pack('<6sII', b'i3-ipc', len(reply), 0) + reply)

                    def finish_unlock(_waiters):
                        request = get_tree if tree in (companion, third_view, old_companion) else get_tree + focus_request
                        with sway.makefile('rb') as stream:
                            self.assertEqual(stream.read(len(request)), request)
                            sway.setblocking(False)
                            self.assertIsNone(stream.read(1))

                    with mock.patch.object(lock.Waiters, 'finish_unlock', autospec=True,
                                           side_effect=finish_unlock) as finish:
                        self.assertEqual(lock.supervise(
                            self.path.parent, self.path, first, ipc, 200, self.pidfd,
                            self.listener, 10), 0)
                    finish.assert_called_once()
                    end.assert_not_called()
                    self.assertTrue(log.call_args.args[0].startswith(message))

    def test_retry_count_includes_locked_failures_and_stops_if_attempt_cannot_be_reaped(self):
        def display(_):
            client, server = socket.socketpair()
            server.close()
            return client

        for reaped, expected in ((True, 3), (False, 1)):
            with self.subTest(reaped=reaped), \
                    mock.patch.object(lock.ctypes, 'CDLL') as native, \
                    mock.patch.object(lock, 'peer', return_value=(200, os.geteuid())), \
                    mock.patch.object(lock, 'connect', side_effect=display), \
                    mock.patch.object(lock, 'run_attempt', return_value=b'F'), \
                    mock.patch.object(lock, 'restore_writing_focus') as focus, \
                    mock.patch.object(lock, 'reap_attempt', return_value=reaped), \
                    mock.patch.object(lock, 'terminate_compositor') as end, \
                    mock.patch.object(lock.subprocess, 'Popen', return_value=self.child) as spawn, \
                    mock.patch.object(lock, 'RETRY', 0):
                native.return_value.prctl.return_value = 0
                first, closing_peer = socket.socketpair()
                with first, closing(closing_peer):
                    self.assertEqual(lock.supervise(
                        self.path.parent, self.path, first, self.owner, 200, self.pidfd, self.listener, 10), 1)
                self.assertEqual(spawn.call_count, expected)
                focus.assert_not_called()
                end.assert_called_once_with(self.owner, self.pidfd)

    def test_never_retries_on_a_replacement_socket(self):
        with mock.patch.object(lock.ctypes, 'CDLL') as native, \
                mock.patch.object(lock, 'peer', side_effect=[(200, os.geteuid()), (201, os.geteuid())]), \
                mock.patch.object(lock, 'run_attempt', return_value=b'F'), \
                mock.patch.object(lock, 'reap_attempt', return_value=True), \
                mock.patch.object(lock, 'terminate_compositor') as end, \
                mock.patch.object(lock, 'RETRY', 0), \
                mock.patch.object(lock.subprocess, 'Popen', return_value=self.child) as spawn:
            native.return_value.prctl.return_value = 0
            first, old = socket.socketpair()
            other, new = socket.socketpair()
            with first, old, other, new, mock.patch.object(lock, 'connect', return_value=other):
                self.assertEqual(lock.supervise(
                    self.path.parent, self.path, first, self.owner, 200, self.pidfd, self.listener, 10), 1)
            spawn.assert_called_once()
            end.assert_called_once_with(self.owner, self.pidfd)

    def test_live_session_refuses_every_trigger(self):
        with mock.patch.object(lock, 'is_live_session', return_value=True), \
             mock.patch.object(lock, 'compositor') as connect:
            for args in ([], ['--suspend'], ['--suspend-from-desk'], ['--sleep-from-desk']):
                self.assertEqual(lock.main(args), 1)
        connect.assert_not_called()
