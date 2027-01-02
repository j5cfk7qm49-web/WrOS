"""Two-way readable Google Drive sync (os/scripts/wros-sync) against a real rclone
alias remote standing in for Drive. Google is never contacted."""
import contextlib
import errno
from datetime import datetime, timedelta
import hashlib
import importlib.machinery
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
module = importlib.machinery.SourceFileLoader('wros_sync', str(ROOT / 'os/scripts/wros-sync')).load_module()


def history_files(drive):
    base = drive / 'WrOS-History'
    return sorted(p.relative_to(base).as_posix() for p in base.rglob('*') if p.is_file()) if base.exists() else []


class Plan(unittest.TestCase):
    def test_every_row_of_the_decision_table(self):
        b, x, y = 'base', 'x', 'y'
        rows = {
            # path: (base, local, remote) -> action
            'local edit': ((b, x, b), 'upload'),
            'drive edit': ((b, b, y), 'download'),
            'local delete': ((b, None, b), 'delete_remote'),
            'drive delete': ((b, b, None), 'delete_local'),
            'both edit': ((b, x, y), 'park'),
            'same edit': ((b, x, x), 'adopt'),
            'unchanged': ((b, b, b), 'none'),
            'local delete, drive edit': ((b, None, y), 'download'),
            'drive delete, local edit': ((b, x, None), 'upload'),
            'new local': ((None, x, None), 'upload'),
            'new drive': ((None, None, y), 'download'),
            'new both, different': ((None, x, y), 'park'),
            'both deleted': ((b, None, None), 'forget'),
        }
        for name, ((base, local, remote), action) in rows.items():
            with self.subTest(name):
                state = lambda value: {'f.md': value} if value else {}
                self.assertEqual(module.plan(state(base), state(local), state(remote), first=False),
                                 [('f.md', action)])

    def test_a_first_sync_never_deletes_and_parks_differences(self):
        plan = dict(module.plan({}, {'a.md': 'x', 'b.md': 'x', 'c.md': 'x'}, {'a.md': 'x', 'b.md': 'y', 'd.md': 'z'},
                                first=True))
        self.assertEqual(plan, {'a.md': 'adopt', 'b.md': 'park', 'c.md': 'upload', 'd.md': 'download'})

    def test_a_drive_file_without_a_checksum_is_never_treated_as_missing(self):
        path = 'f.md'
        for first, base, local in ((True, {}, {path: 'local'}), (False, {}, {}),
                                   (False, {path: 'base'}, {path: 'base'}),
                                   (False, {path: 'base'}, {})):
            with self.subTest(first=first, base=base, local=local):
                self.assertEqual(module.plan(base, local, {path: None}, first),
                                 [(path, 'unverifiable')])


class Sync(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='wros-sync-test-')
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.book = base / 'My Book'
        (self.book / 'manuscript/01-Part').mkdir(parents=True)
        (self.book / 'manuscript/01-Part/01-Scene.md').write_text('Opening.\n\nMiddle.\n\nEnd.\n')
        (self.book / 'notes').mkdir()
        (self.book / 'notes/ideas.md').write_text('Ideas.\n')
        (self.book / 'research').mkdir()
        (self.book / 'research/map.bin').write_bytes(bytes(range(256)))
        (self.book / '.grimoire').mkdir()
        (self.book / '.grimoire/layout.json').write_text('{}')
        (self.book / 'notes/ideas (from bazzite, 2026-11-01 10-00).md').write_text('Parked.\n')
        self.drive = base / 'drive'
        self.drive.mkdir()
        backup_state = base / 'backup-state'
        backup_state.mkdir(mode=0o700)
        config = backup_state / 'rclone.conf'
        config.write_text(f'[wros-google]\ntype = alias\nremote = {self.drive}\n')
        config.chmod(0o600)
        self.service = module.Service(base / 'sync-state', backup_state)
        self.remote = self.drive / 'WrOS' / 'My Book'
        self.timeline = self.drive / 'WrOS-History' / 'My Book' / 'timeline'

    def sync(self, **kwargs):
        return self.service.sync(str(self.book), **kwargs)

    def upload_bundle(self, name, machine='laptop-a123'):
        bundle = self.book.parent / 'local.bundle'
        bundle.write_bytes(b'Local bundle bytes')
        return self.service.timeline_upload(str(self.book), machine, str(bundle), name)

    def test_r7_timeline_upload_keeps_the_checked_bundle(self):
        self.service.enable(str(self.book))
        name = '000001 2026-11-16 2140.bundle'
        bundle = self.book.parent / 'local.bundle'
        outside = self.book.parent / 'outside'
        outside.write_bytes(b'Unrelated words')
        rclone = self.service.rclone

        def replace(*args, **kwargs):
            if args[0] == 'copyto':
                bundle.rename(bundle.with_suffix('.old'))
                bundle.symlink_to(outside)
                self.assertEqual(Path(args[1]).read_bytes(), b'Local bundle bytes')
            return rclone(*args, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=replace):
            self.upload_bundle(name)
        self.assertEqual((self.timeline / 'laptop-a123' / name).read_bytes(), b'Local bundle bytes')

    def test_upload_uses_a_part_file_then_the_final_name(self):
        self.service.enable(str(self.book))
        name = '000001 2026-11-16 2140.bundle'
        machine = self.timeline / 'laptop-a123'
        rclone = self.service.rclone

        def check_part(*arguments, **kwargs):
            if arguments[0] == 'moveto':
                parts = list(machine.glob('.part-*'))
                self.assertEqual(len(parts), 1)
                self.assertEqual(parts[0].read_bytes(), b'Local bundle bytes')
                self.assertFalse((machine / name).exists())
            return rclone(*arguments, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=check_part) as remote:
            self.assertEqual(self.upload_bundle(name), {'uploaded': name})
        self.assertTrue(any(call.args[0] == 'moveto' for call in remote.call_args_list))
        self.assertEqual(list(machine.iterdir()), [machine / name])
        self.assertEqual((machine / name).read_bytes(), b'Local bundle bytes')

    def test_upload_never_replaces_an_existing_name(self):
        self.service.enable(str(self.book))
        name = '000001 2026-11-16 2140.bundle'
        final = self.timeline / 'laptop-a123' / name
        final.parent.mkdir(parents=True)
        rclone = self.service.rclone

        def create_at_move(*arguments, **kwargs):
            if arguments[0] == 'moveto':
                final.write_bytes(b'Existing history')
            return rclone(*arguments, **kwargs)

        for created_late in (False, True):
            with self.subTest(created_late=created_late):
                if not created_late:
                    final.write_bytes(b'Existing history')
                with mock.patch.object(self.service, 'rclone', side_effect=create_at_move):
                    with self.assertRaises(ValueError) as refused:
                        self.upload_bundle(name)
                self.assertEqual(str(refused.exception),
                                 'A timeline file with this name is already on Drive; nothing was replaced.')
                self.assertEqual(final.read_bytes(), b'Existing history')
                final.unlink()

    def test_interrupted_upload_retries_same_number(self):
        self.service.enable(str(self.book))
        name = '000001 2026-11-16 2140.bundle'
        machine = self.timeline / 'laptop-a123'
        rclone = self.service.rclone

        def interrupted(*arguments, **kwargs):
            if arguments[0] == 'moveto':
                raise module.Offline('Connection dropped')
            return rclone(*arguments, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=interrupted):
            with self.assertRaises(module.Offline):
                self.upload_bundle(name)
        self.assertFalse((machine / name).exists())
        parts = list(machine.glob('.part-*'))
        self.assertEqual(len(parts), 1)
        self.assertEqual(self.service.timeline_list(str(self.book)), {'machines': {}})
        self.assertEqual(self.upload_bundle(name), {'uploaded': name})
        self.assertEqual((machine / name).read_bytes(), b'Local bundle bytes')
        self.assertEqual(list(machine.glob('.part-*')), parts)
        self.assertEqual(parts[0].read_bytes(), b'Local bundle bytes')

    def test_upload_requires_matching_drive_checksum(self):
        self.service.enable(str(self.book))
        name = '000001 2026-11-16 2140.bundle'
        machine = self.timeline / 'laptop-a123'
        rclone = self.service.rclone

        def corrupt_part(*arguments, **kwargs):
            result = rclone(*arguments, **kwargs)
            if arguments[0] == 'copyto':
                next(machine.glob('.part-*')).write_bytes(b'Different bytes')
            return result

        with mock.patch.object(self.service, 'rclone', side_effect=corrupt_part):
            with self.assertRaisesRegex(ValueError, 'checksum'):
                self.upload_bundle(name)
        self.assertFalse((machine / name).exists())

    def test_upload_refuses_unsafe_names(self):
        self.service.enable(str(self.book))
        name = '000001 2026-11-16 2140.bundle'
        for machine, bundle in (('../outside', name), ('Uppercase', name), ('a' * 65, name),
                                ('laptop-a123', '../' + name), ('laptop-a123', '1.bundle')):
            with self.subTest(machine=machine, bundle=bundle):
                with self.assertRaisesRegex(ValueError, 'name'):
                    self.upload_bundle(bundle, machine)
        self.assertEqual(history_files(self.drive), [])

    def test_list_ignores_part_files(self):
        self.service.enable(str(self.book))
        self.assertEqual(self.service.timeline_list(str(self.book)), {'machines': {}})
        machine = self.timeline / 'laptop-a123'
        machine.mkdir(parents=True)
        for name in ('000002 2026-11-15 2300.bundle', '000001 2026-11-16 2140.bundle',
                     '.part-000003 2026-11-17 0200.bundle', '123.bundle'):
            (machine / name).write_bytes(b'Bundle bytes')
        parts_only = self.timeline / 'desktop-b234'
        parts_only.mkdir()
        (parts_only / '.part-retry').write_bytes(b'Still staging')
        invalid = self.timeline / 'Invalid'
        invalid.mkdir()
        (invalid / '000001 2026-11-16 2140.bundle').write_bytes(b'Bundle bytes')
        self.assertEqual(self.service.timeline_list(str(self.book)), {'machines': {'laptop-a123': [1, 2]}})

    def test_fetch_copies_every_machine(self):
        self.service.enable(str(self.book))
        sources = [
            ('desktop-b234', 1, '000001 2026-11-18 0200.bundle'),
            ('laptop-a123', 1, '000001 2026-11-16 2140.bundle'),
            ('laptop-a123', 2, '000002 2026-11-15 2300.bundle'),
        ]
        for machine, _, name in sources:
            source = self.timeline / machine / name
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_text(f'{machine}/{name}')
        (self.timeline / 'laptop-a123' / '.part-unused').write_bytes(b'Unfinished')
        into = self.book.parent / 'bundles'
        into.mkdir()
        (into / 'laptop-a123').symlink_to(self.book, target_is_directory=True)
        result = self.service.timeline_fetch(str(self.book), str(into))
        self.assertEqual([(b['machine'], b['number']) for b in result['bundles']],
                         [(machine, number) for machine, number, _ in sources])
        for entry, (machine, _, name) in zip(result['bundles'], sources):
            path = Path(entry['path'])
            self.assertTrue(path.resolve().is_relative_to(into.resolve()))
            self.assertEqual(path.name, name)
            self.assertEqual(path.read_text(), f'{machine}/{name}')
        self.assertEqual(list(self.book.glob('*.bundle')), [])

    def test_fetch_refuses_a_linked_destination(self):
        self.service.enable(str(self.book))
        self.upload_bundle('000001 2026-11-16 2140.bundle')
        into = self.book.parent / 'bundles'
        into.symlink_to(self.book, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, 'destination'):
            self.service.timeline_fetch(str(self.book), str(into))
        self.assertEqual(list(self.book.rglob('*.bundle')), [])

    def test_timeline_requests_use_op_and_the_operation_lock(self):
        self.service.enable(str(self.book))
        state = self.service.state

        def call(op, **fields):
            request = {'op': op, 'project': str(self.book), **fields}
            stdin = mock.Mock(buffer=io.BytesIO(json.dumps(request).encode()))
            with mock.patch.object(module.sys, 'stdin', stdin), \
                    mock.patch('sys.stdout', new_callable=io.StringIO) as stdout:
                module.main()
            return json.loads(stdout.getvalue())

        with mock.patch.dict(module.os.environ, {'WROS_SYNC_STATE_DIR': str(state),
                                               'WROS_BACKUP_STATE_DIR': str(self.service.config.parent)}), \
                mock.patch.object(module.os, 'geteuid', return_value=1000), \
                mock.patch.object(module.signal, 'signal'):
            with (state / 'operation.lock').open('wb') as lock:
                module.fcntl.flock(lock, module.fcntl.LOCK_EX | module.fcntl.LOCK_NB)
                with self.assertRaises(BlockingIOError):
                    call('timeline-list')
            self.assertEqual(call('timeline-list'), {'ok': True, 'data': {'machines': {}}})
            bundle = self.book.parent / 'local.bundle'
            bundle.write_bytes(b'Local bundle bytes')
            name = '000001 2026-11-16 2140.bundle'
            self.assertEqual(call('timeline-upload', machine='laptop-a123', bundle=str(bundle), name=name),
                             {'ok': True, 'data': {'uploaded': name}})
            reply = call('timeline-fetch', into=str(self.book.parent / 'bundles'))
            self.assertTrue(reply['ok'])
            self.assertEqual(len(reply['data']['bundles']), 1)
            entry = reply['data']['bundles'][0]
            self.assertEqual((entry['machine'], entry['number']), ('laptop-a123', 1))
            self.assertEqual(Path(entry['path']).read_bytes(), bundle.read_bytes())

    def test_forgetting_clears_the_history_on_drive_and_what_sync_keeps(self):
        self.assertEqual(self.service.forget(str(self.book)), {'cleared': False})
        self.service.enable(str(self.book))
        self.sync()
        self.upload_bundle('000001 2026-11-16 2140.bundle')
        dated = self.drive / 'WrOS-History/My Book/2026-12-24/notes/ideas (10-00-00 from Drive).md'
        other = self.drive / 'WrOS-History/My Book 2/2026-12-24/notes/ideas.md'
        for path in (dated, other):
            path.parent.mkdir(parents=True)
            path.write_text('Zanzibar.\n')
        identity = json.loads((self.book / '.grimoire/sync.json').read_text())
        home = self.service.state / identity['project_id']
        self.assertTrue((home / 'base/notes/ideas.md').is_file())
        live = {p: p.read_bytes() for p in self.remote.rglob('*') if p.is_file()}
        with mock.patch.object(self.service, 'rclone', wraps=self.service.rclone) as rclone:
            self.assertEqual(self.service.forget(str(self.book)), {'cleared': True})
        purge = next(c.args for c in rclone.call_args_list if c.args[0] == 'purge')
        self.assertIn('--drive-use-trash=false', purge)
        self.assertFalse((self.drive / 'WrOS-History/My Book').exists())
        self.assertTrue(other.is_file(), 'another project lost its history')
        self.assertFalse((home / 'base').exists())
        self.assertEqual({p: p.read_bytes() for p in self.remote.rglob('*') if p.is_file()}, live)
        # Once more, with nothing left there, and then an ordinary sync.
        self.assertEqual(self.service.forget(str(self.book)), {'cleared': True})
        (self.book / 'notes/ideas.md').write_text('More ideas.\n')
        self.assertEqual(self.sync()['uploaded'], 1)

    def test_a_conflict_after_a_forget_has_no_agreed_text(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        (self.book / scene).write_text('Opening, mine.')
        (self.remote / scene).write_text('Opening, theirs.')
        [pending] = self.sync()['pending']
        self.assertTrue(Path(pending['merge_base']).is_file())
        self.service.forget(str(self.book))
        for _ in range(2):
            self.assertEqual(self.sync()['pending'], [pending | {'merge_base': None}])
        self.assertEqual((self.book / pending['parked']).read_text(), 'Opening, theirs.')

    def test_r9_forget_clears_what_an_upload_left_when_it_was_cut_off(self):
        self.service.enable(str(self.book))
        self.sync()
        identity = json.loads((self.book / '.grimoire/sync.json').read_text())
        home = self.service.state / identity['project_id']
        left = home / '.upload-abc12345/upload'
        left.parent.mkdir()
        left.write_text('Zanzibar.\n')
        self.assertEqual(self.service.forget(str(self.book)), {'cleared': True})
        self.assertFalse(left.parent.exists())
        self.assertTrue(home.is_dir())

    def test_r5_forget_clears_history_after_the_live_folder_is_removed(self):
        self.service.enable(str(self.book))
        self.sync()
        self.upload_bundle('000001 2026-11-16 2140.bundle')
        history = self.drive / 'WrOS-History/My Book'
        self.assertTrue(history.is_dir())
        shutil.rmtree(self.remote)
        self.assertEqual(self.service.forget(str(self.book)), {'cleared': True})
        self.assertFalse(history.exists())
        self.assertFalse(self.remote.exists())

    def test_nothing_is_forgotten_in_a_folder_of_somebody_else_or_offline(self):
        self.service.enable(str(self.book))
        self.sync()
        self.upload_bundle('000001 2026-11-16 2140.bundle')
        rclone = self.service.rclone

        def offline(*arguments, **options):
            if arguments[0] == 'purge':
                return mock.Mock(returncode=1, stderr=b'dial tcp: no such host')
            return rclone(*arguments, **options)
        with mock.patch.object(self.service, 'rclone', side_effect=offline), \
                self.assertRaises(module.Offline):
            self.service.forget(str(self.book))
        with mock.patch.object(self.service, 'marker', return_value='somebody'), \
                self.assertRaisesRegex(ValueError, 'another'):
            self.service.forget(str(self.book))
        self.assertEqual(len(list(self.timeline.rglob('*.bundle'))), 1)

    def test_remote_paths_must_stay_inside_the_book(self):
        for path in ('/outside.md', '../outside.md', 'notes/../../outside.md',
                     'notes//scene.md', 'notes\\scene.md', ''):
            with self.subTest(path=path), mock.patch.object(self.service, 'rclone') as remote:
                remote.return_value.returncode = 0
                remote.return_value.stdout = json.dumps([{'Path': path, 'Hashes': {'md5': 'a'}}]).encode()
                with self.assertRaisesRegex(ValueError, 'path'):
                    self.service.scan_remote('My Book')

    def test_duplicate_drive_names_are_unverifiable(self):
        rows = [{'Path': 'scene.md', 'Hashes': {'md5': digest}} for digest in ('a', 'b')]
        with mock.patch.object(self.service, 'rclone') as remote:
            remote.return_value.returncode = 0
            remote.return_value.stdout = json.dumps(rows).encode()
            self.assertEqual(self.service.scan_remote('My Book'), {'scene.md': None})

    def test_project_identity_cannot_choose_paths_outside_sync_state(self):
        for project_id, folder in (('../outside', 'My Book'), ('/tmp/outside', 'My Book'),
                                   ('12345678-1234-1234-1234-123456789abc', '../outside')):
            with self.subTest(project_id=project_id, folder=folder):
                (self.book / '.grimoire/sync.json').write_text(json.dumps({
                    'version': 1, 'project_id': project_id, 'drive_folder': folder,
                }))
                with mock.patch.object(self.service, 'rclone') as remote:
                    with self.assertRaisesRegex(ValueError, 'identity'):
                        self.service.enable(str(self.book))
                    remote.assert_not_called()

    def test_first_sync_uploads_the_book_but_no_hidden_or_parked_files(self):
        enabled = self.service.enable(str(self.book))
        self.assertEqual(enabled['drive_folder'], 'My Book')
        identity = json.loads((self.book / '.grimoire/sync.json').read_text())
        self.assertEqual(json.loads((self.remote / '.wros-sync.json').read_text())['project_id'], identity['project_id'])
        result = self.sync()
        self.assertEqual((result['status'], result['uploaded']), ('synced', 3))
        uploaded = sorted(p.relative_to(self.remote).as_posix() for p in self.remote.rglob('*') if p.is_file())
        self.assertEqual(uploaded, ['.wros-sync.json', 'manuscript/01-Part/01-Scene.md', 'notes/ideas.md',
                                    'research/map.bin'])
        self.assertEqual(self.sync()['uploaded'], 0)

    def test_first_sync_after_drive_import_keeps_identity_and_changes_nothing(self):
        # Materialize an existing Drive book, then record its marker's identity before enable.
        self.remote = self.drive / 'WrOS' / 'Clip says Hello World.'
        shutil.copytree(self.book, self.remote)
        identity = {'version': 1, 'project_id': '12345678-1234-4234-8234-123456789abc',
                    'drive_folder': self.remote.name}
        (self.remote / '.wros-sync.json').write_text(json.dumps({
            'version': 1, 'project_id': identity['project_id'],
        }))
        shutil.rmtree(self.book)
        self.book = self.book.with_name('Imported book 2')
        shutil.copytree(self.remote, self.book)
        (self.book / '.grimoire/sync.json').write_text(json.dumps(identity))
        before = {p.relative_to(self.remote): p.read_bytes()
                  for p in self.remote.rglob('*') if p.is_file()}
        enabled = self.service.enable(str(self.book))
        self.assertEqual(enabled['drive_folder'], identity['drive_folder'])
        self.assertEqual(json.loads((self.book / '.grimoire/sync.json').read_text()), identity)
        with mock.patch.object(self.service, 'rclone', wraps=self.service.rclone) as rclone:
            result = self.sync()
        self.assertEqual((result['status'], result['uploaded'], result['downloaded'],
                          result['deleted'], result['parked'], result['pending']),
                         ('synced', 0, 0, 0, [], []))
        self.assertFalse(any(call.args[0] in ('copyto', 'moveto', 'deletefile', 'rcat')
                             for call in rclone.call_args_list))
        self.assertEqual({p.relative_to(self.remote): p.read_bytes()
                          for p in self.remote.rglob('*') if p.is_file()}, before)
        self.assertEqual(history_files(self.drive), [])

        home = self.service.state / identity['project_id']
        scene = 'manuscript/01-Part/01-Scene.md'
        self.assertEqual(json.loads((home / 'base.json').read_text()), {
            path: module.digests(self.book / path)[0]
            for path in (scene, 'notes/ideas.md', 'research/map.bin')
        })

        revised = 'Opening, revised right after import.\n'
        (self.book / scene).write_text(revised)
        result = self.sync()
        self.assertEqual((result['status'], result['uploaded'], result['parked'], result['pending']),
                         ('synced', 1, [], []))
        self.assertEqual((self.remote / scene).read_text(), revised)

    def test_missing_drive_checksum_preserves_both_versions_and_reports_the_skip(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        local, remote = self.book / scene, self.remote / scene
        before = local.read_bytes()
        remote.write_bytes(b'Drive revision')
        listing = self.service.scan_remote('My Book')
        listing[scene] = None

        with mock.patch.object(self.service, 'scan_remote', return_value=listing):
            result = self.sync()
        self.assertEqual(result['skipped'], [scene])
        self.assertIn('without a Google Drive checksum', result['message'])
        self.assertEqual(result['deleted'], 0)
        self.assertEqual(local.read_bytes(), before)
        self.assertEqual(remote.read_bytes(), b'Drive revision')

    def test_r4_sync_waits_for_conversion(self):
        self.service.enable(str(self.book))
        fd = os.open(self.book, os.O_RDONLY)
        try:
            module.fcntl.flock(fd, module.fcntl.LOCK_EX)
            with self.assertRaisesRegex(ValueError, 'moving'):
                self.sync()
        finally:
            os.close(fd)
        self.sync()

    def test_a_drive_without_locks_still_syncs(self):
        self.service.enable(str(self.book))
        (self.book / 'notes/New.md').write_text('Words.')
        for error in (errno.ENOLCK, errno.EOPNOTSUPP, errno.EBADF):
            with self.subTest(error=error), \
                    mock.patch.object(module.fcntl, 'flock', side_effect=OSError(error, 'No locks here')):
                self.sync()
                self.assertEqual((self.remote / 'notes/New.md').read_text(), 'Words.')

    def test_a_name_like_letter_from_dad_is_no_parked_copy(self):
        own = {'notes/Letter (from Dad).md': 'Dear all.', 'notes/Trip (from Oslo, 2026) notes.md': 'Snow.'}
        parked = {f'notes/ideas (from {rest}.md': 'Parked.' for rest in (
            'a (borrowed) laptop, 2026-11-01 10-00)', 'Drive, 2026-11-01 10-00) 12', 'Drive, 2026-11-16)')}
        parked['notes/plan (from my.laptop, 2026-11-01 10-00)'] = 'Parked.'
        self.write_files(self.book, own | parked)
        self.service.enable(str(self.book))
        self.sync()
        there = {p.relative_to(self.remote).as_posix() for p in self.remote.rglob('*')}
        self.assertEqual(there & (own | parked).keys(), own.keys())
        (self.remote / 'notes/Letter (from Dad).md').write_text('Dear everybody.')
        self.assertEqual(self.sync()['downloaded'], 1)
        self.assertEqual((self.book / 'notes/Letter (from Dad).md').read_text(), 'Dear everybody.')

    def test_a_project_that_moved_to_the_new_format_stays_as_it_was_on_drive(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        (self.book / '.grimoire/moved-to-new-format.json').write_text('{}')
        (self.book / scene).write_text('Written in the old project.\n')
        with self.assertRaisesRegex(ValueError, 'moved to the new format'):
            self.service.enable(str(self.book))
        with self.assertRaisesRegex(ValueError, 'moved to the new format'):
            self.sync()
        self.assertEqual((self.remote / scene).read_text(), 'Opening.\n\nMiddle.\n\nEnd.\n')

    def write_files(self, root, files):
        for path, text in files.items():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text)

    def typst_files(self, root):
        return {p.relative_to(root).as_posix(): p.read_text() for p in (root / 'typst').rglob('*') if p.is_file()}

    def test_r2_generated_copies_do_not_fill_the_remote_limit(self):
        self.service.enable(str(self.book))
        self.sync()
        self.write_files(self.remote, {'typst/wros.typ': 'Helpers.', 'typst/old.typ': 'Old.' * 10000})
        with mock.patch.object(module, 'MAX_BYTES', 20000):
            self.assertEqual(self.sync()['status'], 'synced')

    def test_the_typst_copies_wros_makes_stay_out_of_the_sync(self):
        copies = {'typst/wros.typ': 'Helpers.', 'typst/manuscript/01-Part/01-Scene.typ': 'Opening.'}
        self.write_files(self.book, copies)
        self.write_files(self.book, {'research/typst/wros.typ': 'Mine.', 'research/typst/paper.typ': 'Mine too.'})
        self.service.enable(str(self.book))
        self.assertEqual(self.sync()['uploaded'], 5)
        self.assertFalse((self.remote / 'typst').exists())
        # Only the folder at the top is WrOS's.
        self.assertEqual((self.remote / 'research/typst/paper.typ').read_text(), 'Mine too.')
        theirs = {'typst/wros.typ': 'Other helpers.', 'typst/notes/ideas.typ': 'From another laptop.'}
        self.write_files(self.remote, theirs)
        (self.remote / 'research/typst/paper.typ').write_text('From the phone.')
        result = self.sync()
        self.assertEqual((result['status'], result['downloaded'], result['parked']), ('synced', 1, []))
        self.assertEqual((self.book / 'research/typst/paper.typ').read_text(), 'From the phone.')
        self.assertEqual(self.typst_files(self.book), copies)
        self.assertEqual(self.typst_files(self.remote), theirs)

    def test_typst_copies_an_earlier_sync_took_along_are_left_where_they_are(self):
        copies = {'typst/wros.typ': 'Helpers.'} | {f'typst/notes/{n}.typ': f'Note {n}.' for n in range(7)}
        changed = {path: text + ' Changed.' for path, text in copies.items()}
        note = self.book / 'notes/ideas.md'
        self.service.enable(str(self.book))
        self.sync()
        state = self.service.state / self.service.identity(self.book)['project_id'] / 'base.json'
        for name, here, there in (('gone here', {}, copies), ('gone on Drive', copies, {}), ('gone on both', {}, {}),
                                  ('one left here', {'typst/wros.typ': 'Helpers.'}, copies),
                                  ('changed here', changed, copies), ('changed on Drive', copies, changed),
                                  ('changed on both', changed, {path: 'Other.' for path in copies})):
            with self.subTest(name):
                for root, files in ((self.book, here), (self.remote, there)):
                    shutil.rmtree(root / 'typst', ignore_errors=True)
                    self.write_files(root, files)
                base = json.loads(state.read_text())
                state.write_text(json.dumps(base | {
                    path: hashlib.md5(text.encode()).hexdigest() for path, text in copies.items()}))
                note.write_text(f'Ideas, {name}.')
                result = self.sync()
                self.assertEqual((result['status'], result['deletes'], result['uploaded'], result['downloaded'],
                                  result['deleted'], result['parked']), ('synced', 0, 1, 0, 0, []))
                self.assertEqual((self.remote / 'notes/ideas.md').read_text(), f'Ideas, {name}.')
                self.assertEqual((self.typst_files(self.book), self.typst_files(self.remote)), (here, there))
                self.assertEqual([p for p in json.loads(state.read_text()) if p.startswith('typst/')], [])

    def test_a_link_among_the_typst_copies_never_stops_the_sync(self):
        sign = {'typst/wros.typ': 'Helpers.'}
        self.service.enable(str(self.book))
        self.sync()
        for name in ('only Drive has the sign', 'only the marker says so'):
            with self.subTest(name):
                if name.startswith('only Drive'):
                    self.write_files(self.remote, sign)
                else:
                    shutil.rmtree(self.remote / 'typst')
                    shutil.rmtree(self.book / 'typst')
                    self.write_files(self.book, sign)
                    self.sync()
                    shutil.rmtree(self.book / 'typst')
                # This folder stays out of the sync, so anything can be in it.
                (self.book / 'typst').mkdir()
                (self.book / 'typst/assets').symlink_to(self.drive, target_is_directory=True)
                (self.book / 'notes/ideas.md').write_text(f'Ideas, {name}.')
                result = self.sync()
                self.assertEqual((result['status'], result['uploaded'], result['downloaded']), ('synced', 1, 0))
                self.assertEqual((self.remote / 'notes/ideas.md').read_text(), f'Ideas, {name}.')

    def test_what_an_earlier_sync_left_among_the_typst_copies_stays_there(self):
        parked = 'typst/notes/ideas (from Drive, 2026-11-16 21-40).typ'
        files = {'typst/wros.typ': 'Helpers.', 'typst/notes/ideas.typ': 'Ideas.', parked: 'Ideas from Drive.',
                 'typst/notes/.wros-sync-0123456789abcdef-ideas.typ': 'Older ideas.'}
        self.write_files(self.book, files)
        self.service.enable(str(self.book))
        home = self.service.state / self.service.identity(self.book)['project_id']
        home.mkdir()
        (home / 'pending.json').write_text(json.dumps([
            {'path': 'typst/notes/ideas.typ', 'parked': parked, 'merge_base': None}]))
        result = self.sync()
        # Nobody is asked to settle a conflict between two copies.
        self.assertEqual((result['status'], result['pending'], result['changed']), ('synced', [], []))
        self.assertEqual(self.typst_files(self.book), files)

    def test_a_typst_folder_the_writer_made_syncs_and_what_it_replaces_is_kept(self):
        path = 'typst/paper.typ'
        self.write_files(self.book, {path: 'My paper.'})
        self.service.enable(str(self.book))
        self.assertEqual(self.sync()['uploaded'], 4)
        (self.remote / path).write_text('My paper, on the phone.')
        self.assertEqual(self.sync(timeline=True)['downloaded'], 1)
        self.assertEqual((self.book / path).read_text(), 'My paper, on the phone.')
        # The timeline has nothing from this folder, so the earlier version has to go to History.
        history = history_files(self.drive)
        self.assertEqual(len(history), 1, history)
        self.assertEqual((self.drive / 'WrOS-History' / history[0]).read_text(), 'My paper.')

    def test_the_drive_marker_says_that_a_project_has_a_book_file(self):
        marker = self.remote / '.wros-sync.json'
        says = lambda: json.loads(marker.read_text()).get('book_file')
        self.service.enable(str(self.book))
        self.assertIsNone(says())
        self.sync()
        # The copies it makes are on the laptop only, so an import has nothing else to go by.
        self.write_files(self.book, {'typst/wros.typ': 'Helpers.'})
        self.sync()
        self.assertIs(says(), True)
        # Another laptop has imported it and hasn't made its copies yet.
        shutil.rmtree(self.book / 'typst')
        self.sync()
        self.assertIs(says(), True)
        self.service.enable(str(self.book))
        self.assertIs(says(), True)
        project_id = json.loads((self.book / '.grimoire/sync.json').read_text())['project_id']
        self.assertEqual(json.loads(marker.read_text())['project_id'], project_id)
        # Only the record of an earlier sync can know it too, and it forgets that right after.
        marker.write_text(json.dumps({'version': 1, 'project_id': project_id}))
        self.service.book_files.clear()
        state = self.service.state / project_id / 'base.json'
        state.write_text(json.dumps(json.loads(state.read_text()) | {'typst/wros.typ': '0' * 32}))
        (self.book / 'notes/ideas.md').write_text('Written since.')
        self.sync()
        self.assertIs(says(), True)
        # It's written when it changes, not every time.
        with mock.patch.object(self.service, 'rclone', wraps=self.service.rclone) as rclone:
            self.sync()
        self.assertFalse(any(call.args[0] == 'rcat' for call in rclone.call_args_list))

    def test_an_export_that_sync_replaces_is_kept(self):
        path = 'exports/Draft.md'
        self.write_files(self.book, {path: 'As I left it.'})
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / path).write_text('From the phone.')
        self.assertEqual(self.sync(timeline=True)['downloaded'], 1)
        # The timeline leaves exports out, so the earlier version has to go to History.
        history = history_files(self.drive)
        self.assertEqual(len(history), 1, history)
        self.assertEqual((self.drive / 'WrOS-History' / history[0]).read_text(), 'As I left it.')

    def test_upload_updates_the_live_file_without_a_history_copy(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        revised = 'Opening, revised.\n\nMiddle.\n\nEnd.\n'
        (self.book / scene).write_text(revised)
        with mock.patch.object(self.service, 'rclone', wraps=self.service.rclone) as rclone:
            self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual((self.remote / scene).read_text(), revised)
        self.assertEqual(history_files(self.drive), [])
        self.assertEqual(list((self.remote / 'manuscript/01-Part').iterdir()), [self.remote / scene])
        self.assertFalse(any(call.args[0] == 'moveto' for call in rclone.call_args_list))
        self.assertEqual(self.sync()['uploaded'], 0)

    def test_local_replacements_and_remote_deletions_still_go_to_history(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/ideas.md').write_text('Ideas from the phone.\n')
        self.assertEqual(self.sync()['downloaded'], 1)
        self.assertEqual((self.book / 'notes/ideas.md').read_text(), 'Ideas from the phone.\n')
        (self.book / 'manuscript/01-Part/01-Scene.md').write_text('Opening, revised.\n\nMiddle.\n\nEnd.\n')
        self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual((self.remote / 'manuscript/01-Part/01-Scene.md').read_text(),
                         'Opening, revised.\n\nMiddle.\n\nEnd.\n')
        history = history_files(self.drive)
        self.assertEqual(len(history), 1, history)
        self.assertTrue(any('ideas (' in h and 'from WrOS).md' in h for h in history), history)
        (self.book / 'notes/ideas.md').unlink()
        self.assertEqual(self.sync()['deleted'], 1)
        self.assertFalse((self.remote / 'notes/ideas.md').exists())
        self.assertEqual(len(history_files(self.drive)), 2)

    def test_r3_a_save_after_the_checkpoint_is_not_discarded(self):
        self.service.enable(str(self.book))
        self.sync()
        path = 'notes/ideas.md'
        local, remote = self.book / path, self.remote / path
        original = local.read_bytes()
        local.write_text('At the checkpoint.')
        self.service.checkpoint_ns = local.stat().st_ctime_ns
        # An undo can put the scene back at the last sync's version.
        local.write_bytes(original)
        remote.write_text('From Drive.')
        result = self.sync(timeline=True)
        self.assertIn(path, result['skipped'])
        self.assertEqual(local.read_bytes(), original)

    def test_r5_a_future_change_time_keeps_history_and_allows_drive_changes(self):
        self.service.enable(str(self.book))
        self.sync()
        for remove in (False, True):
            with self.subTest(remove=remove):
                path = 'notes/ideas.md'
                local, remote = self.book / path, self.remote / path
                before = local.read_bytes()
                clock = local.stat().st_ctime_ns - 1
                self.service.checkpoint_ns = clock - 1
                if remove:
                    remote.unlink()
                else:
                    remote.write_text('Changed on Drive.')
                with mock.patch.object(module.time, 'time_ns', return_value=clock):
                    result = self.sync(timeline=True, allow_deletes=remove)
                self.assertNotIn(path, result['skipped'])
                history = self.drive / 'WrOS-History'
                self.assertTrue(any(p.read_bytes() == before for p in history.rglob('*.md')))
                if remove:
                    self.assertFalse(local.exists())
                else:
                    self.assertEqual(local.read_text(), 'Changed on Drive.')

    def test_history_copies_only_without_timeline_entry(self):
        self.service.enable(str(self.book))
        self.sync()
        path = 'notes/ideas.md'
        local, remote = self.book / path, self.remote / path

        remote.write_text('First phone edit.\n')
        self.assertEqual(self.sync(timeline=True)['downloaded'], 1)
        self.assertEqual(local.read_text(), 'First phone edit.\n')
        self.assertEqual(history_files(self.drive), [])

        remote.write_text('Second phone edit.\n')
        self.assertEqual(self.sync(timeline=False)['downloaded'], 1)
        self.assertEqual(local.read_text(), 'Second phone edit.\n')
        history = history_files(self.drive)
        self.assertEqual(len(history), 1, history)
        self.assertEqual((self.drive / 'WrOS-History' / history[0]).read_text(), 'First phone edit.\n')

    def test_reply_lists_changed_files(self):
        self.service.enable(str(self.book))
        self.assertEqual(self.sync()['changed'], [])
        downloaded, added = 'manuscript/01-Part/01-Scene.md', 'notes/new.md'
        deleted_here, deleted_on_drive = 'notes/ideas.md', 'research/map.bin'
        (self.remote / downloaded).write_text('Edited on Drive.\n')
        (self.remote / added).write_text('Added on Drive.\n')
        (self.book / deleted_here).unlink()
        (self.remote / deleted_on_drive).unlink()
        with mock.patch.object(self.service, 'rclone', wraps=self.service.rclone) as rclone:
            reply = self.sync(timeline=True)
        self.assertEqual((reply['status'], reply['downloaded'], reply['deleted']), ('synced', 2, 2))
        self.assertEqual(reply['changed'], [downloaded, added, deleted_on_drive])
        self.assertFalse((self.book / deleted_on_drive).exists())
        self.assertFalse((self.remote / deleted_here).exists())
        self.assertEqual([call.args for call in rclone.call_args_list if call.args[0] == 'deletefile'],
                         [('deletefile', module.REMOTE + f'WrOS/My Book/{deleted_here}', '--drive-use-trash=true')])
        self.assertEqual(history_files(self.drive), [])
        self.assertEqual(self.sync(timeline=True)['changed'], [])

    def test_rc36_relinked_restore_uses_history_instead_of_uploading_over_drive(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        newer = (self.remote / scene).read_bytes()
        link = self.book / '.grimoire/sync.json'
        link.rename(link.with_name('restore-sync.json'))
        (self.book / scene).write_text('older copy')
        self.service.enable(str(self.book))
        # A crash can leave the hint beside the finished link. Enabling again clears it.
        hint = link.with_name('restore-sync.json')
        hint.write_bytes(link.read_bytes())
        linked = json.loads(link.read_text())
        self.service.enable(str(self.book))
        self.assertFalse(hint.exists())
        self.assertEqual(json.loads(link.read_text()), linked)
        for _ in range(2):
            result = self.sync()
            self.assertEqual((result['status'], result['uploaded'], result['parked']), ('synced', 0, []))
            self.assertEqual((self.remote / scene).read_bytes(), newer)
            self.assertEqual((self.book / scene).read_text(), 'older copy')
        history = list((self.book / '.grimoire/history').rglob('*.md'))
        self.assertEqual([file.read_bytes() for file in history], [newer])
        self.assertIn('from-drive', history[0].name)
        self.assertEqual(json.loads(link.read_text())['version'], 2)  # rc35 refuses this link
        # Power went after the kept version was saved and before the base noted it, whether
        # this was the first one kept or a newer one.
        record = next(self.service.state.glob('*/restored.json')).with_name('base.json')
        others = json.loads(record.read_text())
        del others[scene]
        restored = record.with_name('restored.json')
        kept = restored.read_text()
        for interrupted in (others, others | {scene: 'e' * 32}):
            (self.remote / scene).write_bytes(newer)
            record.write_text(json.dumps(interrupted))
            restored.write_text(kept)
            (self.book / scene).write_text('intentional new revision')
            result = self.sync()
            self.assertEqual((result['uploaded'], result['pending']), (1, []))
        self.assertNotIn(scene, json.loads(restored.read_text()))
        # Power goes during an upload, after any of its records. The phone then brings the kept
        # version back before the next sync or after it, and that must not be undone.
        real = module.write_private
        for stop, writes, repaired in (('restored.json', 1, False), ('base.json', 1, False),
                                       ('restored.json', 2, False), ('restored.json', 1, True)):
            left = [writes]
            (self.remote / scene).write_bytes(newer)
            record.write_text(json.dumps(others | {scene: module.digests(self.remote / scene)[0]}))
            restored.write_text(kept)
            (self.book / scene).write_text(f'revision until {stop}')

            def cut(path, data):
                real(path, data)
                left[0] -= path.name == stop
                if not left[0]:
                    raise KeyboardInterrupt

            with mock.patch.object(module, 'write_private', cut), self.assertRaises(KeyboardInterrupt):
                self.sync()
            if repaired:
                self.sync()
            (self.remote / scene).write_bytes(newer)
            self.assertEqual(self.sync()['downloaded'], 1)
            self.assertEqual((self.remote / scene).read_bytes(), newer)
        # A version saved to History but never recorded isn't saved there twice.
        kept_files = list((self.book / '.grimoire/history').rglob('*from-drive*.md'))
        self.assertEqual(len({f.read_bytes() for f in kept_files}), len(kept_files))
        (self.remote / scene).write_text('intentional new revision')
        self.assertEqual((self.remote / scene).read_text(), 'intentional new revision')

    def test_an_edit_after_an_interrupted_reconnect_still_reaches_drive(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        newer = (self.remote / scene).read_bytes()
        link = self.book / '.grimoire/sync.json'
        link.rename(link.with_name('restore-sync.json'))
        (self.book / scene).write_text('older copy')
        self.service.enable(str(self.book))
        real = self.service.save_drive_history

        def cut(*args):
            real(*args)
            raise KeyboardInterrupt

        with mock.patch.object(self.service, 'save_drive_history', cut), self.assertRaises(KeyboardInterrupt):
            self.sync()
        (self.book / scene).write_text('edited after the power cut')
        synced = []
        with mock.patch.object(module, 'sync_directory', synced.append):
            result = self.sync()
        folder = next((self.book / '.grimoire/history').rglob('*-from-drive-*.md')).parent
        self.assertIn(folder, synced)  # the copy is reused, once it is sure to stay
        self.assertEqual((result['uploaded'], result['skipped']), (0, [scene]))
        self.assertEqual((self.remote / scene).read_bytes(), newer)
        self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual((self.remote / scene).read_text(), 'edited after the power cut')
        self.assertEqual([f.read_bytes() for f in folder.glob('*from-drive*')], [newer])

    def test_the_conflict_list_allows_for_the_longest_name_a_copy_can_get(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.book / 'notes/ideas.md').write_text('Mine.\n')
        (self.remote / 'notes/ideas.md').write_text('Theirs.\n')
        real, rename, tries, sizes = module.state_bytes, module.rename_with, [0], []

        def taken(source, target, flags):
            tries[0] += 'from Drive' in target.name
            if 'from Drive' in target.name and tries[0] <= 1000:
                raise FileExistsError(17, 'File exists')
            return rename(source, target, flags)

        def measured(name, value, held=0):
            data = real(name, value, held)
            if name == 'pending.json' and value:
                sizes.append(len(data))
            return data

        with mock.patch.object(module, 'rename_with', taken), mock.patch.object(module, 'state_bytes', measured):
            parked = self.sync()['parked']
        self.assertTrue(parked[0].endswith(' 1001.md'), parked)
        self.assertGreaterEqual(sizes[0], max(sizes[1:]))

    def test_what_is_settled_is_noted_before_anything_can_fail(self):
        self.service.enable(str(self.book))
        gone, other = self.book / 'notes/a-gone.md', self.book / 'notes/other.md'
        gone.write_text('Both sides delete this.')
        other.write_text('One.')
        self.sync()
        gone.unlink()
        (self.remote / 'notes/a-gone.md').unlink()
        other.write_text('Two.')
        with mock.patch.object(self.service, 'remote_unchanged', side_effect=module.Offline('Offline.')):
            self.assertEqual(self.sync()['status'], 'offline')
        gone.write_text('Both sides delete this.')
        self.assertEqual(self.sync()['deleted'], 0)
        self.assertEqual((self.remote / 'notes/a-gone.md').read_text(), 'Both sides delete this.')
        self.assertTrue(gone.exists())

        # The same when settling the next file is what fails.
        gone.unlink()
        (self.remote / 'notes/a-gone.md').unlink()
        for name in ('b-same.md', 'c-same.md'):
            for side in (self.book, self.remote):
                (side / 'notes' / name).write_text('Added to both.')
        real = module.write_private

        def full(path, data):
            if path.name == 'c-same.md':
                raise OSError(28, 'No space left')
            real(path, data)

        with mock.patch.object(module, 'write_private', full), self.assertRaises(OSError):
            self.sync()
        noted = json.loads(next(self.service.state.glob('*/base.json')).read_text())
        self.assertNotIn('notes/a-gone.md', noted)
        self.assertIn('notes/b-same.md', noted)
        gone.write_text('Both sides delete this.')
        self.assertEqual((self.sync()['deleted'], gone.exists()), (0, True))

    def test_a_conflict_listed_just_before_a_power_cut_is_settled_once(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        note.write_text('Mine.\n')
        (self.remote / 'notes/ideas.md').write_text('Theirs.\n')
        real = module.write_private

        def cut(path, data):
            real(path, data)
            if path.name == 'pending.json':
                raise KeyboardInterrupt

        with mock.patch.object(module, 'write_private', cut), self.assertRaises(KeyboardInterrupt):
            self.sync()
        result = self.sync()
        self.assertEqual(len(result['pending']), 1)
        (self.book / result['pending'][0]['parked']).unlink()  # the writer keeps the scene
        result = self.sync()
        self.assertEqual((result['uploaded'], result['parked']), (1, []))
        self.assertEqual((self.remote / 'notes/ideas.md').read_text(), 'Mine.\n')

    def test_a_restored_scenes_conflict_is_settled_once_after_two_power_cuts(self):
        self.service.enable(str(self.book))
        self.sync()
        name = 'manuscript/01-Part/01-Scene.md'
        scene, phone = self.book / name, self.remote / name
        link = self.book / '.grimoire/sync.json'
        link.rename(link.with_name('restore-sync.json'))
        scene.write_text('older copy')
        self.service.enable(str(self.book))
        self.sync()  # the draft is held back, and Drive's version is in History
        real = module.write_private

        def cut_at(name):
            def cut(path, data):
                real(path, data)
                if path.name == name:
                    raise KeyboardInterrupt
            return mock.patch.object(module, 'write_private', cut)

        # Both sides change it. The power goes once it is listed, and again during the repair.
        for stop in ('restored.json', 'base.json'):
            with self.subTest(stop=stop):
                scene.write_text(f'mine until {stop}')
                phone.write_text(f'phone until {stop}')
                with cut_at('pending.json'), self.assertRaises(KeyboardInterrupt):
                    self.sync()
                with cut_at(stop), self.assertRaises(KeyboardInterrupt):
                    self.sync()
                state = next(self.service.state.glob('*/restored.json'))
                pending = json.loads(state.with_name('pending.json').read_text())
                (self.book / pending[0]['parked']).unlink()  # the writer keeps the scene
                result = self.sync()
                self.assertEqual((result['uploaded'], result['parked']), (1, []))
                self.assertEqual(phone.read_text(), f'mine until {stop}')
                # Held back again for the next round.
                digest = module.digests(scene)[0]
                state.write_text(json.dumps({name: [digest, digest]}))

    def test_a_record_an_older_wros_let_grow_can_shrink_but_not_grow(self):
        self.service.enable(str(self.book))
        self.sync()
        state = next(self.service.state.glob('*/base.json'))
        size = state.stat().st_size
        with mock.patch.object(module, 'MAX_JSON', size - 1):
            (self.book / 'notes/ideas.md').write_text('Edited.\n')
            self.assertEqual(self.sync()['uploaded'], 1)
            (self.book / 'notes/new.md').write_text('One more.')
            with self.assertRaisesRegex(ValueError, 'would exceed'):
                self.sync()
            # There is room again once a file is gone from both sides.
            (self.book / 'notes/new.md').rename(self.book / 'notes/a.md')
            for side in (self.book, self.remote):
                (side / 'notes/ideas.md').unlink()
            self.assertEqual(self.sync()['uploaded'], 1)
        self.assertLess(state.stat().st_size, size)

    def test_a_full_conflict_list_stops_before_parking_anything(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.book / 'notes/ideas.md').write_text('Mine.\n')
        (self.remote / 'notes/ideas.md').write_text('Theirs.\n')
        real = module.state_bytes

        def full(name, value, held=0):
            module.require(name != 'pending.json' or not value, 'Sync stopped: pending.json is full.')
            return real(name, value, held)

        with mock.patch.object(module, 'state_bytes', full), self.assertRaisesRegex(ValueError, 'pending.json'):
            self.sync()
        self.assertEqual([p.name for p in (self.book / 'notes').glob('*from Drive*')], [])

    def test_a_full_restore_record_stops_before_copying_anything(self):
        self.service.enable(str(self.book))
        self.sync()
        link = self.book / '.grimoire/sync.json'
        link.rename(link.with_name('restore-sync.json'))
        (self.book / 'manuscript/01-Part/01-Scene.md').write_text('older copy')
        self.service.enable(str(self.book))
        real = module.state_bytes

        def full(name, value, held=0):
            module.require(name != 'restored.json' or not value, 'Sync stopped: restored.json is full.')
            return real(name, value, held)

        with mock.patch.object(module, 'state_bytes', full), self.assertRaisesRegex(ValueError, 'restored.json'):
            self.sync()
        self.assertFalse((self.book / '.grimoire/history').exists())

    def test_a_copy_from_drive_never_replaces_a_file_made_while_it_came_in(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        note.write_text('Mine.')
        (self.remote / 'notes/ideas.md').write_text('Theirs.')
        real, made = self.service.download_to, []

        def download(*args):
            temp = real(*args)
            for ago in (0, 1):  # the minute can have changed since the sync began
                when = datetime.now() - timedelta(minutes=ago)
                made.append(note.with_name(f'ideas (from Drive, {when:%Y-%m-%d %H-%M}).md'))
                made[-1].write_text('Made by another program.')
            return temp

        # A drive without renames that never replace has links that don't either.
        with mock.patch.object(self.service, 'download_to', download), \
                mock.patch.object(module, 'rename_with', return_value=False):
            result = self.sync()
        [pending] = result['pending']
        self.assertTrue(pending['parked'].endswith(' 2.md'), pending['parked'])
        self.assertEqual((self.book / pending['parked']).read_text(), 'Theirs.')
        for path in made:
            self.assertEqual(path.read_text(), 'Made by another program.')

    def test_edits_on_both_sides_park_drives_version_and_pause_that_file(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        (self.book / scene).write_text('Opening, mine.\n\nMiddle.\n\nEnd.\n')
        (self.remote / scene).write_text('Opening.\n\nMiddle.\n\nEnd, theirs.\n')
        result = self.sync()
        self.assertEqual(result['uploaded'], 0)
        self.assertEqual(result['changed'], [])
        self.assertEqual(history_files(self.drive), [])
        self.assertEqual(len(result['pending']), 1)
        pending = result['pending'][0]
        parked = self.book / pending['parked']
        self.assertEqual(pending['path'], scene)
        self.assertRegex(parked.name, r'^01-Scene \(from Drive, \d{4}-\d\d-\d\d \d\d-\d\d\)\.md$')
        self.assertEqual(parked.read_text(), 'Opening.\n\nMiddle.\n\nEnd, theirs.\n')
        self.assertEqual(Path(pending['merge_base']).read_text(), 'Opening.\n\nMiddle.\n\nEnd.\n')
        self.assertEqual((self.book / scene).read_text(), 'Opening, mine.\n\nMiddle.\n\nEnd.\n')
        # Paused until settled: neither side is overwritten, and the parked copy is never uploaded.
        again = self.sync()
        self.assertEqual((again['uploaded'], again['downloaded']), (0, 0))
        self.assertEqual((self.remote / scene).read_text(), 'Opening.\n\nMiddle.\n\nEnd, theirs.\n')
        # Settled (merged text saved, parked copy gone): the merge goes up.
        (self.book / scene).write_text('Opening, mine.\n\nMiddle.\n\nEnd, theirs.\n')
        parked.unlink()
        self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual((self.remote / scene).read_text(), 'Opening, mine.\n\nMiddle.\n\nEnd, theirs.\n')
        self.assertEqual(self.sync()['pending'], [])

    def test_more_than_five_deletions_stop_and_ask(self):
        for n in range(6):
            (self.book / f'notes/n{n}.md').write_text(f'{n}\n')
        self.service.enable(str(self.book))
        self.sync()
        for n in range(6):
            (self.book / f'notes/n{n}.md').unlink()
        result = self.sync()
        self.assertEqual((result['status'], result['deletes']), ('confirm', 6))
        self.assertTrue((self.remote / 'notes/n0.md').exists())
        self.assertEqual(self.sync(allow_deletes=True)['deleted'], 6)
        self.assertFalse((self.remote / 'notes/n0.md').exists())

    def test_googles_rate_limits_are_ridden_out_and_named_when_they_win(self):
        # Seen on the laptop: Google's per-minute quota refused requests, and rclone gave up
        # after two quick retries, so the whole sync failed as "could not be reached".
        calls = []

        def limited(argv, **kwargs):
            calls.append(argv)
            return mock.Mock(returncode=1, stdout=b'', stderr=(
                b"googleapi: Error 403: Quota exceeded for quota metric 'Queries' and limit "
                b"'Requests per minute', rateLimitExceeded"))
        with mock.patch.object(module.subprocess, 'run', side_effect=limited):
            with self.assertRaisesRegex(module.Offline, 'Google is limiting requests'):
                self.service.rclone('lsjson', 'wros-google:WrOS')
        argv = calls[0]
        self.assertEqual(argv[argv.index('--low-level-retries') + 1], '10')
        self.assertGreaterEqual(int(argv[argv.index('--retries') + 1]), 3)

    def test_saves_during_upload_do_not_change_the_uploaded_merge_base(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        local, remote = self.book / scene, self.remote / scene
        uploaded = 'Opening, revised.\n\nMiddle.\n\nEnd.\n'
        during = uploaded + '\nWords saved during the upload.\n'
        latest = during + '\nMore words saved as the upload finished.\n'
        local.write_text(uploaded)
        rclone = self.service.rclone

        def writer_saves(*arguments, **kwargs):
            if arguments[0] == 'copyto' and arguments[-1] == module.REMOTE + f'WrOS/My Book/{scene}':
                local.write_text(during)
                result = rclone(*arguments, **kwargs)
                local.write_text(latest)
                return result
            return rclone(*arguments, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=writer_saves):
            self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual(remote.read_text(), uploaded)
        self.assertEqual(local.read_text(), latest)
        home = self.service.state / self.service.identity(self.book)['project_id']
        self.assertEqual((home / 'base' / scene).read_text(), uploaded)
        self.assertEqual(json.loads((home / 'base.json').read_text())[scene], module.digests(remote)[0])

        # A later phone edit must merge against what actually reached Drive,
        # never against the newer words that only exist on this computer.
        remote.write_text(uploaded.replace('Middle.', 'Middle, edited on the phone.'))
        pending = self.sync()['pending'][0]
        self.assertEqual(Path(pending['merge_base']).read_text(), uploaded)
        self.assertEqual(local.read_text(), latest)

    def test_a_save_before_upload_staging_skips_the_stale_plan(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        local, remote = self.book / scene, self.remote / scene
        before = remote.read_text()
        local.write_text('Scanned revision.\n')
        apply = self.service.apply

        def writer_saves(root, folder, home, base, relative, action, *arguments):
            if relative == scene and action == 'upload':
                local.write_text('Newer revision saved after the scan.\n')
            return apply(root, folder, home, base, relative, action, *arguments)

        with mock.patch.object(self.service, 'apply', side_effect=writer_saves):
            result = self.sync()
        self.assertEqual(result['skipped'], [scene])
        self.assertEqual(result['uploaded'], 0)
        self.assertEqual(remote.read_text(), before)
        self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual(remote.read_text(), local.read_text())

    def test_a_save_while_adopting_an_equal_version_cannot_become_the_merge_base(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        local, remote = self.book / scene, self.remote / scene
        shared = 'The same saved edit on both sides.\n'
        local.write_text(shared)
        remote.write_text(shared)
        remember = self.service.remember

        def writer_saves(home, base, relative, md5, source=None):
            if relative == scene:
                local.write_text(shared + '\nNew words only saved here.\n')
            return remember(home, base, relative, md5, source)

        with mock.patch.object(self.service, 'remember', side_effect=writer_saves):
            self.sync()
        home = self.service.state / self.service.identity(self.book)['project_id']
        self.assertFalse((home / 'base' / scene).exists(), 'an unchecked text base must not be kept')
        self.assertEqual(json.loads((home / 'base.json').read_text())[scene], module.digests(remote)[0])
        remote.write_text('A later edit on the phone.\n')
        pending = self.sync()['pending'][0]
        self.assertIsNone(pending['merge_base'], 'both copies remain available for a manual settlement')

    def test_an_inconsistent_base_from_an_older_run_is_not_used_for_merging(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        local, remote = self.book / scene, self.remote / scene
        mine = 'Local words not yet uploaded.\n'
        theirs = 'A separate edit on the phone.\n'
        local.write_text(mine)
        remote.write_text(theirs)
        home = self.service.state / self.service.identity(self.book)['project_id']
        (home / 'base' / scene).write_text(mine)
        pending = self.sync()['pending'][0]
        self.assertIsNone(pending['merge_base'])
        self.assertEqual(local.read_text(), mine)
        self.assertEqual((self.book / pending['parked']).read_text(), theirs)

    def test_an_emptied_drive_folder_deletes_nothing_locally(self):
        self.service.enable(str(self.book))
        self.sync()
        for path in list(self.remote.rglob('*')):
            if path.is_file() and path.name != '.wros-sync.json':
                path.unlink()
        self.assertEqual(self.sync()['status'], 'confirm')
        self.assertTrue((self.book / 'notes/ideas.md').exists())

    def test_rc36_maj_d_003_nested_scan_failure_preserves_drive(self):
        self.service.enable(str(self.book))
        self.sync()
        original = module.os.scandir

        def scan(path):
            if path == str(self.book / 'manuscript/01-Part'):
                raise PermissionError('unreadable folder')
            return original(path)

        with mock.patch.object(module.os, 'scandir', side_effect=scan), \
                mock.patch.object(module, 'write_private') as write, self.assertRaises(PermissionError):
            self.sync()
        write.assert_not_called()
        self.assertTrue((self.remote / 'manuscript/01-Part/01-Scene.md').is_file())
        self.assertEqual(self.sync()['deleted'], 0)

    def test_rc36_maj_d_004_interrupt_between_pending_and_base(self):
        self.service.enable(str(self.book))
        self.sync()
        original = module.write_private
        for name, path in [('pending.json', 'notes/ideas.md'), ('base.json', 'manuscript/01-Part/01-Scene.md')]:
            (self.book / path).write_text('mine')
            (self.remote / path).write_text('theirs')

            def fail(destination, data):
                if destination.name == name:
                    raise OSError('interrupted')
                original(destination, data)

            with mock.patch.object(module, 'write_private', side_effect=fail):
                stopped = self.sync()
            self.assertEqual((stopped['status'], len(stopped['parked'])), ('refused', 1))
            # Not ready to be merged: the base doesn't know Drive's version yet.
            self.assertNotIn(path, [p['path'] for p in stopped['pending']])
            # Nor while Drive can't be reached to put that right.
            with mock.patch.object(self.service, 'marker', side_effect=module.Offline('Offline.')):
                waiting = self.sync()
            self.assertEqual(waiting['status'], 'offline')
            self.assertNotIn(path, [p['path'] for p in waiting['pending']])
            retry = self.sync()
            self.assertEqual(retry['uploaded'], 0)
            self.assertEqual((self.remote / path).read_text(), 'theirs')
            self.assertEqual((self.book / path).read_text(), 'mine')
            parked = next(p for p in retry['pending'] if p['path'] == path)
            self.assertEqual((self.book / parked['parked']).read_text(), 'theirs')
            with mock.patch.object(self.service, 'marker', side_effect=module.Offline('Offline.')):
                self.assertIn(path, [p['path'] for p in self.sync()['pending']])

    def test_rc36_risk_d_002_large_adoption_respects_previous_reader(self):
        self.service.enable(str(self.book))
        home = self.service.state / self.service.identity(self.book)['project_id']
        rows = {f'files/{i:014d}.bin': 'a' * 32 for i in range(35000)}
        home.mkdir(exist_ok=True)
        path = home / 'base.json'
        path.write_text(json.dumps(rows))
        with self.assertRaisesRegex(ValueError, 'base.json'):
            module.read_json(path, {})
        path.unlink()
        with mock.patch.object(module, 'scan_local', return_value=rows), \
                mock.patch.object(self.service, 'scan_remote', return_value=rows), \
                mock.patch.object(self.service, 'remember', side_effect=lambda _, b, p, h, s: b.update({p: h})), \
                mock.patch.object(module, 'progress'), \
                mock.patch.object(module, 'write_private', wraps=module.write_private) as write:
            with self.assertRaisesRegex(ValueError, 'base.json'):
                self.sync()
            self.assertFalse(path.exists())
            for _ in range(15000):
                rows.popitem()
            self.sync()
            self.assertLess(sum(len(c.args[1]) for c in write.call_args_list), 8 * 1024**2)
        self.assertLessEqual(path.stat().st_size, 2 * 1024**2)
        reloaded = json.loads(path.read_text())
        local = dict(rows)
        deleted, _ = local.popitem()
        self.assertEqual(dict(module.plan(reloaded, local, rows, first=False))[deleted], 'delete_remote')

    def test_marker_read_error_never_claims_drive_folder(self):
        self.service.enable(str(self.book))
        identity = self.book / '.grimoire/sync.json'
        before = identity.read_bytes()
        for reply in [mock.Mock(returncode=1, stderr=b'busy'), mock.Mock(returncode=0, stdout=b'{}'),
                      mock.Mock(returncode=0, stdout=b'{"project_id":"other"}')]:
            for operation in (self.service.enable, self.service.sync, self.service.timeline_remote):
                with mock.patch.object(self.service, 'rclone', return_value=reply) as run:
                    try:
                        result = operation(str(self.book))
                    except (ValueError, module.Offline):
                        pass
                    else:
                        self.assertIn(result['status'], ('offline', 'refused'))
                    self.assertEqual([c.args[0] for c in run.call_args_list], ['cat'])
                self.assertEqual(identity.read_bytes(), before)

    def test_remote_edit_during_earlier_transfer_survives(self):
        for mode in ('upload', 'new', 'trash', 'move'):
            with self.subTest(mode=mode):
                first = self.book / f'a-{mode}.md'
                last = self.book / f'z-{mode}.md'
                first.write_text('initial')
                if mode != 'new':
                    last.write_text('initial')
                self.service.enable(str(self.book))
                self.sync()
                first.write_text('first changed')
                if mode in ('trash', 'move'):
                    last.unlink()
                else:
                    last.write_text('local')
                remote = self.remote / last.name
                original = self.service.rclone

                def race(*args, **kwargs):
                    result = original(*args, **kwargs)
                    if args[0] == 'copyto' and args[2].endswith('/' + first.name):
                        remote.write_text('phone')
                    return result

                with mock.patch.object(self.service, 'rclone', side_effect=race):
                    result = self.sync(timeline=mode == 'trash')
                self.assertEqual(remote.read_text(), 'phone')
                self.assertIn(last.name, result['skipped'])
                retry = self.sync()
                if mode in ('trash', 'move'):
                    self.assertEqual(last.read_text(), 'phone')
                else:
                    self.assertIn(last.name, [p['path'] for p in retry['pending']])

    def test_many_changed_files_do_not_list_their_folder_each_time(self):
        self.service.enable(str(self.book))
        files = [self.book / f'notes/note-{n}.md' for n in range(8)]
        for file in files:
            file.write_text('one')
        self.sync()
        for file in files:
            file.write_text('two')
        with mock.patch.object(self.service, 'rclone', side_effect=self.service.rclone) as run, \
                mock.patch.object(module, 'LISTING_FRESH', 3600):  # however slow this machine is
            self.service.listings.clear()
            self.assertEqual(self.sync()['uploaded'], len(files))
        lists = [c.args for c in run.call_args_list if c.args[0] == 'lsjson' and '--stat' not in c.args]
        self.assertEqual(len(lists), 2)  # the whole project once, then this folder once

    def test_awkward_names_on_drive_do_not_stop_the_rest(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/new.md').write_text('New on the phone.\n')
        (self.remote / 'notes/two\nlines.md').write_text('x')
        # Drive can hold a file where this laptop has a folder, and names no folder here can hold.
        rows = [{'Path': 'notes/' + 'n' * 300 + '.md', 'Size': 1, 'Hashes': {'md5': 'a' * 32}},
                {'Path': 'notes/ideas.md/inside.md', 'Size': 1 << 30, 'Hashes': {'md5': 'b' * 32}},
                {'Path': 'manuscript/01-Part', 'Size': 1 << 30, 'Hashes': {'md5': 'c' * 32}},
                {'Path': 'notes/new.md/inside.md', 'Size': 1 << 30, 'Hashes': {'md5': 'd' * 32}}]
        real = self.service.rclone

        def rclone(*args, **kwargs):
            result = real(*args, **kwargs) if not any('inside.md' in a for a in args) else mock.Mock(returncode=0)
            if args[:2] == ('lsjson', '-R'):
                result = mock.Mock(returncode=0, stdout=json.dumps(json.loads(result.stdout) + rows))
            return result

        # What can't be kept here doesn't count against the room for the rest.
        space = mock.Mock(free=module.FREE_AFTER + 1000)
        with mock.patch.object(self.service, 'rclone', rclone), \
                mock.patch.object(module.shutil, 'disk_usage', return_value=space):
            result = self.sync()
        self.assertEqual((result['status'], result['downloaded']), ('synced', 2))
        self.assertEqual(len(result['skipped']), 4)
        self.assertIn('Skipped 4 without', result['message'])
        self.assertNotIn('Sync again', result['message'])
        # rclone lists a line break as a look-alike, and that is the name it has here.
        odd = [p for p in (self.book / 'notes').iterdir() if p.name.startswith('two')]
        self.assertEqual([p.read_text() for p in odd], ['x'])
        self.assertTrue(module.usable_name(odd[0].name))
        self.assertEqual(list((self.book / 'notes').glob('.wros-sync-*')), [])
        odd[0].write_text('changed here')
        self.assertEqual(self.sync()['uploaded'], 1)
        self.assertEqual((self.book / 'notes/ideas.md').read_text(), 'Ideas.\n')
        self.assertEqual((self.book / 'notes/new.md').read_text(), 'New on the phone.\n')

    def test_a_conflict_on_a_very_long_name_is_never_given_another_scenes(self):
        self.service.enable(str(self.book))
        name = 'notes/' + '長' * 78 + '.md'  # 237 bytes
        (self.book / name).write_text('One.')
        self.sync()
        (self.book / name).write_text('Mine.')
        (self.remote / name).write_text('Theirs.')
        for _ in range(2):
            result = self.sync()
            self.assertEqual((result['parked'], result['skipped']), ([], [name]))
            self.assertIn("a name that's used twice", result['message'])
        self.assertEqual((self.book / name).read_text(), 'Mine.')
        self.assertEqual((self.remote / name).read_text(), 'Theirs.')
        self.assertEqual(len(list((self.book / 'notes').glob('*長*'))), 1)
        self.assertEqual([p.name for p in (self.book / 'notes').iterdir() if p.name.startswith('.')], [])
        # Its size doesn't count against the room for files that do come in.
        (self.remote / name).write_text('Theirs. ' * 1000)
        (self.remote / 'notes/new.md').write_text('New.')
        space = mock.Mock(free=module.FREE_AFTER + 100)
        with mock.patch.object(module.shutil, 'disk_usage', return_value=space):
            self.assertEqual(self.sync()['downloaded'], 1)
        # A save that has to be kept beside it gets a name of its own.
        left = self.book / 'notes/.wros-sync-0123456789abcdef'
        left.write_text('A save.')
        self.assertEqual(self.service.keep_beside(left, self.book / name).name[:34],
                         'Recovered from an interrupted sync')

    def test_a_name_with_a_look_alike_character_does_not_stop_the_rest(self):
        self.service.enable(str(self.book))
        odd, other = 'notes/Scene／1.md', 'notes/z-other.md'
        for name in (odd, other):
            (self.book / name).write_text('One.')
        self.sync()
        for text, count in (('Two.', 'downloaded'), (None, 'deleted')):
            for name in (odd, other):
                (self.remote / name).write_text(text) if text else (self.remote / name).unlink()
            result = self.sync(timeline=False)
            self.assertEqual((result['status'], result[count]), ('synced', 2), result)

    def test_a_scene_moved_just_before_its_deletion_does_not_stop_the_rest(self):
        self.service.enable(str(self.book))
        (self.book / 'notes/z-other.md').write_text('Other.')
        self.sync()
        note, moved = self.book / 'notes/ideas.md', self.book / 'notes/moved.md'
        for name in ('ideas.md', 'z-other.md'):
            (self.remote / 'notes' / name).unlink()
        real = module.swap_turn

        def turn(directory):
            if note.exists():
                note.rename(moved)
            return real(directory)

        with mock.patch.object(module, 'swap_turn', turn):
            result = self.sync()
        self.assertEqual((result['status'], result['deleted'], result['skipped']), ('synced', 1, ['notes/ideas.md']))
        self.assertTrue(moved.exists())

    def test_a_scene_moved_before_it_is_copied_does_not_stop_the_rest(self):
        self.service.enable(str(self.book))
        for change in ('phone', 'deleted', 'here'):
            with self.subTest(change=change):
                names = (f'{change}.md', f'z-{change}.md')
                note, other = (self.book / 'notes' / name for name in names)
                moved = note.with_name(f'moved-{change}.md')
                for file in (note, other):
                    file.write_text(f'Before {change}.')
                self.sync()
                for name in names:
                    if change == 'phone':
                        (self.remote / 'notes' / name).write_text('Phone.')
                    elif change == 'deleted':
                        (self.remote / 'notes' / name).unlink()
                    else:
                        (self.book / 'notes' / name).write_text('Here.')
                real = self.service.private_copy

                def copy(home, local, **kwargs):
                    if local == note and note.exists():
                        note.rename(moved)
                    return real(home, local, **kwargs)

                with mock.patch.object(self.service, 'private_copy', copy):
                    result = self.sync(timeline=False)
                self.assertEqual((result['status'], result['skipped']), ('synced', [f'notes/{change}.md']))
                self.assertEqual(result['downloaded'] + result['deleted'] + result['uploaded'], 1)
                self.assertIn('Sync again', result['message'])
                self.assertTrue(moved.exists())

    def test_a_program_that_never_stops_saving_is_reported(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        real, rclone = module.rename_with, self.service.rclone

        def dropped(*args, **kwargs):
            if args[0] == 'copyto' and any('z-later.md' in part for part in args):
                raise module.Offline('No connection.')
            return rclone(*args, **kwargs)

        # The second time, the connection goes before the run is over.
        for status in ('synced', 'offline'):
            with self.subTest(status=status):
                (self.remote / 'notes/ideas.md').write_text(f'From the phone, {status}.')
                (self.remote / 'notes/z-later.md').write_text(f'Later, {status}.')
                saves = []

                def swap(source, target, flags):
                    if Path(target) == note:
                        saves.append(f'Save {len(saves)}, {status}.')
                        (note.parent / '.editor').write_text(saves[-1])
                        os.replace(note.parent / '.editor', note)
                    return real(source, target, flags)

                with mock.patch.object(module, 'rename_with', swap), \
                        mock.patch.object(self.service, 'rclone', dropped if status == 'offline' else rclone):
                    result = self.sync()
                self.assertEqual(result['status'], status)
                self.assertIn('keeps saving', result['message'])
                newest = [p for p in note.parent.iterdir() if p.read_text() == saves[-1]]
                self.assertEqual(len(newest), 1)
                self.assertIn(newest[0].name, result['message'])
                # Settled, for the next round.
                for copy in note.parent.glob('ideas (from*'):
                    copy.unlink()
                note.write_text((self.remote / 'notes/ideas.md').read_text())
                self.sync()

    def test_a_download_is_on_disk_before_it_takes_the_scenes_name(self):
        real, order = os.fsync, []
        rename = module.rename_with

        def fsync(fd):
            order.append(os.readlink(f'/proc/self/fd/{fd}'))
            real(fd)

        def swap(source, target, flags):
            if Path(target) == self.book / 'notes/ideas.md':
                self.assertIn(str(source), order)
            return rename(source, target, flags)

        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/ideas.md').write_text('From the phone.')
        with mock.patch.object(module.os, 'fsync', fsync), mock.patch.object(module, 'rename_with', swap):
            self.assertEqual(self.sync()['downloaded'], 1)

    def test_a_program_that_opened_drives_file_in_that_instant_loses_nothing(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        (self.remote / 'notes/ideas.md').write_text('From the phone.\n')
        real, opened = module.rename_with, []

        def swap(source, target, flags):
            if Path(target) == note and flags == module.RENAME_EXCHANGE:
                if opened:
                    return real(source, target, flags)
                (note.parent / '.editor').write_text('Typed meanwhile.\n')
                os.replace(note.parent / '.editor', note)
                done = real(source, target, flags)
                opened.append(note.open('a'))
                # The editor has to wait its turn.
                folder = os.open(note.parent, os.O_RDONLY)
                self.addCleanup(os.close, folder)
                with self.assertRaises(BlockingIOError):
                    module.fcntl.flock(folder, module.fcntl.LOCK_EX | module.fcntl.LOCK_NB)
                return done
            return real(source, target, flags)

        with mock.patch.object(module, 'rename_with', swap):
            self.assertEqual(self.sync()['downloaded'], 0)
        with opened[0] as stream:
            stream.write('And one line more.\n')
        self.assertEqual(note.read_text(), 'Typed meanwhile.\n')
        texts = {p.read_text(): p.name for p in note.parent.glob('ideas*.md')}
        self.assertIn('From the phone.\nAnd one line more.\n', texts)
        self.assertIn('(from Drive, ', texts['From the phone.\nAnd one line more.\n'])
        self.assertEqual([p.name for p in note.parent.iterdir() if p.name.startswith('.')], [])

    def test_a_sprint_does_not_hold_up_files_at_the_top_of_the_project(self):
        self.service.enable(str(self.book))
        held = os.open(self.book, os.O_RDONLY)
        self.addCleanup(os.close, held)
        module.fcntl.flock(held, module.fcntl.LOCK_EX)
        with module.swap_turn(self.book):
            # It has the lock the editor asks for.
            editor = os.open(self.book / '.grimoire', os.O_RDONLY)
            self.addCleanup(os.close, editor)
            with self.assertRaises(BlockingIOError):
                module.fcntl.flock(editor, module.fcntl.LOCK_EX | module.fcntl.LOCK_NB)

    def test_a_folder_that_moves_during_a_download_does_not_stop_the_rest(self):
        self.service.enable(str(self.book))
        self.sync()
        scene = 'manuscript/01-Part/01-Scene.md'
        (self.remote / scene).write_text('Phone.')
        (self.remote / 'notes/ideas.md').write_text('Phone too.')
        real = module.swap_turn

        def turn(directory):
            if directory == (self.book / scene).parent and directory.exists():
                directory.rename(directory.with_name('02-Moved'))
            return real(directory)

        with mock.patch.object(module, 'swap_turn', turn):
            result = self.sync()
        self.assertEqual((result['status'], result['downloaded']), ('synced', 1))
        self.assertEqual((self.book / 'notes/ideas.md').read_text(), 'Phone too.')
        self.assertTrue((self.book / 'manuscript/02-Moved/01-Scene.md').exists())

    def test_a_save_just_before_the_plain_replacement_is_kept(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        (self.remote / 'notes/ideas.md').write_text('From the phone.')

        def no_swap(source, target, flags):
            if Path(target) == note:
                note.write_text('Typed just now.')
            return False

        with mock.patch.object(module, 'rename_with', no_swap):
            self.assertEqual(self.sync()['downloaded'], 0)
        self.assertEqual(note.read_text(), 'Typed just now.')

    def test_files_on_drive_cannot_fill_the_laptop(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/new.md').write_text('New on the phone.\n')
        rows = json.dumps([{'Path': 'huge.bin', 'Size': module.MAX_BYTES + 1, 'Hashes': {'md5': 'a' * 32}}])
        with mock.patch.object(self.service, 'rclone', return_value=mock.Mock(returncode=0, stdout=rows)), \
                self.assertRaisesRegex(ValueError, '5 GiB'):
            self.service.scan_remote('My Book')
        # What sync leaves on Drive for itself doesn't count, just as it doesn't on the laptop.
        rows = json.dumps([{'Path': 'huge.bin', 'Size': module.MAX_BYTES, 'Hashes': {'md5': 'a' * 32}},
                           {'Path': '.wros-sync.json', 'Size': 80, 'Hashes': {'md5': 'b' * 32}}])
        with mock.patch.object(self.service, 'rclone', return_value=mock.Mock(returncode=0, stdout=rows)):
            self.assertEqual(list(self.service.scan_remote('My Book')), ['huge.bin'])
        full = mock.Mock(free=module.FREE_AFTER)
        with mock.patch.object(module.shutil, 'disk_usage', return_value=full), \
                self.assertRaisesRegex(ValueError, 'free space'):
            self.sync()
        self.assertFalse((self.book / 'notes/new.md').exists())
        self.assertEqual(self.sync()['downloaded'], 1)

    def test_two_drive_files_with_one_name_are_never_replaced(self):
        self.service.enable(str(self.book))
        self.sync()
        digest = module.digests(self.remote / 'notes/ideas.md')[0]
        self.service.listings.clear()
        with mock.patch.object(self.service, 'scan_remote', return_value={'ideas.md': None}):
            self.assertFalse(self.service.remote_unchanged('My Book', 'notes/ideas.md', digest))
        self.service.listings.clear()
        self.assertTrue(self.service.remote_unchanged('My Book', 'notes/ideas.md', digest))
        self.assertTrue(self.service.remote_unchanged('My Book', 'notes/none.md', None))
        # Expired in the middle of a run: it says what to do, not that Drive is offline.
        for stderr, kind, words in ((b'oauth2: "invalid_grant"', ValueError, 'Reauthorize'),
                                    (b'no route to host', module.Offline, 'could not be checked')):
            failed = mock.Mock(returncode=1, stdout=b'', stderr=stderr)
            with mock.patch.object(self.service, 'rclone', return_value=failed), \
                    self.assertRaisesRegex(kind, words):
                self.service.remote_digest(module.REMOTE + module.LIVE + '/My Book/notes/ideas.md')

    def test_a_run_that_stops_halfway_names_what_it_changed(self):
        self.service.enable(str(self.book))
        self.sync()
        for name in ('a-new.md', 'b-new.md'):
            (self.remote / 'notes' / name).write_text('New on the phone.')
        real = self.service.download_to
        for error, words in ((ValueError('Reauthorize.'), 'Reauthorize.'), (OSError(28, 'full'), 'free space')):
            with self.subTest(error=error):
                def second_fails(folder, relative, directory):
                    if relative.endswith('b-new.md'):
                        raise error
                    return real(folder, relative, directory)

                with mock.patch.object(self.service, 'download_to', second_fails):
                    result = self.sync()
                self.assertEqual((result['status'], result['changed']), ('refused', ['notes/a-new.md']))
                self.assertIn(words, result['message'])
                # With nothing changed, it is an error like any other.
                with mock.patch.object(self.service, 'download_to', second_fails), \
                        self.assertRaises(type(error)):
                    self.sync()
                (self.remote / 'notes/a-new.md').write_text(f'Again, before {words}')

    def test_a_drive_folder_owned_by_another_book_is_refused(self):
        (self.remote).mkdir(parents=True)
        (self.remote / '.wros-sync.json').write_text(json.dumps({'project_id': 'another-book'}))
        enabled = self.service.enable(str(self.book))
        self.assertEqual(enabled['drive_folder'], 'My Book (2)')
        identity = self.book / '.grimoire/sync.json'
        identity.write_text(json.dumps(json.loads(identity.read_text()) | {'drive_folder': 'My Book'}))
        result = self.sync()
        self.assertEqual(result['status'], 'refused')
        self.assertIn('belongs to another WrOS book or computer', result['message'])

    def test_a_file_that_changes_during_the_run_is_left_alone(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/ideas.md').write_text('From the phone.\n')

        def writer_saves(path):
            (self.book / 'notes/ideas.md').write_text('Typed meanwhile.\n')

        self.service.before_replace = writer_saves
        result = self.sync()
        self.assertEqual((self.book / 'notes/ideas.md').read_text(), 'Typed meanwhile.\n')
        self.assertEqual(result['downloaded'], 0)
        self.assertEqual(result['changed'], [])
        self.assertEqual(result['skipped'], ['notes/ideas.md'])

    def race(self, change_remote, saves):
        """Sync once, with the editor saving after the last check and before the swap."""
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        change_remote(self.remote / 'notes/ideas.md')
        real, real_rename = module.rename_with, os.rename
        pending = list(saves)

        def swap(source, target, flags):
            if pending and Path(target) == note:
                editor_save(note, pending.pop(0))
            return real(source, target, flags)

        def rename(source, target, **kwargs):
            if pending and Path(source) == note:
                editor_save(note, pending.pop(0))
            return real_rename(source, target, **kwargs)

        def editor_save(path, text):
            new = path.with_name('.editor')
            new.write_text(text)
            os.replace(new, path)

        with mock.patch.object(module, 'rename_with', swap), mock.patch.object(module.os, 'rename', rename):
            result = self.sync()
        self.assertEqual(pending, [])
        self.assertEqual([p.name for p in note.parent.iterdir() if p.name.startswith('.')], [])
        return note, result

    def test_a_save_that_lands_during_a_download_is_put_back(self):
        note, result = self.race(lambda f: f.write_text('From the phone.\n'), ['Typed meanwhile.\n'])
        self.assertEqual(note.read_text(), 'Typed meanwhile.\n')
        self.assertEqual((result['downloaded'], result['skipped']), (0, ['notes/ideas.md']))
        # Next time both versions are kept, as for any scene changed in two places.
        again = self.sync()
        self.assertEqual([p['path'] for p in again['pending']], ['notes/ideas.md'])
        self.assertEqual((self.book / again['pending'][0]['parked']).read_text(), 'From the phone.\n')
        self.assertEqual(note.read_text(), 'Typed meanwhile.\n')

    def test_two_saves_during_a_download_are_both_kept(self):
        note, result = self.race(lambda f: f.write_text('From the phone.\n'), ['First.\n', 'Second.\n'])
        self.assertEqual(result['downloaded'], 0)
        texts = {p.read_text() for p in note.parent.glob('ideas*.md')}
        self.assertLessEqual({'First.\n', 'Second.\n'}, texts)
        self.assertEqual(note.read_text(), 'Second.\n')  # the newest stays the scene

    def test_a_second_save_right_after_the_swap_is_kept_too(self):
        # The second save lands before the first is put back, not during it.
        real = self.service.put_back

        def put_back(temp, local, fresh):
            local.with_name('.editor').write_text('Second.\n')
            os.replace(local.with_name('.editor'), local)
            return real(temp, local, fresh)

        with mock.patch.object(self.service, 'put_back', put_back):
            note, result = self.race(lambda f: f.write_text('From the phone.\n'), ['First.\n'])
        self.assertEqual(result['downloaded'], 0)
        texts = {p.read_text() for p in note.parent.glob('ideas*.md')}
        self.assertLessEqual({'First.\n', 'Second.\n'}, texts)
        self.assertEqual(note.read_text(), 'Second.\n')  # the newest stays the scene

    def test_a_big_file_goes_into_history_without_room_for_a_copy(self):
        self.service.enable(str(self.book))
        big, kept = self.book / 'notes/big.bin', b'x' * 5000
        home = self.service.state
        full = mock.patch.object(module.shutil, 'disk_usage', return_value=mock.Mock(free=0))
        with mock.patch.object(module, 'TEXT_LIMIT', 1000):
            for links in (True, False):
                big.write_bytes(kept)
                self.sync(timeline=False)
                (self.remote / 'notes/big.bin').unlink()
                no_links = mock.patch.object(module.os, 'link', side_effect=OSError(18, 'Invalid cross-device link'))
                with full, no_links if not links else mock.patch.object(module, 'TEXT_LIMIT', 1000):
                    if links:
                        self.assertEqual(self.sync(timeline=False)['deleted'], 1)
                        self.assertFalse(big.exists())
                        saved = [p for p in history_files(self.drive) if 'big (' in str(p)]
                        self.assertEqual(len(saved), 1)
                    else:
                        result = self.sync(timeline=False)
                        self.assertEqual(result['skipped'], ['notes/big.bin'])
                        self.assertIn('Not enough free space on this laptop to send notes/big.bin.',
                                      result['message'])
                        self.assertNotIn('Sync again', result['message'])
                        self.assertEqual(big.read_bytes(), kept)
            # Nor does one that can't be sent hold up the scenes after it.
            big.write_bytes(kept + b'y')
            (self.book / 'notes/later.md').write_text('Small.')
            with full:
                result = self.sync(timeline=False)
            self.assertEqual((result['uploaded'], result['skipped']), (1, ['notes/big.bin']))
            self.assertEqual((self.remote / 'notes/later.md').read_text(), 'Small.')
        self.assertEqual([p for p in home.rglob('.upload-*')], [])

    def test_hidden_words_come_back_if_their_scene_was_saved_during_the_scan(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        for own in ('-ideas.md', ''):
            with self.subTest(own=own):
                for old in note.parent.glob('*interrupted*'):
                    old.unlink()
                text = f'Only here{own}.'
                note.write_text(text)
                if not own:
                    self.sync()  # the same on Drive, so the hidden one would be let go
                hidden = note.with_name(module.ASIDE + 'a' * 16 + own)
                hidden.write_text(text)
                real = self.service.scan_remote

                def scan_remote(folder, **kwargs):
                    found = real(folder, **kwargs)
                    if kwargs.get('recursive', True):
                        note.write_text('Saved during the scan.')
                    return found

                with mock.patch.object(self.service, 'scan_remote', scan_remote):
                    self.sync()
                self.assertFalse(hidden.exists())
                self.assertIn(text, [p.read_text() for p in note.parent.glob('*.md')])

    def test_words_written_just_before_a_program_closes_a_hidden_file_are_kept(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        hidden = note.with_name(module.ASIDE + 'e' * 16 + '-ideas.md')
        hidden.write_bytes(note.read_bytes())

        def closes_now(path):
            with hidden.open('ab') as program:
                program.write(b'At the last moment.')
            return False

        with mock.patch.object(module, 'in_use', closes_now):
            self.sync()
        self.assertFalse(hidden.exists())
        self.assertTrue(any('At the last moment.' in p.read_text() for p in note.parent.glob('*.md')))

    def test_a_scene_that_could_not_get_its_name_back_is_reported(self):
        self.service.enable(str(self.book))
        self.sync()
        note, words = self.book / 'notes/ideas.md', (self.book / 'notes/ideas.md').read_text()
        (self.remote / 'notes/ideas.md').unlink()
        with mock.patch.object(module, 'in_use', return_value=True), \
                mock.patch.object(self.service, 'keep_in_history') as sent:
            self.assertEqual(self.sync()['skipped'], ['notes/ideas.md'])
        sent.assert_not_called()  # or it would be, at every sync until the program closes it
        with mock.patch.object(module, 'in_use', lambda path: path.name.startswith(module.ASIDE)):
            # Something opened it just now, so it stays, and nothing changed here.
            result = self.sync()
            self.assertEqual((result['skipped'], result['changed']), (['notes/ideas.md'], []))
            self.assertEqual(note.read_text(), words)
            with mock.patch.object(self.service, 'return_name', side_effect=PermissionError(13, 'denied')):
                result = self.sync()
        self.assertEqual((result['status'], result['changed']), ('refused', ['notes/ideas.md']))
        self.assertFalse(note.exists())
        # What the other program writes in it meanwhile brings it back.
        [hidden] = note.parent.glob(module.ASIDE + '*')
        self.assertEqual(hidden.read_text(), words)
        hidden.write_text(words + 'More.')
        result = self.sync()
        self.assertEqual((result['uploaded'], result['changed']), (1, ['notes/ideas.md']))
        self.assertEqual(note.read_text(), words + 'More.')

    def test_told_to_stop_it_stops_and_the_scene_keeps_its_name(self):
        with mock.patch.object(module.os.path, 'samestat', side_effect=module.Stopped), \
                self.assertRaises(module.Stopped):
            module.in_use(Path(__file__))
        self.service.enable(str(self.book))
        self.sync()
        note, real = self.book / 'notes/ideas.md', module.Service.unchanged
        words = note.read_text()

        def stop(service, path, expected):
            if path.name.startswith(module.ASIDE):
                raise module.Stopped
            return real(service, path, expected)

        for change in (lambda file: file.write_text('From the phone.'), lambda file: file.unlink()):
            change(self.remote / 'notes/ideas.md')
            with mock.patch.object(module.Service, 'unchanged', stop), self.assertRaises(module.Stopped):
                self.sync()
            self.assertEqual(note.read_text(), words)
            self.assertEqual([p.name for p in note.parent.glob(module.ASIDE + '*')], [])

    def test_hidden_words_stay_if_the_scene_with_them_is_saved_over_during_the_check(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        note.write_text('Only here.')
        (self.remote / 'notes/ideas.md').write_text('From the phone.')
        hidden = note.with_name(module.ASIDE + 'c' * 16 + '-ideas.md')
        hidden.write_text('Only here.')

        def saves_now(path):
            note.write_text('Something else.')
            return False

        with mock.patch.object(module, 'in_use', saves_now):
            self.sync()
        texts = {file.read_text() for file in note.parent.glob('*.md')}
        self.assertLessEqual({'Only here.', 'Something else.'}, texts)

    def test_a_replaced_file_is_reported_even_if_what_follows_fails(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/ideas.md').write_text('From the phone.')
        real, failed = module.sync_directory, []

        def fails(directory):
            if not failed and Path(directory) == self.book / 'notes':
                failed.append(directory)
                raise OSError(5, 'Input/output error')
            return real(directory)

        with mock.patch.object(module, 'sync_directory', fails):
            result = self.sync()
        self.assertEqual((self.book / 'notes/ideas.md').read_text(), 'From the phone.')
        self.assertEqual((result['status'], result['changed']), ('refused', ['notes/ideas.md']))

    def test_a_scene_left_with_drives_version_is_reported_even_if_nothing_else_works(self):
        real, swaps = module.rename_with, []

        def rename_with(source, target, flags):
            if flags == module.RENAME_EXCHANGE:
                swaps.append(target)
                if len(swaps) == 2:
                    raise OSError(5, 'Input/output error')
            return real(source, target, flags)

        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        (self.remote / 'notes/ideas.md').write_text('From the phone.')
        unchanged = self.service.unchanged

        def saved_meanwhile(path, expected):
            return unchanged(path, expected) if len(swaps) != 1 else False

        with mock.patch.object(module, 'rename_with', rename_with), \
                mock.patch.object(self.service, 'unchanged', saved_meanwhile), \
                mock.patch.object(self.service, 'keep_beside', side_effect=OSError(28, 'No space left')):
            result = self.sync()
        self.assertEqual(note.read_text(), 'From the phone.')
        self.assertEqual((result['status'], result['changed']), ('refused', ['notes/ideas.md']))

    def test_a_file_a_program_has_open_is_neither_deleted_nor_lost_when_replaced(self):
        self.service.enable(str(self.book))
        note, phone = self.book / 'notes/ideas.md', self.remote / 'notes/ideas.md'
        self.sync()
        phone.unlink()
        with note.open('ab') as program:
            result = self.sync()
            self.assertEqual((result['deleted'], result['skipped']), (0, ['notes/ideas.md']))
            program.write(b'Written later.')
        self.assertIn('Written later.', note.read_text())
        self.sync()  # it was changed here and deleted there
        self.sync()
        phone.write_text('From the phone.')
        with note.open('ab') as program:
            self.assertEqual(self.sync()['downloaded'], 1)
            program.write(b'And after the swap.')
        self.sync()
        self.assertEqual(note.read_text(), 'From the phone.')
        self.assertTrue(any('And after the swap.' in p.read_text() for p in note.parent.glob('*.md')))
        self.assertEqual([p.name for p in note.parent.glob('.*')], [])

    def test_a_hidden_file_a_program_has_open_is_not_removed_under_it(self):
        self.service.enable(str(self.book))
        self.sync()
        note = self.book / 'notes/ideas.md'
        hidden = note.with_name(module.ASIDE + 'd' * 16 + '-ideas.md')
        hidden.write_bytes(note.read_bytes())
        with hidden.open('ab') as program:
            self.sync()
            self.assertTrue(hidden.exists())
            program.write(b'Written later.')
        self.sync()
        self.assertFalse(hidden.exists())
        self.assertTrue(any('Written later.' in p.read_text() for p in note.parent.glob('*.md')))
        # One nobody has open any more, and that is kept elsewhere, goes.
        hidden.write_bytes(note.read_bytes())
        self.sync()
        self.assertFalse(hidden.exists())

    def test_hidden_words_come_back_if_drive_changed_during_the_scan(self):
        self.service.enable(str(self.book))
        self.sync()
        note, phone = self.book / 'notes/ideas.md', self.remote / 'notes/ideas.md'
        phone.write_text('Listed on Drive.')
        hidden = note.with_name(module.ASIDE + 'b' * 16 + '-ideas.md')
        hidden.write_text('Listed on Drive.')
        real = self.service.scan_remote

        def scan_remote(folder, **kwargs):
            found = real(folder, **kwargs)
            phone.write_text('And changed since.')
            return found

        with mock.patch.object(self.service, 'scan_remote', scan_remote):
            self.sync()
        self.assertFalse(hidden.exists())
        self.assertIn('Listed on Drive.', [p.read_text() for p in note.parent.glob('*.md')])

    def test_hidden_words_come_back_if_both_sides_changed_during_the_scan(self):
        self.service.enable(str(self.book))
        note, phone = self.book / 'notes/ideas.md', self.remote / 'notes/ideas.md'
        note.write_text('The same on both.')
        self.sync()
        hidden = note.with_name(module.ASIDE + 'c' * 16 + '-ideas.md')
        hidden.write_text('The same on both.')
        real = self.service.scan_remote

        def scan_remote(folder, **kwargs):
            found = real(folder, **kwargs)
            note.write_text('Changed here.')
            phone.write_text('And on the phone.')
            return found

        with mock.patch.object(self.service, 'scan_remote', scan_remote):
            self.sync()
        self.assertFalse(hidden.exists())
        self.assertIn('The same on both.', [p.read_text() for p in note.parent.glob('*.md')])

    def test_a_scene_made_on_both_sides_after_a_reconnect_is_an_ordinary_conflict(self):
        self.service.enable(str(self.book))
        self.sync()
        link = self.book / '.grimoire/sync.json'
        link.rename(link.with_name('restore-sync.json'))
        scene = 'manuscript/01-Part/01-Scene.md'
        (self.book / scene).write_text('restored')
        self.service.enable(str(self.book))
        self.assertEqual(self.sync()['pending'], [])
        (self.book / 'notes/new.md').write_text('Mine.')
        (self.remote / 'notes/new.md').write_text('From the phone.')
        result = self.sync()
        self.assertEqual([p['path'] for p in result['pending']], ['notes/new.md'])
        # The restored one is still held back.
        self.assertEqual((self.book / scene).read_text(), 'restored')
        self.assertNotEqual((self.remote / scene).read_text(), 'restored')

    def test_a_conflict_without_a_merge_base_waits_for_the_base_too(self):
        parked = self.book / 'notes/kept.md'
        parked.write_text('Kept.')
        entry = {'path': 'notes/ideas.md', 'parked': 'notes/kept.md', 'merge_base': None}
        kept = module.digests(parked)[0]
        for base, ready in (({}, False), ({'notes/ideas.md': 'a' * 32}, False), ({'notes/ideas.md': kept}, True)):
            for merge_base in (None, str(self.book / 'gone')):
                self.assertEqual(module.mergeable(self.book, entry | {'merge_base': merge_base}, base), ready)

    def test_history_from_one_moment_is_never_replaced(self):
        self.service.enable(str(self.book))
        note = self.book / 'notes/ideas.md'
        frozen = module.datetime(2026, 10, 25, 2, 30, 15)
        clock = mock.Mock(wraps=module.datetime)
        clock.now = lambda tz=None: frozen.replace(tzinfo=tz) if tz else frozen.astimezone()
        for text in ('First.', 'Second.'):
            note.write_text(text)
            self.sync()
            (self.remote / 'notes/ideas.md').write_text('From the phone.' + text)
            with mock.patch.object(module, 'datetime', clock):
                self.assertEqual(self.sync(timeline=False)['downloaded'], 1)
        saved = {p.read_text() for p in (self.drive / 'WrOS-History').rglob('*from WrOS*')}
        self.assertEqual(saved, {'First.', 'Second.'})

    def test_a_pipe_that_takes_a_file_s_name_is_an_error_and_not_a_wait(self):
        pipe = self.book / 'notes/pipe.md'
        os.mkfifo(pipe)
        for read in (module.digests, module.held):
            with self.assertRaisesRegex(OSError, 'ordinary'):
                read(pipe)
        pipe.unlink()
        pipe.symlink_to(self.book / 'notes/ideas.md')
        with self.assertRaises(OSError):
            module.digests(pipe)

    def test_a_file_written_into_while_history_is_sent_is_not_deleted(self):
        self.service.enable(str(self.book))
        note = self.book / 'notes/ideas.md'
        self.sync()
        saved = note.read_bytes()
        (self.remote / 'notes/ideas.md').unlink()
        real = self.service.rclone

        def rclone(*arguments, **kwargs):
            if arguments[0] == 'copyto' and Path(arguments[1]).name == 'upload':
                note.write_bytes(b'Something else.')  # into the same file
                result = real(*arguments, **kwargs)
                note.write_bytes(saved)
                return result
            return real(*arguments, **kwargs)

        with mock.patch.object(self.service, 'rclone', rclone):
            result = self.sync(timeline=False)
        self.assertEqual((result['deleted'], result['skipped']), (0, ['notes/ideas.md']))
        self.assertEqual(note.read_bytes(), saved)
        self.assertEqual(self.sync(timeline=False)['deleted'], 1)

    def test_a_recovered_file_with_a_very_long_suffix_gets_a_name(self):
        local = self.book / 'notes' / ('a.' + 'x' * 250)
        temp = self.book / 'notes/.held'
        temp.write_text('Words.')
        kept = self.service.keep_beside(temp, local)
        self.assertEqual((kept.read_text(), kept.suffix), ('Words.', ''))
        self.assertTrue(kept.name.startswith('Recovered from an interrupted sync '))

    def test_a_later_save_of_the_same_words_as_drive_stays_the_scene(self):
        real, saved = self.service.put_back, []

        def put_back(temp, local, fresh):
            editor = local.with_name('.editor')
            editor.write_text('From the phone.\n')
            saved.append(editor.stat().st_ino)
            os.replace(editor, local)
            return real(temp, local, fresh)

        with mock.patch.object(self.service, 'put_back', put_back):
            note, _ = self.race(lambda f: f.write_text('From the phone.\n'), ['First.\n'])
        self.assertEqual((note.read_text(), note.stat().st_ino), ('From the phone.\n', saved[0]))
        self.assertIn('First.\n', {p.read_text() for p in note.parent.glob('ideas*.md')})

    def test_a_save_that_cannot_go_back_is_named_and_the_scene_counts_as_changed(self):
        real, swaps = module.rename_with, []

        def rename_with(source, target, flags):
            if flags == module.RENAME_EXCHANGE:
                swaps.append(target)
                if len(swaps) == 2:
                    raise OSError(5, 'Input/output error')
            return real(source, target, flags)

        with mock.patch.object(module, 'rename_with', rename_with):
            note, result = self.race(lambda f: f.write_text('From the phone.\n'), ['First.\n'])
        self.assertEqual(note.read_text(), 'From the phone.\n')
        self.assertEqual((result['skipped'], result['changed']), (['notes/ideas.md'], ['notes/ideas.md']))
        kept = next(p for p in note.parent.glob('ideas (from*.md') if 'First.' in p.read_text())
        self.assertIn(kept.name, result['message'])

        # Also when what came out couldn't be looked at, which stops the run.
        swaps.clear()
        unchanged = self.service.unchanged

        def unreadable(path, expected):
            if len(swaps) == 1:
                raise OSError(5, 'Input/output error')
            return unchanged(path, expected)

        with mock.patch.object(module, 'rename_with', rename_with), \
                mock.patch.object(self.service, 'unchanged', unreadable):
            note, result = self.race(lambda f: f.write_text('From the phone again.\n'), ['Second.\n'])
        self.assertEqual((result['status'], result['changed']), ('refused', ['notes/ideas.md']))
        self.assertIn('Second.\n', [p.read_text() for p in note.parent.glob('ideas (from*.md')])

    def test_a_save_left_hidden_by_a_stopped_sync_comes_back(self):
        # The process ends right after a move, in a download and in a delete, and once because
        # there was no room to give the newest save a name.
        note, phone = self.book / 'notes/ideas.md', self.remote / 'notes/ideas.md'
        self.service.enable(str(self.book))
        for stop in ('swap', 'delete', 'full'):
            with self.subTest(stop=stop):
                note.write_text(f'Before {stop}.\n')
                self.sync()
                phone.unlink() if stop == 'delete' else phone.write_text(f'Phone {stop}.\n')
                typed, real, rename = f'Typed {stop}.\n', module.rename_with, os.rename
                swaps = []

                def swap(source, target, flags):
                    if Path(target) == note and flags == module.RENAME_EXCHANGE and not swaps:
                        swaps.append(target)
                        note.write_text(typed)
                        done = real(source, target, flags)
                        if stop == 'swap':
                            raise KeyboardInterrupt
                        note.write_text('Typed again.\n')
                        return done
                    return real(source, target, flags)

                def move(source, target, **kwargs):
                    if Path(source) == note:
                        note.write_text(typed)
                        rename(source, target, **kwargs)
                        raise KeyboardInterrupt
                    return rename(source, target, **kwargs)

                no_room = mock.patch.object(self.service, 'keep_beside', side_effect=OSError(28, 'No space left'))
                with mock.patch.object(module, 'rename_with', swap), mock.patch.object(module.os, 'rename', move), \
                        no_room if stop == 'full' else contextlib.nullcontext(), \
                        contextlib.nullcontext() if stop == 'full' else self.assertRaises(KeyboardInterrupt):
                    result = self.sync()
                if stop == 'full':
                    self.assertEqual((result['status'], result['changed']), ('refused', ['notes/ideas.md']))
                half = note.with_name('.wros-sync-0123456789abcdef-ideas.md.0a1b2c3d.partial')
                half.write_text('Half a downl')
                self.sync()
                self.assertEqual(list(note.parent.glob('*partial*')), [])
                texts = [p.read_text() for p in note.parent.glob('*.md')]
                self.assertIn(typed, texts)
                if stop == 'delete':
                    self.assertEqual(note.read_text(), typed)  # back under its own name
                    self.assertEqual(phone.read_text(), typed)
                if stop == 'full':
                    self.assertIn('Typed again.\n', texts)
                self.assertEqual(list(note.parent.glob('.wros-sync-*')), [])
                for extra in note.parent.glob('ideas (from*'):
                    extra.unlink()

    def test_only_what_is_sure_to_be_kept_is_cleared_after_a_stopped_sync(self):
        self.service.enable(str(self.book))
        notes, other = self.book / 'notes', self.book / 'notes/other.md'
        other.write_text('Typed twice.')
        self.sync()
        # Those words are gone from the other note now, here and on Drive, but not from its record.
        other.write_text('Rewritten here.')
        (self.remote / 'notes/other.md').write_text('Rewritten on the phone.')
        (notes / '.wros-sync-0123456789abcdef-ideas.md').write_text('Typed twice.')
        # Its own older words prove nothing either while neither side has settled.
        (notes / '.wros-sync-fedcba9876543210-other.md').write_text('Typed twice.')
        # A name of the writer's own that ends like a half download, and a real half download.
        odd = module.aside(notes, 'draft.0a1b2c3d.partial')
        odd.write_text('A whole draft.')
        long = notes / '.wros-sync-0123456789abcdef.0a1b2c3d.partial'
        long.write_text('Half a downl')
        self.sync()
        texts = [p.read_text() for p in notes.iterdir()]
        self.assertEqual(texts.count('Typed twice.'), 2)
        self.assertIn('A whole draft.', texts)
        self.assertNotIn('Half a downl', texts)
        self.assertEqual(list(notes.glob('.wros-sync-*')), [])

    def test_a_save_is_kept_beside_on_a_drive_without_hard_links(self):
        self.service.enable(str(self.book))
        self.sync()
        left = self.book / 'notes/.wros-sync-0123456789abcdef-ideas.md'
        left.write_text('Typed before the power went.')
        with mock.patch.object(module.os, 'link', side_effect=PermissionError(1, 'Operation not permitted')):
            self.assertEqual(self.sync()['status'], 'synced')
        kept = [p.read_text() for p in left.parent.glob('ideas (from WrOS*')]
        self.assertEqual(kept, ['Typed before the power went.'])
        self.assertFalse(left.exists())

    def test_a_newer_save_is_kept_when_it_cannot_be_swapped_back(self):
        for missing in (False, True):
            with self.subTest(missing=missing):
                self.service.enable(str(self.book))
                self.sync()
                note = self.book / 'notes/ideas.md'
                (self.remote / 'notes/ideas.md').write_text(f'From the phone {missing}.\n')
                real, swaps = module.rename_with, []

                def swap(source, target, flags):
                    if flags != module.RENAME_EXCHANGE:
                        return real(source, target, flags)
                    swaps.append(target)
                    if len(swaps) == 1:
                        note.write_text(f'Typed {missing}.\n')
                        return real(source, target, flags)
                    if missing:
                        note.unlink()  # the editor is between moving the old file and writing
                        raise FileNotFoundError(2, 'No such file')
                    raise OSError(5, 'Input/output error')

                with mock.patch.object(module, 'rename_with', swap):
                    self.assertEqual(self.sync()['downloaded'], 0)
                self.assertEqual(len(swaps), 2)
                self.assertIn(f'Typed {missing}.\n', [p.read_text() for p in note.parent.glob('ideas*.md')])
                self.assertEqual(list(note.parent.glob('.wros-sync-*')), [])

    def test_a_new_file_made_during_its_download_is_never_replaced(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/new.md').write_text('New on the phone.\n')
        note, real = self.book / 'notes/new.md', module.rename_with

        def swap(source, target, flags):
            note.write_text('New on the laptop.\n')
            return real(source, target, flags)

        with mock.patch.object(module, 'rename_with', swap):
            result = self.sync()
        self.assertEqual(note.read_text(), 'New on the laptop.\n')
        self.assertEqual((result['downloaded'], result['skipped']), (0, ['notes/new.md']))
        self.assertEqual(list(note.parent.glob('.wros-sync-*')), [])

    def test_a_file_that_cannot_be_checked_after_moving_goes_back(self):
        for remote, text in ((None, 'Ideas.\n'), ('From the phone.\n', 'Ideas.\n')):
            with self.subTest(remote=remote):
                self.service.enable(str(self.book))
                self.sync()
                note, phone = self.book / 'notes/ideas.md', self.remote / 'notes/ideas.md'
                phone.unlink() if remote is None else phone.write_text(remote)
                real, seen = self.service.unchanged, []

                def unreadable(path, expected):
                    if path.name.startswith('.wros-sync-'):
                        seen.append(path)
                        raise OSError(5, 'Input/output error')
                    return real(path, expected)

                with mock.patch.object(self.service, 'unchanged', unreadable), self.assertRaises(OSError):
                    self.sync()
                self.assertEqual(len(seen), 1)
                self.assertEqual(note.read_text(), text)
                phone.write_text(text)
                self.sync()

    def test_a_save_that_lands_during_a_delete_stays(self):
        note, result = self.race(lambda f: f.unlink(), ['Typed meanwhile.\n'])
        self.assertEqual(note.read_text(), 'Typed meanwhile.\n')
        self.assertEqual((result['deleted'], result['skipped']), (0, ['notes/ideas.md']))

    def test_a_drive_without_the_swap_still_syncs(self):
        self.service.enable(str(self.book))
        self.sync()
        (self.remote / 'notes/ideas.md').write_text('From the phone.\n')
        (self.remote / 'notes/new.md').write_text('New on the phone.\n')
        with mock.patch.object(module, 'rename_with', return_value=False):
            result = self.sync()
        self.assertEqual(result['downloaded'], 2)
        self.assertEqual((self.book / 'notes/ideas.md').read_text(), 'From the phone.\n')
        self.assertEqual((self.book / 'notes/new.md').read_text(), 'New on the phone.\n')


class Copies(unittest.TestCase):
    """The complete copies of projects and of Brain, in a folder of their own."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='wros-sync-test-')
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.drive = self.base / 'drive'
        self.drive.mkdir()
        backup_state = self.base / 'backup-state'
        backup_state.mkdir(mode=0o700)
        config = backup_state / 'rclone.conf'
        config.write_text(f'[wros-google]\ntype = alias\nremote = {self.drive}\n')
        config.chmod(0o600)
        self.service = module.Service(self.base / 'sync-state', backup_state)
        self.there = self.drive / 'WrOS-Copy'

    def source(self, data=b'Wren lit the lamp.'):
        path = self.base / 'book.wros'
        path.write_bytes(data)
        return str(path), len(data), hashlib.sha256(data).hexdigest()

    def put(self, name='projects/a/red/book-1.wros', data=b'Wren lit the lamp.'):
        path, size, sha256 = self.source(data)
        return self.service.copy_put(path, name, size, sha256)

    def files(self):
        return sorted(p.relative_to(self.there).as_posix() for p in self.there.rglob('*') if p.is_file())

    def test_r7_copy_upload_keeps_the_open_file_across_publication(self):
        name = 'projects/a/red/one'
        path, size, sha = self.source(b'Original.')
        path = Path(path)
        outside = self.base / 'outside'
        outside.write_bytes(b'Unrelated.')
        rclone = self.service.rclone

        def replace(*args, **kwargs):
            if args[0] == 'copyto':
                path.rename(self.base / 'previous')
                path.symlink_to(outside)
                self.assertEqual(Path(args[1]).read_bytes(), b'Original.')
            return rclone(*args, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=replace):
            self.service.copy_put(str(path), name, size, sha)
        self.assertEqual((self.there / name).read_bytes(), b'Original.')
        self.assertEqual(self.files(), [name])

    def test_r7_copy_download_staging_is_outside_the_sync_inventory(self):
        target = self.base / 'downloaded'
        name = 'projects/a/red/one'

        def download(op, source, staged, *args, **kwargs):
            Path(staged).write_bytes(b'Still coming in.')
            self.assertNotIn(Path(staged).parent.name + '/download', module.scan_local(self.base))
            return True

        with mock.patch.object(self.service, 'copy_rclone', side_effect=download):
            self.service.copy_get(name, str(target))
        self.assertEqual(target.read_bytes(), b'Still coming in.')

    def test_r7_copy_download_reports_a_missing_destination_folder(self):
        request = dict(op='copy-get', name='projects/a/red/one',
                       path=str(self.base / 'missing' / 'file'), size=1)
        with mock.patch.object(self.service, 'rclone') as run:
            result = module.copies(self.service, request)
        self.assertEqual(result['trouble'], 'here')
        self.assertIn('download could not be saved', result['why'])
        run.assert_not_called()

    def test_r7_copy_download_reports_a_transfer_limit_as_laptop_space(self):
        name = 'projects/a/red/one'
        data = b'New words.'
        target = self.base / 'downloaded'
        request = dict(op='copy-get', name=name, path=str(target),
                       size=len(data), sha256=hashlib.sha256(data).hexdigest())
        limit = mock.Mock(returncode=8, stderr=b'Transfer limit reached')
        for duplicate in [False, True]:
            with self.subTest(duplicate):
                def download(op, source, *args, **kwargs):
                    if duplicate and op == 'copyto':
                        Path(args[0]).write_bytes(b'Old words.')
                        return mock.Mock(returncode=0)
                    return limit

                with mock.patch.object(self.service, 'rclone', side_effect=download) as run:
                    result = module.copies(self.service, request)
                self.assertEqual(result['trouble'], 'here')
                self.assertIn('free space', result['why'])
                self.assertIn(run.call_args.args[0], ['copyto', 'cat'])
                self.assertFalse(target.exists())

    def get_among_doubles(self, first, doubles, good, room=None, known=64):
        """Bring back `good`. A lookup by name finds `first`, or runs out of room for None."""
        target = self.base / 'downloaded'
        target.unlink(missing_ok=True)
        request = dict(op='copy-get', name='projects/a/red/one', path=str(target),
                       size=len(good), sha256=hashlib.sha256(good).hexdigest()[:known])
        full = mock.Mock(returncode=8, stderr=b'Transfer limit reached')
        most = []

        def answer(op, source, *args, stdout=None, **kwargs):
            if op == 'copyto':
                if first is None:
                    return full
                Path(args[0]).write_bytes(first)
                return mock.Mock(returncode=0)
            limit = args[args.index('--max-transfer') + 1] if '--max-transfer' in args else None
            sent = b''.join(doubles)
            cut = sent if limit is None else sent[:int(limit[:-1])]
            # As rclone writes: to the file it was given, until nobody reads any more.
            with contextlib.suppress(BrokenPipeError):
                for at in range(0, len(cut), 1000):
                    os.write(stdout.fileno(), cut[at:at + 1000])
            most.append(max((f.stat().st_size for f in self.base.glob('.wros-copy-*/download')), default=0))
            return full if len(cut) < len(sent) else mock.Mock(returncode=0)

        free = mock.Mock(free=module.FREE_AFTER + (room or 10**9))
        with mock.patch.object(self.service, 'rclone', side_effect=answer), \
                mock.patch.object(module.shutil, 'disk_usage', return_value=free):
            result = module.copies(self.service, request)
        self.assertEqual(list(self.base.glob('.wros-copy-*')), [])
        return result, target.read_bytes() if target.exists() else None, max(most, default=0)

    def test_the_beginning_of_a_checksum_finds_the_good_one(self):
        # All that the name of a copy's list says.
        good, bad = b'good' * 1000, b'bad!' * 1000
        for first in [good, bad, b'short', None]:
            with self.subTest(first=first and first[:5]):
                result, there, _ = self.get_among_doubles(first, [bad, good], good, known=16)
                self.assertNotIn('trouble', result)
                self.assertEqual(there, good)
        result, there, _ = self.get_among_doubles(bad, [bad, bad], good, known=16)
        self.assertEqual((result.get('trouble'), there), ('missing', None))

    def test_a_good_copy_comes_back_from_among_damaged_ones(self):
        size = 300_000
        good, bad = b'good' * (size // 4), b'bad!' * (size // 4)
        for doubles in [[good], [good, bad], [bad, good], [bad, bad, good, bad]]:
            # There is room for one, not for two.
            for first in [bad, b'short', None]:
                with self.subTest(doubles=[d[:4] for d in doubles], first=first and first[:5]):
                    result, there, most = self.get_among_doubles(first, doubles, good, room=size * 3 // 2)
                    self.assertNotIn('trouble', result)
                    self.assertEqual(there, good)
                    self.assertLessEqual(most, size)

    def test_no_good_copy_among_damaged_ones_is_said(self):
        good, bad = b'good' * 50_000, b'bad!' * 50_000
        for doubles in [[], [bad], [bad, bad]]:
            result, there, _ = self.get_among_doubles(bad, doubles, good)
            self.assertEqual((result['trouble'], there), ('missing', None))
            # The one that was found didn't fit, and no other will do.
            result, there, _ = self.get_among_doubles(None, doubles, good)
            self.assertEqual((result['trouble'], there), ('here', None))

    def test_r7_copy_command_reports_an_invalid_invocation(self):
        failed = mock.Mock(returncode=2, stderr=b'Usage:\nInvalid option\n')
        with mock.patch.object(self.service, 'rclone', return_value=failed):
            result = module.copies(self.service, dict(op='copy-list', name='projects/a'))
        self.assertEqual(result['trouble'], 'here')
        self.assertIn('Invalid option', result['why'])
        self.assertIn('2', result['why'])

    def test_r5_a_download_can_land_without_hard_links(self):
        self.put()
        name = 'projects/a/red/book-1.wros'
        target = self.base / 'downloaded'
        with mock.patch.object(module.os, 'link', side_effect=OSError(errno.EOPNOTSUPP, 'No links')):
            self.service.copy_get(name, str(target))
        self.assertEqual(target.read_bytes(), b'Wren lit the lamp.')
        target.unlink()
        with mock.patch.object(module, 'rename_with', return_value=False):
            self.service.copy_get(name, str(target))
        self.assertEqual(target.read_bytes(), b'Wren lit the lamp.')

    def test_r4_a_download_does_not_follow_a_swapped_parent(self):
        into, away = self.base / 'into', self.base / 'away'
        into.mkdir()
        away.mkdir()

        saved = self.base / 'saved'

        def swap(op, source, target, *args, **kwargs):
            into.rename(saved)
            into.symlink_to(away)
            staged = Path(target)
            staged.parent.mkdir(exist_ok=True)
            staged.write_bytes(b'copy')
            return True

        with mock.patch.object(self.service, 'copy_rclone', swap):
            self.service.copy_get('projects/a/red/x', str(into / 'x'))
        self.assertFalse((away / 'x').exists())
        self.assertEqual((saved / 'x').read_bytes(), b'copy')

    def test_r4_forget_removes_interrupted_uploads(self):
        self.put()
        part = self.there / 'projects/a/red/.part-9999999999-0123456789abcdef'
        part.write_bytes(b'old words')
        module.copies(self.service, dict(op='copy-list', name='projects/a', forget='red'))
        self.assertFalse(part.exists())

    def test_r6_only_our_partial_upload_names_are_erased(self):
        old = '.part-1-0123456789abcdef'
        fresh = '.part-9999999999-0123456789abcdef'
        others = ['.part-1-notes.txt', '.part-1-', '.part-1-ABCDEF0123456789']
        rows = [dict(Path=f'red/{leaf}', Size=1) for leaf in [old, fresh, *others]]
        answer = mock.Mock(stdout=json.dumps(rows).encode())
        for forget, removed in [(None, [old]), ('red', [old, fresh])]:
            with mock.patch.object(self.service, 'copy_rclone', return_value=answer), \
                 mock.patch.object(self.service, 'copy_erase') as erase:
                self.service.copy_list('projects/a', forget)
            self.assertEqual([c.args[0].rsplit('/', 1)[-1] for c in erase.call_args_list], removed)

    def test_an_empty_file_comes_back_empty_whatever_has_its_name(self):
        name = 'projects/a/red/empty.txt'
        empty = hashlib.sha256(b'').hexdigest()

        def download(*args, **kwargs):
            Path(args[2]).write_bytes(data)
            return True

        for data in b'damaged', b'':
            with self.subTest(data), mock.patch.object(self.service, 'copy_rclone', download):
                path = self.base / f'restored-{len(data)}'
                self.service.copy_get(name, str(path), 0, empty)
                self.assertEqual(path.read_bytes(), b'')

    def test_r4_a_download_keeps_a_new_file(self):
        to = self.base / 'new'

        def save(op, source, target, *args, **kwargs):
            to.write_bytes(b'new words')
            Path(target).write_bytes(b'copy')
            return True

        with mock.patch.object(self.service, 'copy_rclone', save):
            with contextlib.suppress(module.CopyTrouble, ValueError, OSError):
                self.service.copy_get('projects/a/red/x', str(to))
        self.assertEqual(to.read_bytes(), b'new words')

    def test_r3_upload_does_not_reopen_a_replaced_folder(self):
        local = self.base / 'local'
        local.mkdir()
        path = local / 'words'
        data = b'Original'
        path.write_bytes(data)
        away = self.base / 'away'
        away.mkdir()
        (away / 'words').write_bytes(b'Private')
        rclone = self.service.rclone

        def swap(*args, **kwargs):
            if args[0] == 'copyto':
                local.rename(self.base / 'old')
                local.symlink_to(away)
                self.assertEqual(Path(args[1]).read_bytes(), data)
            return rclone(*args, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=swap):
            self.service.copy_put(str(path), 'projects/a/red/x', len(data), hashlib.sha256(data).hexdigest())

    def test_r3_duplicates_are_not_erased_before_publication(self):
        name = 'projects/a/red/book-1.wros'
        self.put(name)
        path, size, sha = self.source()
        rclone = self.service.rclone

        good = {'Path': 'book-1.wros', 'Size': size}
        bad = {'Path': 'book-1.wros', 'Size': 0}

        def interrupt(*args, **kwargs):
            if args[0] == 'lsjson' and '--stat' not in args:
                return mock.Mock(returncode=0, stdout=json.dumps(rows).encode())
            if args[0] == 'moveto':
                raise module.CopyTrouble('offline', 'Stopped')
            return rclone(*args, **kwargs)

        for rows in ([good, bad], [bad, good]):
            with mock.patch.object(self.service, 'rclone', side_effect=interrupt):
                with self.assertRaises(module.CopyTrouble):
                    self.service.copy_put(path, name, size, sha, others=1)
            self.assertEqual((self.there / name).read_bytes(), b'Wren lit the lamp.')

    def test_duplicates_of_the_right_size_go_only_if_drive_says_they_are_wrong(self):
        name = 'projects/a/red/book-1.wros'
        path, size, sha = self.source()
        md5 = hashlib.md5(Path(path).read_bytes()).hexdigest()
        rclone = self.service.rclone
        row = lambda **sums: {'Path': 'book-1.wros', 'Size': size, 'Hashes': sums}
        wrong, right, unsaid = row(sha256='0' * 64), row(sha256=sha), {'Path': 'book-1.wros', 'Size': size}
        for rows, goes in [([wrong, wrong], True), ([row(md5='0' * 32), wrong], True),
                           ([wrong, right], False), ([row(md5=md5), wrong], False), ([wrong, unsaid], False)]:
            self.put(name)
            erased = []

            def answer(*args, **kwargs):
                if args[0] == 'lsjson' and '--stat' not in args:
                    return mock.Mock(returncode=0, stdout=json.dumps(rows).encode())
                if args[0] == 'deletefile':
                    erased.append(args[1])
                return rclone(*args, **kwargs)

            with self.subTest(rows=rows), mock.patch.object(self.service, 'rclone', side_effect=answer):
                if goes:
                    self.service.copy_put(path, name, size, sha, others=1)
                    self.assertEqual((self.there / name).read_bytes(), Path(path).read_bytes())
                else:
                    with self.assertRaises(module.CopyTrouble):
                        self.service.copy_put(path, name, size, sha, others=1)
                self.assertEqual(any(at.endswith(name) for at in erased), goes)

    def test_there_and_back(self):
        self.assertEqual(self.service.copy_list('projects'), {'files': []})
        self.put()
        self.put('projects/b/red/book-2.wros', b'Other words.')
        self.assertEqual(self.files(), ['projects/a/red/book-1.wros', 'projects/b/red/book-2.wros'])
        rows = {row['name']: row for row in self.service.copy_list('projects')['files']}
        self.assertEqual(sorted(rows), ['a/red/book-1.wros', 'b/red/book-2.wros'])
        self.assertEqual(rows['a/red/book-1.wros']['size'], 18)
        self.assertEqual(rows['a/red/book-1.wros']['sha256'], hashlib.sha256(b'Wren lit the lamp.').hexdigest())
        self.assertEqual([row['name'] for row in self.service.copy_list('projects/a')['files']], ['red/book-1.wros'])
        to = self.base / 'back'
        self.service.copy_get('projects/a/red/book-1.wros', str(to))
        self.assertEqual(to.read_bytes(), b'Wren lit the lamp.')
        self.service.copy_delete('projects/a/red/book-1.wros')
        self.assertEqual(self.files(), ['projects/b/red/book-2.wros'])
        # Forgotten words must be gone, not in Drive's bin.
        answer = mock.Mock(returncode=0)
        with mock.patch.object(self.service, 'rclone', return_value=answer) as rclone:
            self.service.copy_delete('projects/b/red/book-2.wros')
        self.assertIn('--drive-use-trash=false', rclone.call_args.args)

    def test_what_isnt_a_file_of_ours_isnt_listed(self):
        rows = [{'Path': 'a/notes.docx', 'Size': -1}, {'Path': 'a/red/book-1.wros', 'Size': 5},
                {'Path': '../away', 'Size': 5}]
        answer = mock.Mock(returncode=0, stdout=json.dumps(rows).encode())
        with mock.patch.object(self.service, 'rclone', return_value=answer):
            files = self.service.copy_list('projects')['files']
        self.assertEqual(files, [{'name': 'a/red/book-1.wros', 'size': 5, 'sha256': None}])

    def test_two_copies_at_once_dont_get_in_each_others_way(self):
        with mock.patch.object(module.fcntl, 'flock', side_effect=BlockingIOError):
            said = module.copies(self.service, {'op': 'copy-list', 'name': 'projects'})
        self.assertEqual(said['trouble'], 'here')
        self.assertIn('still running', said['why'])

    def test_r2_a_missing_partial_file_is_not_published(self):
        run = self.service.copy_rclone

        def lose(*args, **kwargs):
            return None if args[0] == 'moveto' else run(*args, **kwargs)

        with mock.patch.object(self.service, 'copy_rclone', side_effect=lose):
            with self.assertRaises(module.CopyTrouble):
                self.put()

    def test_a_file_gets_its_name_only_once_it_is_whole(self):
        rclone = self.service.rclone

        def look(*arguments, **kwargs):
            if arguments[0] == 'moveto':
                self.assertEqual(len(self.files()), 1)
                self.assertIn('/.part-', self.files()[0])
                self.assertEqual(self.service.copy_list('projects'), {'files': []})
            return rclone(*arguments, **kwargs)

        with mock.patch.object(self.service, 'rclone', side_effect=look):
            self.put()
        self.assertEqual(self.files(), ['projects/a/red/book-1.wros'])

    def test_what_arrived_must_be_what_was_meant(self):
        path, size, sha256 = self.source()
        # It changed since the app looked at it.
        self.source(b'Wren lit the lump.')
        with self.assertRaises(module.CopyTrouble) as raised:
            self.service.copy_put(path, 'projects/a/red/book-1.wros', size, sha256)
        self.assertEqual(raised.exception.kind, 'here')
        self.assertEqual(self.files(), [])
        rclone = self.service.rclone

        def damage(*arguments, **kwargs):
            result = rclone(*arguments, **kwargs)
            if arguments[0] == 'copyto':
                next(self.there.rglob('.part-*')).write_bytes(b'Wren lit the lump.')
            return result

        with mock.patch.object(self.service, 'rclone', side_effect=damage):
            with self.assertRaises(module.CopyTrouble) as raised:
                self.put()
        self.assertEqual(raised.exception.kind, 'offline')
        self.assertEqual(self.files(), [])

    def test_other_files_of_one_name_go_once_the_new_one_has_arrived(self):
        path, size, sha256 = self.source()
        name = 'projects/a/red/book-1.wros'
        request = {'op': 'copy-put', 'path': path, 'name': name, 'size': size, 'sha256': sha256, 'others': 2}
        there = json.dumps({'Size': size, 'Hashes': {'sha256': sha256}}).encode()
        for arrives in (True, False):
            asked = []

            def rclone(*arguments, **kwargs):
                asked.append(arguments)
                if arrives:
                    if arguments[0] == 'lsjson' and '--stat' not in arguments:
                        bad = [{'Path': 'book-1.wros', 'Size': 0}] * 3
                        return mock.Mock(returncode=0, stdout=json.dumps(bad).encode(), stderr=b'')
                    return mock.Mock(returncode=0, stdout=there, stderr=b'')
                return mock.Mock(returncode=1, stdout=b'', stderr=b'dial tcp: no such host')

            with self.subTest(arrives), mock.patch.object(self.service, 'rclone', side_effect=rclone):
                said = module.copies(self.service, request)
                steps = [arguments[0] for arguments in asked]
                if not arrives:
                    self.assertEqual((said['trouble'], steps), ('offline', ['copyto']))
                    continue
                self.assertEqual(said, {})
                self.assertEqual(steps, ['copyto', 'lsjson', 'lsjson', 'deletefile', 'deletefile', 'moveto'])
                final = asked[-1][2]
                self.assertEqual([arguments[1] for arguments in asked[3:5]], [final, final])

    def test_what_an_upload_left_behind_goes_after_a_day(self):
        folder = self.there / 'projects/a/red'
        folder.mkdir(parents=True)
        now = 1_800_000_000
        # By its name: on Drive a file is as old as the one that was sent.
        new, old = (f'.part-{now - hours * 3600}-0123456789abcdef' for hours in (1, 30))
        for name in (new, old, '.part-whatever', 'old.wros'):
            (folder / name).write_bytes(b'words')
            os.utime(folder / name, (1, 1))
        with mock.patch.object(module.time, 'time', return_value=now):
            self.assertEqual([row['name'] for row in self.service.copy_list('projects')['files']], ['a/red/old.wros'])
        left = [f'projects/a/red/{name}' for name in (new, '.part-whatever', 'old.wros')]
        self.assertEqual(self.files(), left)

    def test_two_files_of_one_name_are_both_named(self):
        row = {'Path': 'a/red/x.wros', 'Size': 1, 'Hashes': {}, 'ModTime': '2026-12-25T10:00:00Z'}
        answer = mock.Mock(returncode=0, stdout=json.dumps([row, row]).encode())
        with mock.patch.object(self.service, 'rclone', return_value=answer):
            files = self.service.copy_list('projects')['files']
        self.assertEqual(files, [{'name': 'a/red/x.wros', 'size': 1, 'sha256': None}] * 2)

    def test_names_stay_in_the_folder_of_the_copies(self):
        path, size, sha256 = self.source()
        for name in ('../WrOS/x', '/x', 'projects/../../x', 'projects//x', '', 'projects/.part-x', 'WrOS\\x', 5, None):
            with self.subTest(name), mock.patch.object(self.service, 'rclone') as rclone:
                for call in (lambda: self.service.copy_put(path, name, size, sha256),
                             lambda: self.service.copy_get(name, str(self.base / 'x')),
                             lambda: self.service.copy_delete(name),
                             lambda: self.service.copy_list(name)):
                    with self.assertRaises(ValueError):
                        call()
                rclone.assert_not_called()

    def test_a_download_never_goes_over_a_file_or_through_a_link(self):
        self.put()
        to = self.base / 'mine'
        to.write_text('mine')
        with self.assertRaises(ValueError):
            self.service.copy_get('projects/a/red/book-1.wros', str(to))
        self.assertEqual(to.read_text(), 'mine')
        with self.assertRaises(module.CopyTrouble) as raised:
            self.service.copy_get('projects/a/red/gone.wros', str(self.base / 'gone'))
        self.assertEqual(raised.exception.kind, 'missing')

    def test_a_download_refuses_links_to_another_folder(self):
        self.put()
        into = self.base / 'into'
        into.mkdir()
        outside = self.base / 'outside'
        outside.mkdir()
        (outside / 'mine').write_bytes(b'mine')
        (into / 'link').symlink_to(outside / 'mine')
        (into / 'dangling').symlink_to(outside / 'new')
        (into / 'parent').symlink_to(outside, target_is_directory=True)
        for name in ('link', 'dangling', 'parent/new'):
            with self.subTest(name):
                with self.assertRaises(ValueError):
                    self.service.copy_get('projects/a/red/book-1.wros', str(into / name))
                self.assertEqual(list(outside.iterdir()), [outside / 'mine'])
                self.assertEqual((outside / 'mine').read_bytes(), b'mine')

    def test_each_trouble_has_its_own_name(self):
        said = {
            'full': b"googleapi: Error 403: The user's Drive storage quota has been exceeded., storageQuotaExceeded",
            'limited': b'googleapi: Error 403: User rate limit exceeded., userRateLimitExceeded',
            'signed-out': b'couldn\'t fetch token: oauth2: "invalid_grant" "Token has been expired or revoked."',
            'offline': b'dial tcp: lookup www.googleapis.com: no such host',
        }
        path, size, sha256 = self.source()
        for kind, error in said.items():
            answer = mock.Mock(returncode=1, stdout=b'', stderr=error)
            for call in (lambda: self.service.copy_list('projects'),
                         lambda: self.service.copy_put(path, 'projects/a/red/x', size, sha256),
                         lambda: self.service.copy_get('projects/a/red/x', str(self.base / 'x')),
                         lambda: self.service.copy_delete('projects/a/red/x')):
                with self.subTest(kind), mock.patch.object(module.subprocess, 'run', return_value=answer):
                    with self.assertRaises(module.CopyTrouble) as raised:
                        call()
                    self.assertEqual(raised.exception.kind, kind)
        late = module.subprocess.TimeoutExpired('rclone', 1)
        with mock.patch.object(module.subprocess, 'run', side_effect=late):
            with self.assertRaises(module.CopyTrouble) as raised:
                self.put()
        self.assertEqual(raised.exception.kind, 'offline')

    def test_a_big_file_gets_the_time_it_needs(self):
        room = mock.Mock(free=8 * 1024**3)
        with mock.patch.object(module.subprocess, 'run', side_effect=OSError) as run, \
                mock.patch.object(module.shutil, 'disk_usage', return_value=room):
            with self.assertRaises(module.CopyTrouble):
                self.service.copy_get('files/x', str(self.base / 'x'), 4 * 1024**3)
            run.reset_mock()
            with self.assertRaises(module.CopyTrouble) as raised:
                self.service.copy_get('files/x', str(self.base / 'x'), 8 * 1024**3)
            self.assertEqual(raised.exception.kind, 'here')
            run.assert_not_called()
            with self.assertRaises(module.CopyTrouble):
                self.service.copy_get('files/x', str(self.base / 'x'), 4 * 1024**3)
        # At 100 kB a second.
        self.assertGreater(run.call_args.kwargs['timeout'], 40_000)

    def test_requests_and_replies(self):
        state = self.service.state

        def call(op, **fields):
            stdin = mock.Mock(buffer=io.BytesIO(json.dumps({'op': op, **fields}).encode()))
            with mock.patch.object(module.sys, 'stdin', stdin), \
                    mock.patch('sys.stdout', new_callable=io.StringIO) as stdout:
                module.main()
            return json.loads(stdout.getvalue())

        with mock.patch.dict(module.os.environ, {'WROS_SYNC_STATE_DIR': str(state),
                                               'WROS_BACKUP_STATE_DIR': str(self.service.config.parent)}), \
                mock.patch.object(module.os, 'geteuid', return_value=1000), \
                mock.patch.object(module.signal, 'signal'):
            path, size, sha256 = self.source()
            name = 'projects/a/red/book-1.wros'
            # A long upload here doesn't keep the readable sync waiting.
            with (state / 'operation.lock').open('wb') as lock:
                module.fcntl.flock(lock, module.fcntl.LOCK_EX | module.fcntl.LOCK_NB)
                self.assertEqual(call('copy-put', path=path, name=name, size=size, sha256=sha256),
                                 {'ok': True, 'data': {}})
            rows = call('copy-list', name='projects')['data']['files']
            self.assertEqual([row['name'] for row in rows], ['a/red/book-1.wros'])
            self.assertEqual(call('copy-get', name=name, path=str(self.base / 'back'), size=size), {'ok': True, 'data': {}})
            gone = call('copy-get', name='projects/x', path=str(self.base / 'x'), size=1)
            self.assertTrue(gone['ok'])
            self.assertEqual(gone['data']['trouble'], 'missing')
            self.assertTrue(gone['data']['why'])
            self.assertEqual(call('copy-delete', name=name), {'ok': True, 'data': {}})
            self.assertEqual(self.files(), [])
            self.service.config.unlink()
            self.assertEqual(call('copy-list', name='projects')['data']['trouble'], 'signed-out')


if __name__ == '__main__':
    unittest.main()
