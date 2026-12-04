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
        self.waiters.send(b'U', b'W')
        self.assertEqual(manual.recv(1), b'U')
        self.assertEqual(idle.recv(1), b'U')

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

    def test_live_session_refuses_both_triggers(self):
        with mock.patch.object(lock, 'is_live_session', return_value=True), \
             mock.patch.object(lock, 'compositor') as connect:
            self.assertEqual(lock.run_lock(False), 1)
            self.assertEqual(lock.run_lock(True), 1)
        connect.assert_not_called()
