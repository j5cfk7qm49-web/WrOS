"""Fake-Drive tests for the Library Drop inbox and media download seams in wros-backup."""
import hashlib
import importlib.machinery
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).parents[1] / 'scripts/wros-backup'
module = importlib.machinery.SourceFileLoader('wros_backup', str(SCRIPT)).load_module()


class FakeDriveRclone:
    """In-memory Drive tree that serves rclone lsjson and cat without needing /usr/bin/rclone."""

    def __init__(self):
        # folder -> list of dicts matching rclone lsjson rows
        self.folders = {}
        # (folder, name) -> bytes
        self.files = {}
        self.commands = []
        self.real_popen = subprocess.Popen
        self.on_cat = None

    def set_folder(self, folder, rows):
        self.folders[folder] = list(rows)

    def put_file(self, folder, name, payload, file_id='id-1', modified='2026-12-11T10:00:00Z',
                 is_dir=False, size=None, md5=None):
        md5_hex = hashlib.md5(payload).hexdigest() if md5 is None else md5
        row = {
            'Path': name,
            'Name': name,
            'IsDir': is_dir,
            'Size': len(payload) if size is None else size,
            'ModTime': modified,
            'ID': file_id,
            'Hashes': {'MD5': md5_hex} if not is_dir and md5_hex else {},
        }
        self.folders.setdefault(folder, []).append(row)
        if not is_dir:
            self.files[(folder, name)] = payload
        return row

    def popen(self, args, **kwargs):
        self.commands.append(list(args))
        subcommand = args[1]
        remote = args[-1]
        assert remote.startswith('wros-google:'), f'unexpected remote {remote}'
        sub = remote[len('wros-google:'):]
        if subcommand == 'lsjson':
            if sub not in self.folders:
                return self.real_popen(
                    [sys.executable, '-c', 'import sys; sys.stderr.write("directory not found\\n"); sys.exit(3)'],
                    **kwargs,
                )
            rows = list(self.folders[sub])
            if '--dirs-only' in args:
                rows = [r for r in rows if r.get('IsDir')]
            payload = json.dumps(rows)
            return self.real_popen([sys.executable, '-c', f'print({payload!r})'], **kwargs)
        if subcommand == 'cat':
            folder, name = sub.rsplit('/', 1) if '/' in sub else ('', sub)
            if self.on_cat is not None:
                custom = self.on_cat(folder, name, args, kwargs)
                if custom is not None:
                    return custom
            if (folder, name) not in self.files:
                return self.real_popen(
                    [sys.executable, '-c', 'import sys; sys.stderr.write("object not found\\n"); sys.exit(4)'],
                    **kwargs,
                )
            data = self.files[(folder, name)]
            backing = tempfile.NamedTemporaryFile(delete=False)
            backing.write(data)
            backing.close()
            return self.real_popen(
                [sys.executable, '-c',
                 'import os, sys; p = sys.argv[1]; '
                 'sys.stdout.buffer.write(open(p, "rb").read()); os.unlink(p)',
                 backing.name],
                **kwargs,
            )
        raise AssertionError(f'Unexpected write/mutating rclone command: {args}')


class DriveLibraryDropTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='wros-library-drop-')
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name)
        self.service = module.Service(self.base / 'state')
        module.write_private(
            self.service.google,
            b'[wros-google]\ntype = drive\ntoken = {"refresh_token":"fake"}\n',
            exclusive=True,
        )
        self.fake = FakeDriveRclone()
        self.fake.put_file('', 'WrOS', b'', file_id='dir-wros', is_dir=True)
        self.fake.put_file('WrOS', 'Library Drop', b'', file_id='dir-drop', is_dir=True)
        self.fake.set_folder('WrOS/Library Drop', [])

    def test_bounded_scan_direct_children_and_pagination(self):
        drop = 'WrOS/Library Drop'
        self.fake.put_file(drop, 'Paper.pdf', b'%PDF-1.7\nbody', file_id='pdf-1')
        self.fake.put_file(drop, 'Novel.epub', b'PK\x03\x04epub', file_id='epub-1')
        self.fake.put_file(drop, 'Lecture.mp3', b'ID3audio', file_id='aud-1')
        self.fake.put_file(drop, 'Ticket.acsm', b'drm', file_id='tkt-1')
        self.fake.put_file(drop, 'Notes.txt', b'plain text', file_id='txt-1')
        self.fake.put_file(drop, 'Empty.pdf', b'', file_id='empty-1')
        self.fake.put_file(drop, 'Huge.pdf', b'x', file_id='huge-1', size=module.PDF_MAX_BYTES + 1)
        self.fake.put_file(drop, 'Subfolder', b'', file_id='sub-1', is_dir=True)
        # Nested file inside Subfolder must never be scanned.
        self.fake.put_file(drop + '/Subfolder', 'Nested.pdf', b'%PDF-1.7\nnested', file_id='nested-1')
        self.fake.put_file(drop, '.hidden.pdf', b'%PDF-1.7\nhidden', file_id='hid-1')

        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            page1 = module.dispatch(self.service, {'operation': 'drive-library-drop', 'offset': 0, 'limit': 4})
            page2 = module.dispatch(self.service, {'operation': 'drive-library-drop', 'offset': 4, 'limit': 4})

        self.assertFalse(page1['missing_folder'])
        self.assertEqual(page1['total'], 8)
        self.assertTrue(page1['has_more'])
        self.assertEqual(len(page1['entries']), 4)
        self.assertFalse(page2['has_more'])
        self.assertEqual(len(page2['entries']), 4)

        by_name = {e['name']: e for e in page1['entries'] + page2['entries']}
        self.assertNotIn('.hidden.pdf', by_name)
        self.assertNotIn('Nested.pdf', by_name)
        self.assertEqual(by_name['Paper.pdf']['status'], 'ready')
        self.assertEqual(by_name['Paper.pdf']['kind'], 'pdf')
        self.assertEqual(by_name['Novel.epub']['status'], 'ready')
        self.assertEqual(by_name['Novel.epub']['kind'], 'epub')
        self.assertEqual(by_name['Lecture.mp3']['status'], 'ready')
        self.assertEqual(by_name['Lecture.mp3']['kind'], 'audio')
        self.assertEqual(by_name['Ticket.acsm']['status'], 'unsupported')
        self.assertIn('DRM download ticket', by_name['Ticket.acsm']['reason'])
        self.assertEqual(by_name['Notes.txt']['status'], 'unsupported')
        self.assertEqual(by_name['Empty.pdf']['status'], 'unreadable')
        self.assertEqual(by_name['Huge.pdf']['status'], 'oversized')
        self.assertEqual(by_name['Subfolder']['status'], 'unsupported')
        self.assertEqual(by_name['Subfolder']['kind'], 'folder')
        # Read-only: only lsjson commands ran, never recursive into Subfolder.
        self.assertTrue(all(cmd[1] == 'lsjson' for cmd in self.fake.commands))
        self.assertFalse(any('Subfolder' in cmd[-1] for cmd in self.fake.commands))

    def test_rc36_cr249_048(self):
        drop = 'WrOS/Library Drop'
        for n in range(51):
            self.fake.put_file(drop, f'{n:02}.pdf', b'pdf', file_id=str(n))
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            self.assertTrue(self.service.drive_library_drop()['has_more'])
            self.fake.folders[drop].pop(0)
            page = module.Service(self.service.state).drive_library_drop(offset=50)
        self.assertEqual(page['offset'], 0)
        self.assertEqual(page['entries'][-1]['name'], '50.pdf')

    def test_rc36_cr249_049(self):
        self.fake.put_file('WrOS/Library Drop', 'Book.pdf', b'pdf', md5='')
        target = self.service.state / '.wros-drive-drop-nohash' / 'Book.pdf'
        target.parent.mkdir(mode=0o700)
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            self.assertEqual(self.service.drive_library_drop()['entries'][0]['status'], 'unreadable')
            with self.assertRaisesRegex(ValueError, 'checksum'):
                self.service.drive_library_download('drive:WrOS/Library Drop/Book.pdf', str(target))
        self.assertFalse(target.exists())

    def test_rc36_cr249_026(self):
        row = self.fake.put_file('WrOS/Library Drop', 'Book.pdf', b'pdf')
        calls = []

        target = self.service.state / '.wros-drive-drop-auth' / 'Book.pdf'
        target.parent.mkdir(mode=0o700)

        def lookup(*_):
            if calls:
                self.service._record_google_failure('reauthorization-required')
            calls.append(True)
            return row

        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen), \
                mock.patch.object(self.service, '_find_unique_drive_file', side_effect=lookup):
            with self.assertRaisesRegex(ValueError, 'Reauthorize'):
                self.service.drive_library_download('drive:WrOS/Library Drop/Book.pdf', str(target))
        self.assertFalse(target.exists())

    def test_missing_library_drop_folder_reports_cleanly(self):
        self.fake.folders['WrOS'] = []
        del self.fake.folders['WrOS/Library Drop']
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            reply = self.service.drive_library_drop()
        self.assertTrue(reply['missing_folder'])
        self.assertEqual(reply['entries'], [])
        self.assertEqual(reply['total'], 0)

    def test_same_name_siblings_marked_ambiguous_while_unique_sibling_downloads(self):
        drop = 'WrOS/Library Drop'
        self.fake.put_file(drop, 'Twin.pdf', b'%PDF-1.7\none', file_id='twin-a')
        self.fake.put_file(drop, 'Twin.pdf', b'%PDF-1.7\ntwo', file_id='twin-b')
        good_bytes = b'%PDF-1.7\nunique-paper'
        self.fake.put_file(drop, 'Unique.pdf', good_bytes, file_id='uniq-1')

        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            listing = self.service.drive_library_drop()
            twins = [e for e in listing['entries'] if e['name'] == 'Twin.pdf']
            self.assertEqual(len(twins), 2)
            for twin in twins:
                self.assertEqual(twin['status'], 'ambiguous')
                self.assertIn('More than one Drive item', twin['reason'])

            # Downloading the ambiguous name is refused.
            with self.assertRaisesRegex(ValueError, 'More than one Drive item'):
                self.service.drive_library_download(
                    'drive:WrOS/Library Drop/Twin.pdf',
                    str(self.base / 'twin.pdf'),
                )
            self.assertFalse((self.base / 'twin.pdf').exists())

            # Downloading the unique sibling succeeds and preserves exact bytes.
            with self.assertRaisesRegex(ValueError, 'staging directory'):
                self.service.drive_library_download(
                    'drive:WrOS/Library Drop/Unique.pdf', str(self.base / 'Unique.pdf'))
            self.assertFalse((self.base / 'Unique.pdf').exists())
            dest = self.service.state / '.wros-drive-drop-test' / 'Unique.pdf'
            dest.parent.mkdir(mode=0o700)
            reply = self.service.drive_library_download(
                'drive:WrOS/Library Drop/Unique.pdf',
                str(dest),
                expected_id='uniq-1',
                expected_size=len(good_bytes),
                expected_modified='2026-12-11T10:00:00Z',
                expected_md5=hashlib.md5(good_bytes).hexdigest(),
            )
            self.assertEqual(reply['size'], len(good_bytes))
            self.assertEqual(reply['sha256'], hashlib.sha256(good_bytes).hexdigest())
            self.assertEqual(dest.read_bytes(), good_bytes)

    def test_changed_revision_before_or_during_download_refuses_and_leaves_nothing(self):
        drop = 'WrOS/Library Drop'
        v1 = b'%PDF-1.7\nversion-one'
        v2 = b'%PDF-1.7\nversion-two-updated'
        self.fake.put_file(drop, 'Draft.pdf', v2, file_id='id-v2', modified='2026-12-11T11:00:00Z')
        out_dir = self.service.state / '.wros-drive-drop-rev'
        out_dir.mkdir(mode=0o700)

        # 1. Pre-transfer pin mismatch (remote changed before download started).
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            with self.assertRaisesRegex(ValueError, 'changed since the list was loaded'):
                self.service.drive_library_download(
                    'drive:WrOS/Library Drop/Draft.pdf',
                    str(out_dir / 'Draft.pdf'),
                    expected_id='id-v1',
                    expected_size=len(v1),
                    expected_modified='2026-12-11T10:00:00Z',
                    expected_md5=hashlib.md5(v1).hexdigest(),
                )
        self.assertEqual(list(out_dir.iterdir()), [])

        # 2. Remote revision changes while cat is streaming (caught by post-transfer check).
        def mutate_during_cat(folder, name, args, kwargs):
            self.fake.folders[drop][0]['ModTime'] = '2026-12-11T12:00:00Z'
            return None  # continue returning v2 bytes

        self.fake.on_cat = mutate_during_cat
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            with self.assertRaisesRegex(ValueError, 'changed while it was being downloaded'):
                self.service.drive_library_download(
                    'drive:WrOS/Library Drop/Draft.pdf',
                    str(out_dir / 'Draft.pdf'),
                    expected_id='id-v2',
                    expected_size=len(v2),
                    expected_modified='2026-12-11T11:00:00Z',
                    expected_md5=hashlib.md5(v2).hexdigest(),
                )
        self.assertEqual(list(out_dir.iterdir()), [])

    def test_disconnection_cancellation_and_retry_leave_source_untouched(self):
        drop = 'WrOS/Library Drop'
        payload = b'%PDF-1.7\n' + (b'B' * (128 * 1024))
        self.fake.put_file(drop, 'Essay.pdf', payload, file_id='essay-1')
        # Unrelated Drive file in another folder.
        self.fake.put_file('WrOS', 'KeepMe.txt', b'untouched', file_id='keep-1')
        out_dir = self.service.state / '.wros-drive-drop-retry'
        out_dir.mkdir(mode=0o700)
        target = out_dir / 'Essay.pdf'

        # 1. Disconnection mid-stream (rclone exits with offline error).
        def disconnected_cat(folder, name, args, kwargs):
            return self.fake.real_popen(
                [sys.executable, '-c',
                 'import sys; sys.stdout.buffer.write(b"%PDF-1.7\\n"); sys.stdout.buffer.flush(); '
                 'sys.stderr.write("connection reset by peer\\n"); sys.exit(1)'],
                **kwargs,
            )

        self.fake.on_cat = disconnected_cat
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            with self.assertRaisesRegex(ValueError, 'Google Drive could not be reached'):
                self.service.drive_library_download('drive:WrOS/Library Drop/Essay.pdf', str(target))
        self.assertEqual(self.service.google_meta['state'], 'offline')
        self.assertEqual(list(out_dir.iterdir()), [])

        # 2. User cancels mid-download (after first chunk).
        self.fake.on_cat = None
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            with mock.patch.object(module, 'progress', side_effect=KeyboardInterrupt):
                with self.assertRaises(KeyboardInterrupt):
                    self.service.drive_library_download('drive:WrOS/Library Drop/Essay.pdf', str(target))
        self.assertEqual(list(out_dir.iterdir()), [])

        # 3. Retry succeeds cleanly; source bytes and unrelated file remain untouched.
        with mock.patch.object(module.subprocess, 'Popen', side_effect=self.fake.popen):
            reply = self.service.drive_library_download(
                'drive:WrOS/Library Drop/Essay.pdf',
                str(target),
                expected_id='essay-1',
                expected_size=len(payload),
            )
        self.assertEqual(reply['size'], len(payload))
        self.assertEqual(target.read_bytes(), payload)
        # CR249-050: reopening must see the successful retry.
        self.assertEqual(module.Service(self.service.state).google_meta['state'], 'connected')
        self.assertEqual(self.fake.files[(drop, 'Essay.pdf')], payload)
        self.assertEqual(self.fake.files[('WrOS', 'KeepMe.txt')], b'untouched')

    def test_unavailable_drive_unlinked_writes_nothing(self):
        self.service.google.unlink()
        with mock.patch.object(module.subprocess, 'Popen') as popen:
            with self.assertRaisesRegex(ValueError, 'Connect Google Drive first'):
                self.service.drive_library_drop()
            with self.assertRaisesRegex(ValueError, 'Connect Google Drive first'):
                self.service.drive_library_download(
                    'drive:WrOS/Library Drop/Essay.pdf', str(self.base / 'Essay.pdf')
                )
            popen.assert_not_called()


if __name__ == '__main__':
    unittest.main()
