"""The updater's trust, journal, probation and media code (nixos/scripts/wros_update_common.py).

It runs as root and decides which updates a laptop accepts. Real gpg and gpgv against throwaway
keys, and temporary folders; no host package or root path is touched.
"""
import contextlib
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import hashlib
import io
import json
import os
from pathlib import Path
import ssl
import stat
import subprocess
import sys
import tempfile
import types
import unittest
from unittest import mock
import urllib.error

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_update_support as support  # noqa: E402

update = support.load_common()
NOW = datetime(2026, 10, 31, 12, 0, 0, tzinfo=timezone.utc)
DIGEST = 'a' * 64
TX = 'b' * 32


class Folder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix='wros-update-common-')
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)

    def refuses(self, pattern):
        return self.assertRaisesRegex(ValueError, pattern)

    def write(self, name, data=b'', mode=0o600):
        path = self.root / name
        path.write_bytes(data)
        path.chmod(mode)
        return path


# ------------------------------------------------------------ signed metadata

def release(headers=None, *, origin='WrOS', suite='wros-updates', entries=f' {DIGEST} 12 Packages\n'):
    headers = support.fresh_headers(NOW) if headers is None else headers
    return f'Origin: {origin}\nSuite: {suite}\nCodename: trixie\n{headers}SHA256:\n{entries}'


class Signatures(Folder):
    @classmethod
    def setUpClass(cls):
        cls.gpg = support.shared_gpg()

    def setUp(self):
        super().setUp()
        self.archive = self.gpg.keys['archive']['primary']
        self.keyring = self.keys('image.gpg', 'archive')
        self.signers = self.pins(self.archive)

    def keys(self, name, *names):
        path = self.root / name
        self.gpg.export(names, path)
        path.chmod(0o644)
        return path

    def pins(self, *fingerprints, name='update-signers'):
        return self.write(name, ''.join(f'{f}  # test key\n' for f in ('# pinned', '', *fingerprints)).encode(), 0o644)

    def signed(self, signer='archive', *, detached=False, subkey=True, text=None):
        text = release() if text is None else text
        if detached:
            return {'Release': text.encode(), 'Release.gpg': self.gpg.sign_detached(text.encode(), signer, subkey)}
        return {'InRelease': self.gpg.sign_clear(text, signer, subkey).encode()}

    def verify(self, meta, **kwargs):
        kwargs.setdefault('keyring', self.keyring)
        kwargs.setdefault('signers', self.signers)
        return update.verify_signed_metadata(meta, **kwargs)

    def test_a_pinned_signature_is_accepted_and_returns_the_signed_text(self):
        for detached in (False, True):
            with self.subTest(detached=detached):
                signer, text = self.verify(self.signed(detached=detached))
                self.assertEqual((signer, text.rstrip('\n') + '\n'), (self.archive, release()))  # newer gpg adds a line end

    def test_a_signature_made_directly_by_a_primary_key_is_accepted(self):
        solo = self.gpg.keys['solo']['primary']
        keyring = self.keys('both.gpg', 'archive', 'solo')
        for detached in (False, True):
            with self.subTest(detached=detached):
                meta = self.signed('solo', detached=detached, subkey=False)
                self.assertEqual(self.verify(meta, keyring=keyring, signers=self.pins(solo, name='solo'))[0], solo)
                # The key is known, but it isn't one of the pinned ones.
                with self.refuses('not from a pinned WrOS signing key'):
                    self.verify(meta, keyring=keyring)

    def test_changed_text_and_unknown_keys_are_refused(self):
        changed = self.signed()
        changed['InRelease'] = changed['InRelease'].replace(DIGEST.encode(), b'c' * 64)
        moved = self.signed(detached=True)
        moved['Release'] += b' \n'
        for name, meta in {'changed text': changed, 'changed detached text': moved, 'unknown key': self.signed('other'),
                           'no signature': {'InRelease': b'-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nSuite: x\n'
                                            b'-----BEGIN PGP SIGNATURE-----\n-----END PGP SIGNATURE-----\n'}}.items():
            with self.subTest(name), self.refuses('GPG signature verification failed'):
                self.verify(meta)

    def test_the_reply_of_gpgv_must_say_that_the_signature_is_good(self):
        """Exit code 0 is not enough: the status lines name the key, and any bad mark refuses."""
        valid = f'[GNUPG:] VALIDSIG {"C" * 40} 2026-10-31 1 0 4 0 1 10 01 {self.archive}\n'
        good = '[GNUPG:] GOODSIG x\n'
        cases = {'no reply': ('', 'did not confirm'), 'no good signature': (valid, 'did not confirm'),
                 'no key named': (good, 'did not confirm'), 'a short line': ('gpgv: hello\n[GNUPG:]\n' + good, 'did not confirm'),
                 'a key line cut short': (good + f'[GNUPG:] VALIDSIG {self.archive}\n', 'did not confirm')}
        cases |= {status: (good + valid + f'[GNUPG:] {status} x\n', 'bad, expired or revoked')
                  for status in ('BADSIG', 'EXPSIG', 'EXPKEYSIG', 'REVKEYSIG', 'ERRSIG')}
        meta = self.signed()
        for name, (reply, reason) in cases.items():
            with self.subTest(name), mock.patch.object(
                    update.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0, reply, '')):
                with self.refuses(reason):
                    self.verify(meta)
        with mock.patch.object(update.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0, good + valid, '')):
            self.assertEqual(self.verify(meta)[0], self.archive)

    def test_what_is_checked_is_the_same_private_copy_that_is_read(self):
        run, seen = subprocess.run, []

        def watch(command, **kwargs):
            folder = Path(kwargs['cwd'])
            seen.append((stat.S_IMODE(folder.stat().st_mode), (folder / 'InRelease').read_bytes()))
            return run(command, **kwargs)

        meta = self.signed()
        with mock.patch.object(update.subprocess, 'run', watch):
            self.verify(meta)
        self.assertEqual(seen, [(0o700, meta['InRelease'])])

    def test_signed_text_must_have_the_plain_form(self):
        begin, sign = '-----BEGIN PGP SIGNED MESSAGE-----\n', '-----BEGIN PGP SIGNATURE-----\n'
        for text, reason in {'': 'cleartext header', 'Origin: WrOS\n': 'cleartext header',
                             begin + 'Hash: SHA256\n': 'header separator', begin + '\nOrigin: WrOS\n': 'missing PGP signature',
                             begin + '\n' + sign: 'missing PGP signature', begin + '\r\nx\n': 'LF line endings'}.items():
            with self.subTest(text), self.refuses(reason):
                update.extract_inrelease_payload(text.encode())
        # What was signed: dashes unescaped, blanks at the end of a line left out, nothing after the signature.
        self.assertEqual(update.extract_inrelease_payload((begin + '\n- -one \t\ntwo\n' + sign + 'three\n').encode()),
                         '-one\ntwo\n')
        meta = self.signed(detached=True)
        with self.refuses('LF line endings'):
            self.verify(meta | {'Release': meta['Release'].replace(b'\n', b'\r\n')})

    # ---------------------------------------------------------------- pins

    def test_pins_are_whole_fingerprints_with_comments_and_small_letters_allowed(self):
        path = self.write('pins', f'# one\n\n{self.archive.lower()} # small\n'.encode(), 0o644)
        self.assertEqual(update.load_pinned_signers(path), {self.archive})
        for data, reason in ((b'', 'empty'), (b'# only a comment\n', 'empty'), (b'ABCD\n', 'not a 40-hex'),
                             (self.archive.encode() + b'AA\n', 'not a 40-hex')):
            with self.subTest(data), self.refuses(reason):
                update.load_pinned_signers(self.write('pins', data, 0o644))

    def test_trust_files_must_be_real_private_files(self):
        def link():
            path = self.root / 'link'
            path.symlink_to(self.signers)
            return path

        for name, (make, reason) in {
                'missing': (lambda: self.root / 'none', 'missing'), 'link': (link, 'non-symlink'),
                'folder': (lambda: self.root, 'non-symlink'),
                'writable by all': (lambda: self.write('open', b'x', 0o666), 'group/other writable'),
                'writable by the group': (lambda: self.write('group', b'x', 0o620), 'group/other writable'),
                'too large': (lambda: self.write('large', b'#' * 65537, 0o644), 'oversized pinned')}.items():
            with self.subTest(name), self.refuses(reason):
                update.load_pinned_signers(make())
        with mock.patch.object(update, 'TRUSTED_UID', os.geteuid() + 1), self.refuses('root-owned'):
            update.load_pinned_signers(self.signers)
        with self.refuses('verification keyring'):
            self.verify(self.signed(), keyring=self.root / 'none')

    # -------------------------------------------------------------- keyrings

    def test_a_second_keyring_adds_a_signing_subkey_but_never_another_primary(self):
        meta = self.signed()  # by the archive key's subkey
        image = self.write('primary-only.gpg', self.gpg.keys['archive']['primary_only'], 0o644)
        package = self.keys('package.gpg', 'archive')
        with self.refuses('GPG signature verification failed'):
            self.verify(meta, keyring=image, package_keyring=self.root / 'absent.gpg')
        # The system's own second keyring is only for the system's own first one.
        with mock.patch.object(update, 'PACKAGE_KEYRING', package), self.refuses('GPG signature verification failed'):
            self.verify(meta, keyring=image)
        self.assertEqual(self.verify(meta, keyring=image, package_keyring=package)[0], self.archive)
        # A second primary: the keyring is set aside and lends no trust, but what the first can check still works.
        both = self.keys('both.gpg', 'archive', 'other')
        for keyring, accepted in ((image, False), (package, True)):
            said = io.StringIO()
            with self.subTest(keyring=keyring.name), contextlib.redirect_stderr(said):
                if accepted:
                    self.verify(meta, keyring=keyring, package_keyring=both)
                else:
                    with self.refuses('GPG signature verification failed'):
                        self.verify(meta, keyring=keyring, package_keyring=both)
            self.assertIn('primary key the signer pin does not name', said.getvalue())

    def test_a_kept_keyring_is_used_only_while_an_older_version_is_installed(self):
        primary_only = self.gpg.keys['archive']['primary_only']
        image = self.write('image-only.gpg', primary_only, 0o644)
        package = self.write('package-only.gpg', primary_only, 0o644)
        kept = self.write(update.RETAINED_KEYRING, b'0.1.0~rc10\n' + self.keys('full.gpg', 'archive').read_bytes(), 0o644)
        self.enterContext(mock.patch.multiple(update, DEFAULT_KEYRING=image, PACKAGE_KEYRING=package,
                                              DEFAULT_STATE_DIR=self.root))
        installed = self.enterContext(mock.patch.object(update, 'load_installed_dpkg_database'))
        self.enterContext(mock.patch.object(update, 'compare_dpkg_versions', lambda left, op, right: (left, op, right)
                                            == ('0.1.0~rc9', 'lt', '0.1.0~rc10')))
        meta = self.signed()
        installed.return_value = {'wros': {'version': '0.1.0~rc9'}}
        self.assertEqual(self.verify(meta, keyring=image)[0], self.archive)
        for database in ({'wros': {'version': '0.1.0~rc11'}}, {}):
            installed.return_value = database
            with self.subTest(database), self.refuses('GPG signature verification failed'):
                self.verify(meta, keyring=image)
        # A kept keyring without a proper version line is ignored, and says so.
        installed.return_value = {'wros': {'version': '0.1.0~rc9'}}
        for data in (b'no line end', b'not a version\nx'):
            kept.write_bytes(data)
            said = io.StringIO()
            with self.subTest(data), contextlib.redirect_stderr(said), self.refuses('GPG signature'):
                self.verify(meta, keyring=image)
            self.assertIn('invalid retained update keyring version', said.getvalue())

    def test_the_primary_keys_of_a_keyring_are_read_without_gpg(self):
        names = ('archive', 'other', 'solo')
        self.assertEqual(update.keyring_primary_fingerprints(self.keys('three.gpg', *names).read_bytes()),
                         [self.gpg.keys[name]['primary'] for name in names])
        self.assertEqual(update.keyring_primary_fingerprints(b''), [])
        with self.refuses('does not name'):
            update.pinned_keyring(b'', {self.archive})
        secret = self.gpg.run('--export-secret-keys', '--passphrase', '', '--pinentry-mode', 'loopback', self.archive,
                              stdout=subprocess.PIPE).stdout
        with self.refuses('secret key material'):
            update.keyring_primary_fingerprints(secret)

    def test_every_way_to_write_a_packet_length_is_read_or_refused(self):
        body = b'\x04' + bytes(300)
        primary = hashlib.sha1(b'\x99' + len(body).to_bytes(2, 'big') + body).hexdigest().upper()
        short = b'\x04abc'
        length = len(body) - 192
        for name, data in {
                'old, two bytes': b'\x99' + len(body).to_bytes(2, 'big') + body,
                'old, four bytes': b'\x9a' + len(body).to_bytes(4, 'big') + body,
                'new, two bytes': bytes((0xC6, (length >> 8) + 192, length & 0xFF)) + body,
                'new, five bytes': b'\xc6\xff' + len(body).to_bytes(4, 'big') + body}.items():
            with self.subTest(name):
                self.assertEqual(update.keyring_primary_fingerprints(data), [primary])
        for data in (b'\x98\x04' + short, b'\xc6\x04' + short):
            self.assertEqual(len(update.keyring_primary_fingerprints(data)), 1)
        for data, reason in ((b'text', 'not a binary'), (b'\xc6', 'truncated'), (b'\xc6\xc1', 'truncated'),
                             (b'\xc6\xff\0', 'truncated'), (b'\xc6\xe1x', 'partial-length'), (b'\x9b', 'indeterminate'),
                             (b'\x99\0', 'truncated'), (b'\xc6\x05' + short, 'truncated'),
                             (b'\xc6\x04\x03abc', 'non-v4'), (b'\xc5\x04' + short, 'secret'), (b'\xc7\x04' + short, 'secret')):
            with self.subTest(data), self.refuses(reason):
                update.keyring_primary_fingerprints(data)


class Release(Folder):
    """What the signed text must say before anything it lists is used."""

    def test_a_current_release_is_read(self):
        parsed = update.parse_release(release(), now=NOW)
        self.assertEqual((parsed['origin'], parsed['suite'], parsed['entries']),
                         ('WrOS', 'wros-updates', {'Packages': (DIGEST, 12)}))
        self.assertEqual((parsed['date'], parsed['valid_until']),
                         (NOW - timedelta(hours=1), NOW - timedelta(hours=1) + timedelta(days=7)))
        # Lines and blocks that aren't needed are passed over.
        extra = release(support.fresh_headers(NOW) + '\nMD5Sum:\n x 1 y\n')
        self.assertEqual(update.parse_release(extra, now=NOW)['entries'], parsed['entries'])
        self.assertEqual(update.parse_release(release(suite='other'), now=NOW, suites=('other',))['suite'], 'other')

    def test_a_release_is_only_accepted_while_it_is_current(self):
        def dates(date, until):
            return f'Date: {support.rfc2822(date)}\nValid-Until: {support.rfc2822(until)}\n'
        day = timedelta(days=1)
        skew = update.CLOCK_SKEW
        cases = {'in the future': (NOW + skew + timedelta(seconds=1), NOW + day, 'in the future'),
                 'over': (NOW - 2 * day, NOW, 'expired'),
                 'ends before it starts': (NOW + skew, NOW + skew, 'not after Date'),
                 'too long': (NOW - day, NOW + 29 * day + timedelta(seconds=1), 'more than 30 days')}
        for name, (date, until, reason) in cases.items():
            with self.subTest(name), self.refuses(reason):
                update.parse_release(release(dates(date, until)), now=NOW)
        for date, until in ((NOW + skew, NOW + day), (NOW - day, NOW + 29 * day), (NOW - day, NOW + timedelta(seconds=1))):
            update.parse_release(release(dates(date, until)), now=NOW)

    def test_a_release_that_says_something_else_is_refused(self):
        headers = support.fresh_headers(NOW)
        date, until = headers.splitlines(keepends=True)
        entry = f' {DIGEST} 12 Packages\n'
        for name, (text, reason) in {
                'another origin': (release(origin='Debian'), 'Origin'), 'another suite': (release(suite='x'), 'Suite'),
                'no end date': (release(date), 'both Date'), 'no date': (release(until), 'both Date'),
                'two dates': (release(headers + date), 'duplicate Date'), 'no list': (release(entries=''), 'no SHA256'),
                'two lists': (release(entries=entry + 'SHA256:\n' + entry), 'duplicate SHA256 block'),
                'two entries for a file': (release(entries=entry * 2), 'duplicate SHA256 entry'),
                'a short entry': (release(entries=f' {DIGEST} Packages\n'), 'malformed SHA256'),
                'a bad digest': (release(entries=' abc 12 Packages\n'), 'invalid SHA256'),
                'a bad size': (release(entries=f' {DIGEST} -1 Packages\n'), 'invalid SHA256'),
                'an absolute path': (release(entries=f' {DIGEST} 1 /etc/passwd\n'), 'unsafe path'),
                'a path that leaves': (release(entries=f' {DIGEST} 1 a/../../b\n'), 'unsafe path'),
                'a line without a colon': (release(headers + 'hello\n'), 'malformed line'),
                'an unreadable date': (release('Date: yesterday\n' + until), 'invalid Date')}.items():
            with self.subTest(name), self.refuses(reason):
                update.parse_release(text, now=NOW)

    def test_times_without_a_zone_are_utc(self):
        self.assertEqual(update.parse_release_time('Sat, 31 Oct 2026 12:00:00 -0000', 'Date'), NOW)
        self.assertEqual(update.parse_release_time('Sat, 31 Oct 2026 13:00:00 +0100', 'Date'), NOW)
        with mock.patch.object(update, 'parsedate_to_datetime', return_value=None), self.refuses('invalid Date'):
            update.parse_release_time('', 'Date')
        self.assertEqual(update.parse_iso('2026-10-31T12:00:00', 'x'), NOW)
        self.assertEqual(update.parse_iso('2026-10-31T13:00:00+01:00', 'x'), NOW)
        for value in (None, 'yesterday'):
            with self.subTest(value), self.refuses('invalid staging timestamp'):
                update.parse_iso(value, 'staging')

    def test_a_review_is_bound_to_the_signed_text_and_the_list(self):
        def digest(data):
            return hashlib.sha256(data).hexdigest()
        self.assertEqual(update.review_id_of({'InRelease': b'a'}, b'b'), digest(b'a\0b'))
        self.assertEqual(update.review_id_of({'Release': b'a', 'Release.gpg': b's'}, b'b'), digest(b'a\0s\0b'))


# ----------------------------------------------------------- files and paths

class Files(Folder):
    def test_only_real_files_of_the_expected_size_are_read(self):
        path = self.write('file', b'12345')
        self.assertEqual(update.read_regular_bytes(path, 5), b'12345')
        self.assertEqual(update.sha256_file(path), (hashlib.sha256(b'12345').hexdigest(), 5))
        with self.refuses('oversized'):
            update.read_regular_bytes(path, 4)
        with mock.patch.object(update, 'ARCHIVE_LIMIT', 4), self.refuses('exceeds 1 GiB'):
            update.sha256_file(path)
        link, pipe = self.root / 'link', self.root / 'pipe'
        link.symlink_to(path)
        os.mkfifo(pipe)  # opening one must not wait for a writer
        for read in (update.read_regular_bytes, update.sha256_file):
            for name, reason in ((link, 'symlinked'), (self.root / 'none', 'missing'), (pipe, 'not a regular file')):
                with self.subTest(read=read.__name__, name=name.name), self.refuses(reason):
                    read(name)

    def test_a_write_replaces_the_whole_file_or_nothing(self):
        path = self.root / 'new/state.json'
        update.json_write(path, {'b': 1, 'a': 2}, mode=0o640)
        self.assertEqual(path.read_text(), '{\n  "a": 2,\n  "b": 1\n}\n')
        self.assertEqual([stat.S_IMODE(p.stat().st_mode) for p in (path, path.parent)], [0o640, 0o700])
        with mock.patch.object(update.os, 'replace', side_effect=OSError('power lost')), self.assertRaises(OSError):
            update.atomic_write(path, b'other')
        self.assertEqual(json.loads(path.read_text()), {'a': 2, 'b': 1})
        self.assertEqual(list(path.parent.iterdir()), [path])

    def test_staged_entries_must_be_private_and_of_the_right_type(self):
        path = self.write('entry')
        update.require_private_entry(path, 'file')
        update.require_private_entry(self.root, 'dir')
        link = self.root / 'link'
        link.symlink_to(path)
        for name, kind, reason in ((self.root / 'none', 'file', 'missing'), (path, 'dir', 'wrong type'),
                                   (self.root, 'file', 'wrong type'), (link, 'file', 'wrong type'),
                                   (self.write('open', mode=0o602), 'file', 'not root-owned')):
            with self.subTest(name=name.name, kind=kind), self.refuses(reason):
                update.require_private_entry(name, kind)
        with mock.patch.object(update, 'TRUSTED_UID', os.geteuid() + 1), self.refuses('not root-owned'):
            update.require_private_entry(path, 'file')

    def test_programs_get_a_clean_environment(self):
        with mock.patch.dict(os.environ, {'LD_PRELOAD': '/x', 'GNUPGHOME': '/x'}):
            self.assertEqual(update.safe_env(), {'PATH': update.SAFE_PATH, 'LC_ALL': 'C'})
            self.assertEqual(update.safe_env({'A': 'b'}), {'PATH': update.SAFE_PATH, 'LC_ALL': 'C', 'A': 'b'})
            with mock.patch.object(update.subprocess, 'run') as run:
                update.default_runner(['x'])
        self.assertEqual(run.call_args.kwargs['env'],
                         {'PATH': update.SAFE_PATH, 'LC_ALL': 'C', 'DEBIAN_FRONTEND': 'noninteractive'})
        self.assertEqual(run.call_args.kwargs['stdin'], subprocess.DEVNULL)

    def test_a_bundle_path_from_the_writer_is_checked_piece_by_piece(self):
        for path in ('/run/media/alan/WROS UPDATE/bundle', '/media/x', '/var/cache/wros-update/online/abc'):
            self.assertEqual(update.check_bundle_path(path), path)
        self.assertEqual(update.check_bundle_path('/tmp/x', prefixes=None), '/tmp/x')
        for path, reason in ((None, 'absolute'), ('/', 'absolute'), ('media/x', 'absolute'), ('/media/' + 'x' * 1024, 'absolute'),
                             ('/media/../etc', 'unsupported'), ('/media//x', 'unsupported'), ('/media/x/', 'unsupported'),
                             ('/media/x\ny', 'unsupported'), ('/media/ x', 'unsupported'), ('/media/$x', 'unsupported'),
                             ('/home/writer/bundle', 'outside'), ('/mediax/y', 'outside')):
            with self.subTest(path), self.refuses(reason):
                update.check_bundle_path(path)


class Bundles(Folder):
    """A folder on a stick: held open, and never left through a link."""

    def setUp(self):
        super().setUp()
        self.bundle = self.root / 'bundle'
        (self.bundle / 'pool').mkdir(parents=True)
        (self.bundle / 'pool/a.deb').write_bytes(b'12345')

    def open(self, path=None, **kwargs):
        bundle = update.BundleDir(path or self.bundle, **kwargs)
        self.addCleanup(bundle.close)
        return bundle

    def test_the_folder_must_be_a_real_one(self):
        link = self.root / 'link'
        link.symlink_to(self.bundle)
        for strict in (False, True):
            for path in ('bundle', str(self.bundle / '../bundle'), link, self.root / 'none', self.bundle / 'pool/a.deb'):
                with self.subTest(path=path, strict=strict), self.refuses('existing non-symlink directory'):
                    self.open(path, strict=strict)
        # A link further up is only refused by the strict form, which staging uses.
        self.open(link / 'pool')
        with self.refuses('existing non-symlink directory'):
            self.open(link / 'pool', strict=True)

    def test_files_are_read_through_the_open_folder_only(self):
        with self.open(strict=True) as bundle:
            self.assertTrue(bundle.exists('pool'))
            self.assertFalse(bundle.exists('none'))
            self.assertEqual(bundle.read('pool/a.deb', 5), b'12345')
            self.assertEqual(bundle.hash('pool/a.deb'), (hashlib.sha256(b'12345').hexdigest(), 5))
            with self.refuses('oversized'):
                bundle.read('pool/a.deb', 4)
            with mock.patch.object(update, 'ARCHIVE_LIMIT', 4), self.refuses('exceeds 1 GiB'):
                bundle.hash('pool/a.deb')
            for rel in ('../x', '/x', 'pool//a.deb', './x', ''):
                with self.subTest(rel), self.refuses('unsafe path'):
                    bundle.read(rel, 5)
            (self.bundle / 'file-link').symlink_to('pool/a.deb')
            (self.bundle / 'folder-link').symlink_to('pool')
            os.mkfifo(self.bundle / 'pipe')
            for rel, reason in (('file-link', 'missing or symlinked'), ('none', 'missing or symlinked'),
                                ('folder-link/a.deb', 'symlinked directory'), ('pipe', 'not a regular file'),
                                ('pool', 'not a regular file')):
                with self.subTest(rel), self.refuses(reason):
                    bundle.read(rel, 5)
            # Swapping the folder for another one changes nothing for a bundle that is open.
            self.bundle.rename(self.root / 'moved')
            self.bundle.mkdir()
            self.assertEqual(bundle.read('pool/a.deb', 5), b'12345')

    def test_a_copy_is_private_new_and_not_larger_than_signed(self):
        bundle = self.open()
        target = self.root / 'copy'
        self.assertEqual(bundle.copy('pool/a.deb', target, limit=5), (hashlib.sha256(b'12345').hexdigest(), 5))
        self.assertEqual((target.read_bytes(), stat.S_IMODE(target.stat().st_mode)), (b'12345', 0o600))
        with self.assertRaises(FileExistsError):
            bundle.copy('pool/a.deb', target)
        with self.refuses('exceeds signed size'):
            bundle.copy('pool/a.deb', self.root / 'second', limit=4)
        with mock.patch.object(update, 'ARCHIVE_LIMIT', 4), self.refuses('exceeds 1 GiB limit'):
            bundle.copy('pool/a.deb', self.root / 'third', limit=4)

    def test_every_archive_in_the_folder_is_found(self):
        (self.bundle / 'x/y').mkdir(parents=True)
        (self.bundle / 'x/y/b.deb').symlink_to('/nowhere')
        (self.bundle / 'x/c.deb').mkdir()
        (self.bundle / 'x/notes.txt').touch()
        self.assertEqual(sorted(self.open().list_archives()), ['pool/a.deb', 'x/c.deb', 'x/y/b.deb'])

    def test_a_folder_that_cannot_be_looked_into_is_refused(self):
        def without(name, error):
            real = os.open

            def opened(path, *args, **kwargs):
                if path == name:
                    raise error
                return real(path, *args, **kwargs)
            return mock.patch.object(update.os, 'open', opened)
        bundle = self.open()
        with without('pool', PermissionError()), self.refuses('unreadable directory in update bundle: pool'):
            bundle.list_archives()
        with without('pool', NotADirectoryError()), self.refuses('symlinked directory in update bundle: pool'):
            bundle.list_archives()
        # An ext4 stick's root-only lost+found is passed over, but only at the top.
        (self.bundle / 'lost+found').mkdir()
        with without('lost+found', PermissionError()):
            self.assertEqual(bundle.list_archives(), ['pool/a.deb'])
        (self.bundle / 'pool/lost+found').mkdir()
        with without('lost+found', PermissionError()), self.refuses('unreadable directory in update bundle: pool/lost'):
            bundle.list_archives()

    def test_a_folder_with_too_much_in_it_is_refused(self):
        (self.bundle / '/'.join('abcdefghi')).mkdir(parents=True)
        self.assertEqual(self.open().list_archives(), ['pool/a.deb'])
        (self.bundle / '/'.join('abcdefghi') / 'j').touch()
        with self.refuses('too many entries'):
            self.open().list_archives()


# ------------------------------------------------------- journal and status

class State(Folder):
    def setUp(self):
        super().setUp()
        self.store = update.Store(self.root / 'state')
        self.trigger = self.root / 'system-update'

    def append(self, state, tx=TX, **fields):
        return self.store.append(state, tx, NOW, **fields)

    def states(self):
        return [r['state'] for r in self.store.records()]

    def tree(self, name, version, tx=TX, **extra):
        path = self.store.dir / name
        path.mkdir(parents=True, mode=0o700)
        (path / 'manifest.json').write_text(json.dumps(
            {'transaction_id': tx, 'packages': [{'name': 'wros', 'version': version}]} | extra))
        (path / 'manifest.json').chmod(0o600)
        return path

    def staged(self, version='0.1.0~rc37'):
        self.tree('staged', version)
        self.trigger.symlink_to(self.store.staged)
        self.append('staged', packages=[f'wros {version}'])

    def version(self, name):
        path = self.store.dir / name / 'manifest.json'
        return json.loads(path.read_text())['packages'][0]['version'] if path.exists() else None

    def published(self):
        self.store.publish(self.trigger)
        return update.read_public_status(self.store.dir)


class Journal(State):
    def test_records_are_numbered_private_and_flushed_before_returning(self):
        with mock.patch.object(update.os, 'fsync', wraps=os.fsync) as flushed:
            self.append('staged', packages=['wros 1'])
        self.assertEqual(flushed.call_count, 2)  # the file, then its folder
        self.append('applying')
        self.assertEqual([(r['seq'], r['state'], r['transaction_id'], r['recorded_at_utc']) for r in self.store.records()],
                         [(1, 'staged', TX, NOW.isoformat()), (2, 'applying', TX, NOW.isoformat())])
        self.assertEqual([stat.S_IMODE(p.stat().st_mode) for p in (self.store.journal_path, self.store.dir, self.store.public_dir)],
                         [0o600, 0o711, 0o755])

    def test_a_line_cut_short_by_a_crash_is_ignored_and_the_next_one_is_whole(self):
        self.append('staged')
        with self.store.journal_path.open('ab') as journal:
            journal.write(b'{"seq": 2, "state": "appl')
        self.assertEqual(self.states(), ['staged'])
        self.assertEqual(self.append('cancelled')['seq'], 2)
        self.assertEqual(self.states(), ['staged', 'cancelled'])

    def test_lines_that_are_not_records_are_ignored(self):
        self.append('staged')
        with self.store.journal_path.open('a') as journal:
            for line in ('[]', '{"seq": 2, "state": "done", "transaction_id": "x"}', '{"seq": "2", "state": "failed", '
                         '"transaction_id": "x"}', '{"seq": 2, "state": "failed"}', '\udcff'.encode('utf-8', 'surrogateescape')
                         .decode('latin-1')):
                journal.write(line + '\n')
        self.assertEqual(self.states(), ['staged'])

    def test_a_long_journal_keeps_the_newest_and_the_failure_nobody_has_seen_to(self):
        self.append('applying', 'c' * 32)
        self.append('failed', 'c' * 32, error='x')
        for index in range(update.JOURNAL_COMPACT_AT - 2):
            self.append('cancelled', f'{index:032}')
        self.assertEqual(len(self.store.records()), update.JOURNAL_COMPACT_AT)
        self.assertEqual(self.append('staged')['seq'], update.JOURNAL_COMPACT_AT + 1)
        records = self.store.records()
        self.assertEqual(len(records), 2 + update.JOURNAL_KEEP + 1)
        self.assertEqual([r['seq'] for r in records[:3]], [1, 2, update.JOURNAL_COMPACT_AT - update.JOURNAL_KEEP + 1])
        self.assertEqual(update.unresolved_failure(records)['transaction_id'], 'c' * 32)

    def test_a_long_journal_without_a_failure_keeps_only_the_newest(self):
        records = [{'seq': n, 'state': 'completed', 'transaction_id': str(n)} for n in range(100)]
        self.store.prepare()
        self.assertEqual(self.store.compact(records), records[-update.JOURNAL_KEEP:])

    def test_only_one_operation_runs_at_a_time(self):
        with self.store.exclusive():
            with self.assertRaisesRegex(update.StateBusy, 'in progress'), update.Store(self.store.dir).exclusive():
                self.fail('two owners')
        with self.store.exclusive():
            pass

    def test_a_linked_state_folder_is_refused(self):
        (self.root / 'elsewhere').mkdir()
        self.store.dir.symlink_to('elsewhere')
        with self.refuses('unsafe symlinked'):
            self.append('staged')

    def test_the_date_of_the_last_update_is_kept_and_a_damaged_one_stops_updates(self):
        self.assertIsNone(self.store.last_applied())
        self.store.record_applied(NOW, TX, DIGEST)
        self.assertEqual(self.store.last_applied(), NOW)
        for text in ('', '{}', '[]', '{"date": 1}', '{"date": "x"}'):
            self.store.replay_path.write_text(text)
            with self.subTest(text), self.refuses('refusing to continue'):
                self.store.last_applied()


class Status(State):
    def test_the_public_status_follows_the_journal(self):
        self.assertEqual(self.published()['update_state'], 'idle')
        self.staged()
        status = self.published()
        self.assertEqual((status['update_state'], status['packages']), ('staged', ['wros 0.1.0~rc37']))
        self.assertEqual(stat.S_IMODE(self.store.status_path.stat().st_mode), 0o644)
        # Staged only counts while the restart would really find it.
        self.trigger.unlink()
        status = self.published()
        self.assertEqual((status['update_state'], status['last_state'], status['transaction_id']), ('idle', 'staged', None))
        self.append('failed', error='it\nbroke')
        status = self.published()
        self.assertEqual((status['update_state'], status['error']), ('failed', 'it broke'))
        self.append('cancelled')
        self.assertEqual(self.published()['update_state'], 'idle')

    def test_a_failure_is_not_hidden_by_a_later_update(self):
        self.append('failed', 'c' * 32, error='old')
        self.staged()
        status = self.published()
        self.assertEqual(status['update_state'], 'staged')
        self.assertEqual((status['unresolved_failure']['state'], status['unresolved_failure']['error']), ('failed', 'old'))
        self.append('recovered', 'c' * 32)
        self.assertIsNone(self.published()['unresolved_failure'])

    def test_going_back_and_the_version_kept_are_named(self):
        self.tree('previous', '0.1.0~rc36')
        self.store.record_applied(NOW, TX, DIGEST)
        self.append('completed', rollback=True, automatic=True)
        status = self.published()
        self.assertEqual((status['previous_version'], status['went_back'], status['went_back_automatically'],
                          status['last_applied_date'], status['probation']), ('0.1.0~rc36', True, True, NOW.isoformat(), False))
        self.append('completed')
        self.assertFalse(self.published()['went_back'])

    def test_the_version_kept_is_wros_even_among_other_packages(self):
        foot = {'name': 'foot', 'version': '1.21.0-2'}
        tree = self.tree('previous', '0.1.0~rc11', packages=[foot, {'name': 'wros', 'version': '0.1.0~rc11'}])
        self.assertEqual(update.kept_version(tree), '0.1.0~rc11')
        (tree / 'manifest.json').write_text(json.dumps({'packages': [foot]}))
        self.assertEqual(update.kept_version(tree), 'foot 1.21.0-2')
        for text in ('{}', 'x', '{"packages": [{"name": "foot"}]}'):
            (tree / 'manifest.json').write_text(text)
            with self.subTest(text):
                self.assertIsNone(update.kept_version(tree))
        self.assertIsNone(update.kept_version(self.root / 'none'))

    def test_a_status_that_cannot_be_written_or_read_stops_nothing(self):
        self.staged()
        with mock.patch.object(update, 'atomic_write', side_effect=OSError('full')):
            self.store.publish(self.trigger)
        self.assertIsNone(update.read_public_status(self.store.dir))
        for text in ('x', '[]', '{"update_state": "done"}'):
            self.store.status_path.write_text(text)
            with self.subTest(text):
                self.assertIsNone(update.read_public_status(self.store.dir))


class Cancel(State):
    def cancel(self):
        return update.cancel_staged(state_dir=self.store.dir, trigger_path=self.trigger, now=NOW)

    def test_an_update_waiting_for_the_restart_can_be_cancelled(self):
        self.staged()
        self.assertEqual(self.cancel()['status'], 'cancelled')
        self.assertFalse(os.path.lexists(self.trigger))
        self.assertFalse(self.store.staged.exists())
        self.assertEqual(self.states(), ['staged', 'cancelled'])
        self.assertEqual(update.read_public_status(self.store.dir)['update_state'], 'idle')
        self.assertEqual(self.cancel()['status'], 'none')

    def test_another_updaters_mark_is_never_touched(self):
        self.trigger.symlink_to('/elsewhere')
        self.assertEqual(self.cancel()['status'], 'none')
        self.assertEqual(os.readlink(self.trigger), '/elsewhere')

    def test_an_update_that_has_started_cannot_be_cancelled(self):
        self.staged()
        self.append('applying')
        result = self.cancel()
        self.assertEqual(result['status'], 'none')
        self.assertIn('cannot be cancelled', result['message'])
        self.assertTrue(self.store.staged.is_dir())
        self.assertTrue(self.trigger.is_symlink())

    def test_a_failed_update_keeps_its_files_for_repair(self):
        self.staged()
        self.trigger.unlink()
        self.append('failed')
        self.assertEqual(self.cancel()['status'], 'none')
        self.assertTrue(self.store.staged.is_dir())

    def test_what_a_crash_left_behind_is_cleared(self):
        self.staged()
        self.trigger.unlink()
        self.assertEqual(self.cancel()['message'], 'Cleared an incomplete staged update.')
        self.assertEqual(self.states(), ['staged', 'cancelled'])
        self.assertFalse(self.store.staged.exists())
        elsewhere = self.root / 'elsewhere'
        elsewhere.mkdir()
        (elsewhere / 'keep').touch()
        (self.store.dir / 'staged.x.partial/packages').mkdir(parents=True)
        (self.store.dir / 'staged.y.partial').symlink_to(elsewhere)
        (self.store.dir / 'previous.discard').write_text('a file')
        self.assertEqual(self.cancel()['status'], 'cancelled')
        self.assertEqual([p.name for p in self.store.dir.iterdir() if p.name.endswith(('.partial', '.discard'))], [])
        self.assertTrue((elsewhere / 'keep').exists())

    def test_a_link_in_place_of_the_staged_folder_is_removed_and_not_followed(self):
        elsewhere = self.root / 'elsewhere'
        elsewhere.mkdir()
        self.store.prepare()
        self.store.staged.symlink_to(elsewhere)
        self.assertEqual(self.cancel()['status'], 'cancelled')
        self.assertTrue(elsewhere.is_dir())
        self.assertFalse(os.path.lexists(self.store.staged))

    def test_nothing_is_cancelled_while_another_operation_runs(self):
        self.staged()
        with self.store.exclusive():
            result = self.cancel()
        self.assertEqual(result['status'], 'none')
        self.assertIn('nothing was cancelled', result['message'])
        self.assertTrue(self.trigger.is_symlink())

    def test_the_mark_for_the_restart_is_ours_only_when_it_names_the_staged_folder(self):
        self.assertFalse(update.owned_trigger(self.trigger, self.store.staged))
        self.trigger.write_text('')
        self.assertFalse(update.owned_trigger(self.trigger, self.store.staged))
        update.unlink_trigger(self.trigger)
        self.trigger.symlink_to(self.store.staged)
        self.assertTrue(update.owned_trigger(self.trigger, self.store.staged))
        update.unlink_trigger(self.trigger)
        update.unlink_trigger(self.trigger)  # already gone
        self.trigger.mkdir()  # never made by an updater
        update.unlink_trigger(self.trigger)
        self.assertTrue(self.trigger.is_dir())


class Kept(State):
    """The installed version and the one before it, through crashes at every rename."""

    def versions(self):
        return self.version('staged'), self.version('installed'), self.version('previous')

    def test_each_update_moves_the_kept_versions_along(self):
        for expected in ((None, '1', None), (None, '2', '1'), (None, '3', '2')):
            self.tree('staged', expected[1])
            update.keep_installed(self.store)
            self.assertEqual(self.versions(), expected)
        self.assertEqual(sorted(p.name for p in self.store.dir.iterdir()), ['installed', 'previous'])

    def test_a_file_in_place_of_the_installed_folder_is_replaced(self):
        self.tree('staged', '2')
        self.store.installed.symlink_to('/nowhere')
        (self.store.dir / 'previous.discard').mkdir()
        update.keep_installed(self.store)
        self.assertEqual(self.versions(), (None, '2', None))
        self.assertFalse((self.store.dir / 'previous.discard').exists())

    def test_going_back_leaves_nothing_to_go_back_to(self):
        self.tree('installed', '2')
        self.tree('previous', '1')
        self.tree('staged', '1')
        (self.store.dir / 'installed.discard').mkdir()
        update.keep_gone_back(self.store)
        self.assertEqual(self.versions(), (None, '1', None))
        self.assertEqual([p.name for p in self.store.dir.iterdir()], ['installed'])

    def test_a_crash_at_any_rename_is_finished_at_the_next_start(self):
        real = os.rename
        for keep, count, expected in ((update.keep_installed, 3, (None, '3', '2')), (update.keep_gone_back, 2, (None, '3', '1'))):
            for crash in range(count):
                with self.subTest(keep=keep.__name__, crash=crash):
                    self.setUp()
                    self.tree('previous', '1')
                    self.tree('installed', '2')
                    self.tree('staged', '3')
                    self.append('completed')
                    done = []

                    def rename(source, target):
                        if len(done) == crash:
                            raise OSError('power lost')
                        done.append(target)
                        real(source, target)
                    with mock.patch.object(update.os, 'rename', rename), self.assertRaises(OSError):
                        keep(self.store)
                    before = self.versions()
                    self.assertEqual(before[0], '3', 'the new version is never lost')
                    update.finish_keeping(self.store, self.store.records(), self.trigger)
                    # It finishes only when nothing is installed; otherwise the old pair is still whole.
                    self.assertEqual(self.versions(), before if before[1] else expected)

    def test_only_the_finished_update_is_kept_after_a_crash(self):
        def finish():
            update.finish_keeping(self.store, self.store.records(), self.trigger)
            return self.versions()
        self.tree('staged', '3')
        self.assertEqual(finish(), ('3', None, None))  # no record at all
        self.append('failed')
        self.assertEqual(finish(), ('3', None, None))
        self.append('completed', 'c' * 32)  # another update's
        self.assertEqual(finish(), ('3', None, None))
        self.append('completed')
        self.trigger.symlink_to(self.store.staged)
        self.assertEqual(finish(), ('3', None, None))  # still waiting for the restart
        self.trigger.unlink()
        manifest = self.store.staged / 'manifest.json'
        whole = manifest.read_bytes()
        manifest.write_bytes(b'x')
        update.finish_keeping(self.store, self.store.records(), self.trigger)
        self.assertFalse(self.store.installed.exists())
        manifest.write_bytes(whole)
        self.assertEqual(finish(), (None, '3', None))


class Probation(State):
    def report(self, what):
        return update.report_health(what, state_dir=self.store.dir, trigger_path=self.trigger)

    def test_a_new_version_is_on_probation_until_the_app_is_ready(self):
        self.assertEqual(self.report('started')['status'], 'none')
        update.start_probation(self.store, TX)
        self.assertTrue(self.published()['probation'])
        with mock.patch.object(update, 'read_boot_id', return_value='boot-1'):
            self.assertEqual(self.report('started')['status'], 'started')
        self.assertEqual(update.read_probation(self.store),
                         {'version': 1, 'transaction_id': TX, 'failed_logins': 0, 'started_boot': 'boot-1'})
        self.assertEqual(self.report('ready')['status'], 'ready')
        self.assertIsNone(update.read_probation(self.store))
        self.assertFalse(update.read_public_status(self.store.dir)['probation'])
        update.end_probation(self.store)  # already over

    def test_a_damaged_probation_record_never_makes_the_laptop_go_back(self):
        self.store.prepare()
        for text in ('', '[]', '{"version": 2, "failed_logins": 0}', '{"version": 1, "failed_logins": "2"}',
                     '{"version": 1, "failed_logins": 2, "started_boot": 3}'):
            self.store.probation_path.write_text(text)
            with self.subTest(text):
                self.assertIsNone(update.read_probation(self.store))
                self.assertFalse(self.store.probation_path.exists())

    def test_reports_are_exact_and_never_wait(self):
        with self.refuses('usage'):
            self.report('fine')
        update.start_probation(self.store, TX)
        with self.store.exclusive():
            self.assertEqual(self.report('ready')['status'], 'busy')
        self.assertTrue(self.store.probation_path.exists())

    def test_the_boot_is_told_apart_by_the_kernels_own_number(self):
        with mock.patch.object(Path, 'read_text', return_value='abc\n'):
            self.assertEqual(update.read_boot_id(), 'abc')
        with mock.patch.object(Path, 'read_text', side_effect=OSError):
            self.assertEqual(update.read_boot_id(), '')


# --------------------------------------------------------------------- media

class Media(Folder):
    """find_update_media runs inside the pkexec launchers, which set umask 077."""

    def find(self, listing, *, mountinfo='', media_root=None, codes=(0, 0), **kwargs):
        self.calls = []

        def runner(command):
            self.calls.append(command)
            if command[0].endswith('/lsblk'):
                return types.SimpleNamespace(returncode=codes[0], stdout=listing)
            return types.SimpleNamespace(returncode=codes[1], stdout='')
        previous = os.umask(0o077)
        try:
            return update.find_update_media(runner=runner, media_root=media_root or self.root / 'media',
                                            mountinfo_text=mountinfo, **kwargs)
        finally:
            os.umask(previous)

    def test_the_writer_can_reach_mounted_media_despite_the_launchers_umask(self):
        media_root = self.root / 'run/wros-update/media'
        self.root.chmod(0o700)
        result = self.find('/dev/sdb1 ext4 WROS-UPDATE part\n', media_root=media_root)
        self.assertEqual(result, {'status': 'mounted', 'path': str(media_root / '0')})
        for directory in (media_root.parent, media_root, media_root / '0'):
            self.assertEqual(directory.stat().st_mode & 0o777, 0o755, directory)
        # A second medium in the same boot reuses the root and still gets a 0755 mountpoint.
        media_root.chmod(0o700)
        result = self.find('/dev/sdb1 iso9660 WROS-UPDATE rom\n', media_root=media_root)
        self.assertEqual(result['path'], str(media_root / '1'))
        self.assertEqual([p.stat().st_mode & 0o777 for p in (media_root, media_root / '1', self.root)], [0o755, 0o755, 0o700])

    def test_a_stick_is_mounted_read_only_and_without_programs(self):
        for fstype, more in (('ext4', ',noload'), ('vfat', ',dmask=0022,fmask=0133'), ('iso9660', '')):
            with self.subTest(fstype):
                path = self.find(f'/dev/sdb1 {fstype} WROS-UPDATE part\n')['path']
                self.assertEqual(self.calls[-1][1:], ['-t', fstype, '-o', 'ro,nodev,nosuid,noexec' + more, '--', '/dev/sdb1', path])

    def test_only_a_device_with_the_label_and_a_known_file_system_is_used(self):
        for line in ('', '/dev/sdb1 ext4 OTHER part', '/dev/sdb1 btrfs WROS-UPDATE part', '/dev/sdb1 ext4 WROS-UPDATE crypt',
                     '/dev/../sdb1 ext4 WROS-UPDATE part', '/dev/sdb1 ext4 WROS-UPDATE part x', '/dev/sdb1 part'):
            with self.subTest(line):
                self.assertEqual(self.find(line + '\n'), {'status': 'none'})
        self.assertEqual(self.find('/dev/sdc1 vfat OTHER disk\n', label='OTHER')['status'], 'mounted')
        self.find('/dev/sdc1 ext4 WROS-UPDATE part\n/dev/sdb1 ext4 WROS-UPDATE part\n')
        self.assertIn('/dev/sdb1', self.calls[-1])

    def test_a_stick_that_is_already_mounted_there_is_used_as_it_is(self):
        root = self.root / 'my media'
        line = str(root / '0').replace(' ', '\\040')
        mounts = f'short line\n1 2 - x\n22 1 8:17 / {line} ro - ext4 /dev/sdb1 ro\n'
        listing = '/dev/sdb1 ext4 WROS-UPDATE part\n'
        self.assertEqual(self.find(listing, mountinfo=mounts, media_root=root), {'status': 'mounted', 'path': str(root / '0')})
        self.assertEqual(len(self.calls), 1)
        # Mounted somewhere else, for example by hand: mounted again, where the review looks.
        self.assertEqual(self.find(listing, mountinfo=mounts)['path'], str(self.root / 'media/0'))
        self.assertEqual(self.find(listing, mountinfo=None)['path'], str(self.root / 'media/1'))

    def test_what_goes_wrong_is_said_and_leaves_nothing_behind(self):
        listing = '/dev/sdb1 ext4 WROS-UPDATE part\n'
        with self.refuses('cannot list block devices'):
            self.find(listing, codes=(1, 0))
        with self.refuses('could not mount'):
            self.find(listing, codes=(0, 32))
        self.assertEqual(list((self.root / 'media').iterdir()), [])
        for index in range(16):
            (self.root / 'media' / str(index)).mkdir()
        with self.refuses('too many update media mounts'):
            self.find(listing)


# ------------------------------------------------------------------- network

class Network(unittest.TestCase):
    def reply(self, data=b'', status=200, headers=None):
        reply = mock.MagicMock(status=status, headers=headers or {})
        reply.__enter__.return_value = reply
        reply.read.side_effect = lambda size: data[:size]
        opener = mock.Mock()
        opener.open.return_value = reply
        return opener

    def test_a_reply_is_capped_and_its_date_is_noted(self):
        seen = {}
        opener = self.reply(b'12345', headers={'Date': 'x'})
        self.assertEqual(update.http_get('https://x.invalid/', 5, opener, seen=seen), b'12345')
        self.assertEqual(seen, {'date': 'x'})
        self.assertEqual(opener.open.call_args.kwargs, {'timeout': update.ONLINE_TIMEOUT})
        with self.assertRaisesRegex(ValueError, 'exceeds the expected size'):
            update.http_get('https://x.invalid/', 4, opener)
        with self.assertRaisesRegex(urllib.error.URLError, 'HTTP 206'):
            update.http_get('https://x.invalid/', 5, self.reply(status=206))

    def test_a_redirect_is_not_followed(self):
        self.assertIsNone(update._NoRedirect().redirect_request(None, None, 302, 'Found', {}, 'https://elsewhere.invalid/'))
        with mock.patch.object(update.urllib.request, 'build_opener', return_value=self.reply()) as build:
            update.http_get('https://x.invalid/', 5)
        build.assert_called_once_with(update._NoRedirect)

    def test_a_certificate_that_is_not_valid_yet_or_any_more_means_the_clock(self):
        for code, clock_fault in ((9, True), (10, True), (20, False)):
            error = ssl.SSLCertVerificationError(1, 'certificate verify failed')
            error.verify_code = code
            with self.subTest(code=code):
                self.assertEqual(update.tls_clock_failure(urllib.error.URLError(error)), clock_fault)
                self.assertEqual(update.tls_clock_failure(error), clock_fault)
        self.assertFalse(update.tls_clock_failure(OSError('no network')))

    def test_the_servers_clock_agrees_within_an_hour(self):
        for shift, agrees in ((0, True), (60, True), (-60, True), (61, False), (-61, False)):
            server = format_datetime(NOW + timedelta(minutes=shift), usegmt=True)
            with self.subTest(shift=shift):
                self.assertEqual(update.server_agrees({'date': server}, NOW), agrees)
        for seen in ({}, {'date': None}, {'date': 'yesterday'}, {'date': 'Sat, 31 Oct 2026 12:00:00 -0000'}):
            with self.subTest(seen=seen):
                self.assertFalse(update.server_agrees(seen, NOW))


# ---------------------------------------------------------------- who may ask

class Roles(unittest.TestCase):
    def test_the_boot_roles_belong_to_systemd_alone(self):
        def ask(euid=0, parent=1, environ=None):
            with mock.patch.object(update.os, 'geteuid', return_value=euid), \
                    mock.patch.object(update.os, 'getppid', return_value=parent):
                update.reserved_role({'MARK': '1'} if environ is None else environ, 'MARK')
        ask()
        for name, case in {'a writer': {'euid': 1000}, 'a shell': {'parent': 42}, 'no mark': {'environ': {}},
                           'another mark': {'environ': {'MARK': '2'}},
                           'through polkit': {'environ': {'MARK': '1', 'PKEXEC_UID': '1000'}}}.items():
            with self.subTest(name), self.assertRaisesRegex(ValueError, 'unavailable; no system changes were made'):
                ask(**case)


# --------------------------------------------- what is left of Debian in here

class Dpkg(Folder):
    """verify_signed_metadata asks dpkg which version is installed when a keyring was kept."""

    def test_installed_packages_are_read_from_the_status_file(self):
        self.assertEqual(update.load_installed_dpkg_database(self.root), {})
        self.write('status', b'Package: wros\nStatus: install ok installed\nVersion: 0.1.0~rc9\nDescription: x\n more: x\n\n\n'
                   b'Package: libc6\nStatus: hold ok installed\nVersion: 2.40-1\nProvides: glibc-abi (= 2.40) | b, , c\n\n'
                   b'Package: half\nStatus: install ok half-configured\nVersion: 1\n\nPackage: none\n')
        self.assertEqual(update.load_installed_dpkg_database(self.root), {
            'wros': {'version': '0.1.0~rc9', 'held': False, 'provides': []},
            'libc6': {'version': '2.40-1', 'held': True, 'provides': [('glibc-abi', '2.40'), ('b', None), ('c', None)]}})
        with self.refuses('invalid Debian dependency'):
            update.parse_dependency_field('a (= $x)')

    def test_versions_are_compared_by_dpkg(self):
        with mock.patch.object(update.subprocess, 'run') as run:
            for code, answer in ((0, True), (1, False)):
                run.return_value = types.SimpleNamespace(returncode=code)
                self.assertIs(update.compare_dpkg_versions('1', 'lt', '2~rc1'), answer)
            self.assertEqual(run.call_args.args[0][1:], ['--compare-versions', '1', 'lt', '2~rc1'])
            run.reset_mock()
            for left, relation, right in (('--x', 'lt', '1'), ('1', 'lt', ''), ('1', '<', '2')):
                with self.subTest(left=left, relation=relation), self.refuses('invalid'):
                    update.compare_dpkg_versions(left, relation, right)
            run.assert_not_called()


if __name__ == '__main__':
    unittest.main()
