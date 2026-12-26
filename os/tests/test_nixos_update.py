"""Unit tests for the NixOS generation-based update engine (nixos/scripts/wros-update-engine.py)."""
import base64
import contextlib
from collections import Counter
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import fcntl
import hashlib
import http.server
import io
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest import mock
import urllib.error


REPO = Path(__file__).resolve().parents[2]
ENGINE_PATH = REPO / 'nixos/scripts/wros-update-engine.py'


def load_nixos_engine():
    loader = importlib.machinery.SourceFileLoader('wros_nixos_update_engine', str(ENGINE_PATH))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


def load_nixos_publisher():
    spec = importlib.util.spec_from_file_location(
        'publish_nixos_updates', REPO / 'tools/publish-nixos-updates.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class NixosUpdateEngineTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.engine = load_nixos_engine()
        cls.engine.TRUSTED_UID = os.geteuid()
        cls.engine._base.TRUSTED_UID = os.geteuid()

    def test_the_limits_and_addresses_an_update_is_held_to(self):
        base = self.engine._base
        for name, value in {
            'MAX_VALIDITY': timedelta(days=30),
            'MAX_STAGED_AGE': timedelta(days=30),
            'CLOCK_SKEW': timedelta(minutes=5),
            'BOOT_CLOCK_SKEW': timedelta(hours=1),
            'PROBATION_FAILED_LOGINS': 2,
        }.items():
            self.assertEqual(getattr(self.engine, name), value, name)
        for name in ('MAX_VALIDITY', 'CLOCK_SKEW'):
            self.assertEqual(getattr(base, name), getattr(self.engine, name), name)
        self.assertEqual(self.engine.LAUNCHER_VERBS, (
            'stage', 'cancel', 'repair', 'media', 'fetch', 'apply', 'rollback', 'healthy', 'firmware'))
        self.assertEqual(base.ONLINE_URL, 'https://j5cfk7qm49-web.github.io/WrOS/updates/')
        self.assertEqual(self.engine.ONLINE_URL, 'https://j5cfk7qm49-web.github.io/WrOS/nixos-updates/')
        self.assertEqual(self.engine.PINNED_SUITES, ('wros-nixos-updates',))

    def test_tilde_version_comparison_orders_rc_before_release(self):
        cmp_v = self.engine.compare_versions
        self.assertTrue(cmp_v('0.1.0~rc13', 'lt', '0.1.0~rc14'))
        self.assertTrue(cmp_v('0.1.0~rc14', 'gt', '0.1.0~rc13'))
        self.assertTrue(cmp_v('0.1.0~rc14', 'lt', '0.1.0'))
        self.assertTrue(cmp_v('0.1.0', 'gt', '0.1.0~rc14'))
        self.assertTrue(cmp_v('0.1.0~rc14', 'eq', '0.1.0~rc14'))
        self.assertTrue(cmp_v('0.1.0', 'lt', '0.1.0+hotfix1'))

    def _closure_manifest(self):
        toplevel = '/nix/store/' + 'a' * 32 + '-nixos-system-wros'
        return {
            'schema': 2, 'format': 'wros-nixos-cache-v2', 'version': '0.1.0~rc33',
            'system': 'x86_64-linux', 'toplevel': toplevel,
            'cache_files': [
                {'path': 'cache/nix-cache-info', 'sha256': 'a' * 64, 'size': 1},
                {'path': f'cache/{"a" * 32}.narinfo', 'sha256': 'a' * 64, 'size': 1,
                 'store_path': toplevel},
            ],
        }

    def test_a_manifest_without_firmware_parses_as_before(self):
        manifest = self._closure_manifest()
        closure = self.engine.parse_closure_manifest(json.dumps(manifest).encode())
        self.assertEqual(closure['firmware'], {})
        self.assertEqual(closure['toplevel'], manifest['toplevel'])
        self.assertEqual([f['path'] for f in closure['cache_files']],
                         [f['path'] for f in manifest['cache_files']])

    def test_a_firmware_section_with_a_shared_path_is_refused(self):
        manifest = self._closure_manifest()
        package = '/nix/store/' + 'b' * 32 + '-firmware'
        shared = {'path': 'cache/nar/firmware.nar.zst', 'sha256': 'b' * 64, 'size': 2,
                  'store_path': package}
        manifest['firmware'] = {'rtw88': {'store_path': package, 'files': [shared]}}
        closure = self.engine.parse_closure_manifest(json.dumps(manifest).encode())
        self.assertEqual(closure['firmware']['rtw88']['files'], [{**shared, 'url': None}])
        with self.subTest('also in cache_files'):
            manifest['cache_files'].append(shared)
            with self.assertRaisesRegex(ValueError, 'duplicate cache file'):
                self.engine.parse_closure_manifest(json.dumps(manifest).encode())
            manifest['cache_files'].pop()
        with self.subTest('also in another firmware package'):
            other = '/nix/store/' + 'c' * 32 + '-other-firmware'
            manifest['firmware']['rtw89'] = {'store_path': other, 'files': [shared]}
            with self.assertRaisesRegex(ValueError, 'duplicate cache file'):
                self.engine.parse_closure_manifest(json.dumps(manifest).encode())

    def _make_signed_bundle(self, root, *, version='0.1.0~rc14',
                            toplevel='/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc14',
                            moment=None, tamper_nar=False, baseline=None, orphan_narinfo=False,
                            upstream=False, firmware=(), firmware_subdir=False, extra_files=0):
        moment = moment or datetime(2026, 11, 14, 12, 0, tzinfo=timezone.utc)
        until = moment + timedelta(days=14)
        gnupg = root / 'gnupg'
        gnupg.mkdir(mode=0o700)
        batch = (
            '%no-protection\n'
            'Key-Type: RSA\n'
            'Key-Length: 2048\n'
            'Name-Real: WrOS Test Signer\n'
            'Name-Email: test@wros.invalid\n'
            'Expire-Date: 0\n'
            '%commit\n'
        )
        # The caller's PATH first: the Nix check sandbox has gpg, but no /usr/bin.
        env = {'PATH': os.environ.get('PATH', '') + ':/usr/sbin:/usr/bin:/sbin:/bin',
               'LC_ALL': 'C', 'GNUPGHOME': str(gnupg)}
        subprocess.run(['gpg', '--batch', '--generate-key'], input=batch.encode(), env=env,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        colons = subprocess.check_output(
            ['gpg', '--batch', '--with-colons', '--fingerprint', '--list-secret-keys'],
            env=env, text=True)
        fpr = next(line.split(':')[9] for line in colons.splitlines() if line.startswith('fpr:'))
        keyring = root / 'keyring.gpg'
        signers = root / 'update-signers'
        subprocess.run(['gpg', '--batch', '--output', str(keyring), '--export', fpr], env=env, check=True)
        signers.write_text(fpr + '\n', encoding='utf-8')
        os.chmod(keyring, 0o644)
        os.chmod(signers, 0o644)

        bundle = root / 'bundle'
        (bundle / 'cache/nar').mkdir(parents=True)
        cache_info = b'StoreDir: /nix/store\nWantMassQuery: 1\nPriority: 30\n'
        (bundle / 'cache/nix-cache-info').write_bytes(cache_info)
        top_hash = Path(toplevel).name.split('-', 1)[0]
        nar_rel = f'cache/nar/{top_hash}.nar.zst'
        nar_bytes = b'fake-compressed-nar-payload-' + version.encode()
        (bundle / nar_rel).write_bytes(nar_bytes)
        narinfo_rel = f'cache/{top_hash}.narinfo'
        narinfo_bytes = (
            f'StorePath: {toplevel}\n'
            f'URL: nar/{top_hash}.nar.zst\n'
            f'Compression: zstd\n'
            f'FileHash: sha256:{hashlib.sha256(nar_bytes).hexdigest()}\n'
            f'FileSize: {len(nar_bytes)}\n'
        ).encode()
        (bundle / narinfo_rel).write_bytes(narinfo_bytes)

        closure = {
            'schema': 2,
            'format': 'wros-nixos-cache-v2',
            'version': version,
            'system': 'x86_64-linux',
            'toplevel': toplevel,
            'baseline': baseline,
            'app_only': False,
            'cache_files': [
                {
                    'path': 'cache/nix-cache-info',
                    'sha256': hashlib.sha256(cache_info).hexdigest(),
                    'size': len(cache_info),
                    'store_path': None,
                },
                {
                    'path': narinfo_rel,
                    'sha256': hashlib.sha256(narinfo_bytes).hexdigest(),
                    'size': len(narinfo_bytes),
                    'store_path': toplevel,
                },
                {
                    'path': nar_rel,
                    'sha256': hashlib.sha256(nar_bytes).hexdigest(),
                    'size': len(nar_bytes),
                    'store_path': toplevel,
                },
            ],
        }
        for index in range(extra_files):
            rel = f'cache/nar/extra-{index}.nar.zst'
            data = f'additional archive {index}'.encode()
            (bundle / rel).write_bytes(data)
            closure['cache_files'].append({
                'path': rel, 'sha256': hashlib.sha256(data).hexdigest(),
                'size': len(data), 'store_path': toplevel})
        if orphan_narinfo:
            # A package whose archive the bundle lacks (rc15's first sudo.pam).
            orphan = '/nix/store/abcdfghijklmnpqrsvwxyz0123456789-sudo.pam'
            orphan_rel = 'cache/abcdfghijklmnpqrsvwxyz0123456789.narinfo'
            orphan_bytes = f'StorePath: {orphan}\nURL: nar/missing.nar.zst\n'.encode()
            (bundle / orphan_rel).write_bytes(orphan_bytes)
            closure['cache_files'].append({
                'path': orphan_rel, 'sha256': hashlib.sha256(orphan_bytes).hexdigest(),
                'size': len(orphan_bytes), 'store_path': orphan})
        if upstream:
            # A thin bundle (rc23, #169): one package comes from cache.nixos.org, its files kept
            # beside the bundle in root/upstream as the cache would serve them.
            pkg = '/nix/store/abcdfghijklmnpqrsvwxyz0123456789-mpv-0.41.0'
            pkg_hash = Path(pkg).name.split('-', 1)[0]
            nar_name = 'nar/' + 'q' * 52 + '.nar.xz'
            pkg_nar = b'upstream-nar-payload'
            pkg_info = (f'StorePath: {pkg}\nURL: {nar_name}\nCompression: xz\n').encode()
            served = root / 'upstream'
            for rel, data in ((f'{pkg_hash}.narinfo', pkg_info), (nar_name, pkg_nar)):
                (served / rel).parent.mkdir(parents=True, exist_ok=True)
                (served / rel).write_bytes(data)
                closure['cache_files'].append({
                    'path': 'cache/' + rel, 'sha256': hashlib.sha256(data).hexdigest(),
                    'size': len(data), 'store_path': pkg,
                    'url': 'https://cache.nixos.org/' + rel})
            closure['thin'] = True
        if firmware:
            closure['firmware'] = {}
            firmware_dir = bundle / 'firmware' if firmware_subdir else bundle
            if firmware_subdir:
                closure['firmware_subdir'] = True
                (firmware_dir / 'cache/nar').mkdir(parents=True)
            for digit, name in zip('bcd', firmware, strict=True):
                store_path = '/nix/store/' + digit * 32 + '-' + name
                archive = f'nar/{name}.nar.zst'
                files = []
                for rel, data in ((digit * 32 + '.narinfo', f'StorePath: {store_path}\nURL: {archive}\n'.encode()),
                                  (archive, name.encode())):
                    rel = 'cache/' + rel
                    (firmware_dir / rel).write_bytes(data)
                    files.append({'path': rel, 'sha256': hashlib.sha256(data).hexdigest(),
                                  'size': len(data), 'store_path': store_path})
                closure['firmware'][name] = {'store_path': store_path, 'files': files}
        closure_raw = (json.dumps(closure, indent=2, sort_keys=True) + '\n').encode()
        (bundle / 'closure-manifest.json').write_bytes(closure_raw)
        if tamper_nar:
            (bundle / nar_rel).write_bytes(nar_bytes + b'-corrupted')

        rfc_now = format_datetime(moment, usegmt=True).replace('GMT', 'UTC')
        rfc_until = format_datetime(until, usegmt=True).replace('GMT', 'UTC')
        release = (
            f'Origin: WrOS\nLabel: WrOS NixOS updates\nSuite: wros-nixos-updates\n'
            f'Date: {rfc_now}\nValid-Until: {rfc_until}\nArchitectures: amd64\nSHA256:\n'
            f' {hashlib.sha256(closure_raw).hexdigest()} {len(closure_raw)} closure-manifest.json\n'
        )
        (bundle / 'Release').write_text(release, encoding='utf-8')
        subprocess.run(['gpg', '--batch', '--yes', '--local-user', fpr, '--clearsign',
                        '--output', str(bundle / 'InRelease'), str(bundle / 'Release')],
                       env=env, check=True)
        return bundle, keyring, signers, moment

    def _online_bundle(self, root, baseline, **fixture):
        bundle, keyring, signers, moment = self._make_signed_bundle(
            root, version='0.1.0~rc18', baseline=baseline,
            toplevel='/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc18',
            **fixture)
        version_file = root / 'version'
        version_file.write_text('0.1.0~rc16\n', encoding='utf-8')
        store_dir = root / 'store'
        store_dir.mkdir()
        paths = dict(keyring=keyring, signers=signers, now=moment + timedelta(minutes=1),
                     version_file=version_file, current_system=root / 'current-system',
                     store_dir=store_dir)

        def get_metadata(url, _limit, _opener, **_kwargs):
            return (bundle / url.removeprefix(self.engine.ONLINE_URL)).read_bytes()

        return bundle, paths, mock.patch.object(self.engine, 'http_get', side_effect=get_metadata)

    def _firmware_update(self, root, *, present=(), running=(), detected=('rtw88',), target_missing=(), early=(),
                         firmware_subdir=False):
        bundle, keyring, signers, moment = self._make_signed_bundle(
            root, firmware=('rtw88', 'ath9k-htc', 'rtw89'), firmware_subdir=firmware_subdir)
        closure = self.engine.parse_closure_manifest((bundle / 'closure-manifest.json').read_bytes())
        packages = closure['firmware']
        store_dir = root / 'store'
        current = store_dir / ('f' * 32 + '-current')
        current.mkdir(parents=True)
        (current / 'wros-firmware.json').write_text(json.dumps({
            'packages': {name: {'initrd': True} for name in early},
        }))
        current_system = root / 'current-system'
        current_system.symlink_to(current)
        sets = root / 'firmware'
        running_set = sets / current.name
        running_set.mkdir(parents=True)
        (running_set / 'packages.json').write_text(json.dumps({'packages': running}), encoding='utf-8')
        for name in present:
            (store_dir / Path(packages[name]['store_path']).name).mkdir()
        paths = dict(keyring=keyring, signers=signers, now=moment + timedelta(minutes=1),
                     version_file=root / 'version', current_system=current_system, store_dir=store_dir)
        asked, commands = [], []

        class Opener:
            def open(self, url, timeout=None):
                rel = url.removeprefix('http://channel.test/')
                asked.append(rel)
                return io.BytesIO((bundle / rel).read_bytes())

        def run(cmd):
            commands.append(cmd)
            reply = ''
            if cmd[0] == 'nix' and 'copy' in cmd:
                for arg in cmd:
                    if arg.startswith('/nix/store/'):
                        (store_dir / Path(arg).name).mkdir(exist_ok=True)
            elif cmd[0] == str(self.engine.FIRMWARE_TOOL):
                if cmd[1] == 'detect':
                    self.assertEqual(cmd[2:], ['--system', str(current_system)])
                    reply = json.dumps({'packages': detected, 'unknown': []})
                elif cmd[1] == 'ensure':
                    self.assertEqual(cmd[2:], [closure['toplevel']])
                    missing = []
                    for name in target_missing:
                        package = packages.get(name.replace('_', '-'))
                        if package is None or not (store_dir / Path(package['store_path']).name).exists():
                            missing.append(name)
                    reply = json.dumps({'packages': [], 'missing': missing, 'unknown': []})
            return subprocess.CompletedProcess(cmd, 0, reply, '')

        cache = root / 'online'
        online = dict(base_url='http://channel.test/', opener=Opener(), firmware_sets_dir=sets, runner=run)
        got = self.engine.fetch_online(cache=cache, **online, **paths)
        return got, paths, online, cache, commands, asked, closure

    def test_fetch_downloads_only_the_detected_firmware(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-fetch-') as tmp:
            got, _, _, _, _, asked, closure = self._firmware_update(Path(tmp))
            needed = {f['path'] for f in closure['firmware']['rtw88']['files']}
            extra = set(asked) - {f['path'] for f in closure['cache_files']} - {
                'InRelease', 'closure-manifest.json'}
            self.assertEqual(extra, needed)
            self.assertTrue(all((Path(got['path']) / path).is_file() for path in needed))

    def test_fetch_skips_firmware_already_in_the_store(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-present-') as tmp:
            _, _, _, _, _, asked, closure = self._firmware_update(Path(tmp), present=('rtw88',))
            self.assertTrue(all(f['path'] not in asked for f in closure['firmware']['rtw88']['files']))

    def test_fetch_includes_the_running_sets_packages(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-running-') as tmp:
            _, _, _, _, _, asked, closure = self._firmware_update(Path(tmp), running=('ath9k_htc',))
            self.assertTrue(all(f['path'] in asked for f in closure['firmware']['ath9k-htc']['files']))
            self.assertTrue(all(f['path'] not in asked for f in closure['firmware']['rtw89']['files']))

    def _device_firmware(self, root, *, detected=('rtw88',), installed=(), present=(), different=None,
                         offline=False, stick=False, drop_download=False, short_download=False):
        bundle, keyring, signers, moment = self._make_signed_bundle(
            root, firmware=('rtw88', 'ath9k-htc', 'rtw89'))
        manifest = json.loads((bundle / 'closure-manifest.json').read_bytes())
        packages = manifest['firmware']
        table = {name.replace('-', '_'): {'store_path': package['store_path']}
                 for name, package in packages.items()}
        table['unlisted'] = {'store_path': '/nix/store/' + 'e' * 32 + '-unlisted'}
        if different is not None:
            table[different]['store_path'] = '/nix/store/' + 'h' * 32 + '-previous-firmware'
        store = root / 'store'
        if stick:
            for name in ('rtw88', 'ath9k_htc'):
                tree = root / 'stick-store' / Path(table[name]['store_path']).name
                firmware = tree / 'lib/firmware/example.bin'
                firmware.parent.mkdir(parents=True)
                firmware.write_bytes(b'test firmware for ' + name.encode())
                (firmware.parent / 'alias.bin').symlink_to(firmware.name)
                nar = subprocess.check_output(['nix-store', '--dump', str(tree)])
                table[name].update(nar_sha256=hashlib.sha256(nar).hexdigest(), nar_size=len(nar))
        current = store / ('f' * 32 + '-current')
        current.mkdir(parents=True)
        (current / 'wros-firmware.json').write_text(json.dumps({'format': 1, 'packages': table}))
        current_system = root / 'current-system'
        current_system.symlink_to(current)
        profile = root / 'system'
        profile.symlink_to(current)
        sets = root / 'sets'
        running_set = sets / current.name
        running_set.mkdir(parents=True)
        metadata = running_set / 'packages.json'
        metadata.write_text(json.dumps({'packages': installed}))
        for name in (*installed, *present):
            (store / Path(table[name]['store_path']).name).mkdir()
        asked, commands = [], []
        boot = mock.Mock(return_value=0)

        class Opener:
            def open(self, url, timeout=None):
                rel = (url if isinstance(url, str) else url.full_url).removeprefix('http://channel.test/')
                asked.append(rel)
                if offline or (drop_download and rel.startswith('cache/')):
                    raise urllib.error.URLError('no connection')
                body = (bundle / rel).read_bytes()
                return io.BytesIO(body[:3] if short_download and '/nar/' in rel else body)

        def _build_stick_iso():
            sqfs = root / 'stick-nix-store.squashfs'
            iso_dir = root / 'stick-iso-root'
            if sqfs.exists():
                sqfs.unlink()
            if iso_dir.exists():
                shutil.rmtree(iso_dir)
            iso_dir.mkdir()
            subprocess.run(
                ['mksquashfs', str(root / 'stick-store'), str(sqfs), '-quiet', '-noappend'],
                check=True, capture_output=True,
            )
            shutil.move(str(sqfs), str(iso_dir / 'nix-store.squashfs'))
            iso_img = root / 'stick.iso'
            subprocess.run(
                ['xorriso', '-as', 'mkisofs', '-V', 'WROS_LIVE', '-R', '-J',
                 '-o', str(iso_img), str(iso_dir)],
                check=True, capture_output=True,
            )
            return iso_img

        def open_test_device(device_path):
            self.assertEqual(device_path, '/dev/sdb')
            iso_img = _build_stick_iso()
            return os.open(iso_img, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)

        def run(cmd, **streams):
            commands.append(cmd)
            executable = Path(cmd[0]).name
            if executable == 'lsblk':
                output = '/dev/sdb iso9660 WROS_LIVE disk 1 usb  sdb\n' if stick else ''
                return subprocess.CompletedProcess(cmd, 0, output, '')
            if executable == 'systemd-run':
                sep = cmd.index('--')
                inner = [sys.executable, *cmd[sep + 1:]]
                return subprocess.run(inner, stderr=subprocess.PIPE, text=True, **streams)
            if cmd == ['nix-store', '--import']:
                result = subprocess.run(
                    [*cmd, '--store', f'local?root={root / "import-root"}'],
                    capture_output=True, text=True, **streams)
                if result.returncode == 0:
                    for path in result.stdout.splitlines():
                        (store / Path(path).name).mkdir()
                return result
            if cmd[1:2] == ['detect']:
                return subprocess.CompletedProcess(cmd, 0, json.dumps({'packages': detected}), '')
            if cmd[0] == 'nix':
                for arg in cmd:
                    if arg.startswith('/nix/store/'):
                        (store / Path(arg).name).mkdir(exist_ok=True)
            if cmd[1:2] == ['ensure']:
                names = sorted(set(cmd[4:]) | set(json.loads(metadata.read_text())['packages']))
                reply = json.dumps({'packages': names, 'missing': []})
                metadata.write_text(reply)
                return subprocess.CompletedProcess(cmd, 0, reply, '')
            if cmd[1:] == ['boot']:
                return subprocess.CompletedProcess(cmd, boot(), '', 'boot refresh failed')
            return subprocess.CompletedProcess(cmd, 0, '', '')

        def invoke():
            # Preserve the test process's umask across launcher_main.
            previous = os.umask(0o022)
            try:
                with mock.patch.object(self.engine, 'open_stick_device', side_effect=open_test_device):
                    return self.engine.launcher_main(
                        'firmware', [], '1000', euid=0, runner=run,
                        base_url='http://channel.test/', opener=Opener(), cache=root / 'firmware-download',
                        keyring=keyring, signers=signers, now=moment + timedelta(minutes=1),
                        state_dir=root / 'state', trigger_path=root / 'system-update',
                        current_system=current_system, profile=profile,
                        firmware_sets_dir=sets, store_dir=store, media_root=root / 'media')
            finally:
                os.umask(previous)

        return invoke, asked, commands, packages, boot

    def test_a_healthy_start_clears_the_downloads_it_was_told_about(self):
        with mock.patch.object(self.engine, 'report_health') as report:
            self.engine.launcher_main('healthy', ['ready'], '1000', euid=0,
                                      download_cache=Path('elsewhere'), state_dir=Path('state'))
        self.assertEqual(report.call_args.kwargs['download_cache'], Path('elsewhere'))

    def test_a_stick_package_matching_the_table_is_added(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            root = Path(tmp)
            invoke, asked, commands, packages, _ = self._device_firmware(root, offline=True, stick=True)
            self.assertEqual(invoke(), {'status': 'added', 'packages': ['rtw88']})
            self.assertEqual(asked, ['InRelease'])
            self.assertEqual([Path(cmd[0]).name for cmd in commands[1:-2]],
                             ['lsblk', 'systemd-run', 'nix-store'])
            self.assertFalse(any(Path(cmd[0]).name in ('mount', 'umount') for cmd in commands))
            self.assertEqual([cmd[1] for cmd in commands[-2:]], ['ensure', 'boot'])
            self.assertFalse((root / 'media').exists())
            self.assertEqual(list((root / 'sets').glob('.firmware-*')), [])
            store_path = packages['rtw88']['store_path']
            rows = subprocess.check_output([
                'nix', '--offline', '--extra-experimental-features', 'nix-command',
                'path-info', '--json', '--json-format', '1',
                '--store', f'local?root={root / "import-root"}', store_path,
            ])
            info = json.loads(rows)[store_path]
            table, = (root / 'store').glob('*/wros-firmware.json')
            entry = json.loads(table.read_text())['packages']['rtw88']
            self.assertEqual(info['narHash'], 'sha256-' + base64.b64encode(
                bytes.fromhex(entry['nar_sha256'])).decode())
            self.assertEqual(info['narSize'], entry['nar_size'])
            restored = root / 'import-root/nix/store' / Path(store_path).name
            self.assertEqual(os.readlink(restored / 'lib/firmware/alias.bin'), 'example.bin')
            self.assertFalse((root / 'import-root/nix/store' / Path(packages['ath9k-htc']['store_path']).name).exists())

    def test_a_stick_package_with_another_hash_is_refused(self):
        for extra_bytes in (0, 4096):
            with self.subTest(extra_bytes=extra_bytes), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                invoke, _, commands, packages, _ = self._device_firmware(root, offline=True, stick=True)
                firmware = root / 'stick-store' / Path(packages['rtw88']['store_path']).name / 'lib/firmware/example.bin'
                firmware.write_bytes(b'X' * (firmware.stat().st_size + extra_bytes))
                with self.assertRaisesRegex(ValueError, 'failed SHA-256 or size check'):
                    invoke()
                self.assertFalse(any(cmd[1] in ('--import', 'ensure', 'boot') for cmd in commands))
                self.assertFalse((root / 'media').exists())

    def test_stick_requires_the_exact_package_path_and_refuses_a_symlink(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            invoke, _, commands, packages, _ = self._device_firmware(root, offline=True, stick=True)
            package = root / 'stick-store' / Path(packages['rtw88']['store_path']).name
            other = package.rename(package.with_name('e' * 32 + '-rtw88'))
            self.assertEqual(invoke(), {'status': 'not-on-stick', 'packages': ['rtw88']})
            package.symlink_to(other.name)
            with self.assertRaisesRegex(ValueError, 'wrong type'):
                invoke()
            self.assertFalse(any(cmd[1] in ('--import', 'ensure', 'boot') for cmd in commands))
            self.assertFalse((root / 'media').exists())

    def test_missing_names_from_the_reader_are_limited_to_the_running_table(self):
        # The reader parses a hostile stick; if it were ever subverted, root must not report
        # names it never asked for.
        entries = {'rtw88': {'store_path': '/nix/store/' + 'a' * 32 + '-rtw88',
                             'nar_size': 4096, 'nar_sha256': 'b' * 64}}
        # lsblk -r: PATH FSTYPE LABEL TYPE RM TRAN PKNAME NAME, empty columns kept.
        lsblk = '\n'.join([
            ' '.join(['/dev/sdb', '', '', 'disk', '1', 'usb', '', 'sdb']),
            ' '.join(['/dev/sdb1', 'vfat', 'WROS_LIVE', 'part', '1', '', 'sdb', 'sdb1']),
        ]) + '\n'

        def run(cmd, **kwargs):
            if Path(cmd[0]).name == 'lsblk':
                return subprocess.CompletedProcess(cmd, 0, lsblk, '')
            return subprocess.CompletedProcess(
                cmd, self.engine.STICK_READER_MISSING_EXIT, '',
                'MISSING:rtw88,../../etc/evil,not-a-package\n')

        with tempfile.TemporaryDirectory() as tmp:
            result = self.engine.import_stick_firmware(
                entries, sets_dir=Path(tmp) / 'sets', run=run,
                open_device=lambda path: os.open(os.devnull, os.O_RDONLY))
        self.assertEqual(result, {'status': 'not-on-stick', 'packages': ['rtw88']})

    def test_no_stick_and_no_network_says_so(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            invoke, asked, commands, _, _ = self._device_firmware(Path(tmp), offline=True)
            self.assertEqual(invoke(), {'status': 'media-needed', 'packages': ['rtw88']})
            self.assertEqual(asked, ['InRelease'])
            self.assertEqual([cmd[1] for cmd in commands], ['detect', '-rn'])

    def test_firmware_stick_never_touches_media_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            invoke, _, commands, _, _ = self._device_firmware(root, offline=True)
            other = root / 'other'
            other.mkdir()
            (root / 'media').symlink_to(other)
            self.assertEqual(invoke(), {'status': 'media-needed', 'packages': ['rtw88']})
            self.assertEqual([cmd[1] for cmd in commands], ['detect', '-rn'])
            self.assertFalse(any(Path(cmd[0]).name in ('mount', 'umount') for cmd in commands))
            self.assertEqual(list(other.iterdir()), [])

    def test_firmware_does_not_try_media_when_the_channel_manifest_fails_verification(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            invoke, asked, commands, _, _ = self._device_firmware(root)
            (root / 'bundle/closure-manifest.json').write_bytes(b'{}')
            with self.assertRaisesRegex(ValueError, 'does not match signed Release metadata'):
                invoke()
            self.assertEqual(asked, ['InRelease', 'closure-manifest.json'])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])

    def test_firmware_can_use_a_stick_if_the_channel_download_drops(self):
        with tempfile.TemporaryDirectory() as tmp:
            invoke, asked, commands, _, _ = self._device_firmware(
                Path(tmp), stick=True, drop_download=True, detected=('rtw88', 'ath9k_htc'))
            with mock.patch.object(self.engine, 'RETRY_PAUSE', 0):
                self.assertEqual(invoke(), {'status': 'added', 'packages': ['ath9k_htc', 'rtw88']})
            self.assertEqual(asked[:2], ['InRelease', 'closure-manifest.json'])
            self.assertIn('cache/nix-cache-info', asked)
            self.assertEqual(commands.count(['nix-store', '--import']), 1)

    def test_firmware_can_use_a_stick_after_a_repeatedly_short_download(self):
        with tempfile.TemporaryDirectory() as tmp:
            invoke, asked, commands, packages, _ = self._device_firmware(
                Path(tmp), stick=True, short_download=True)
            with mock.patch.object(self.engine, 'RETRY_PAUSE', 0):
                self.assertEqual(invoke(), {'status': 'added', 'packages': ['rtw88']})
            archive = packages['rtw88']['files'][1]['path']
            self.assertEqual(asked.count(archive), self.engine.FETCH_TRIES)
            self.assertEqual(commands.count(['nix-store', '--import']), 1)

    def test_firmware_verb_adds_only_missing_packages(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            root = Path(tmp)
            invoke, asked, commands, packages, _ = self._device_firmware(
                root, detected=('rtw88', 'ath9k_htc', 'rtw89'), installed=('rtw88',), present=('rtw89',))
            self.assertEqual(invoke(), {'status': 'added', 'packages': ['ath9k_htc', 'rtw89']})
            package = packages['ath9k-htc']
            self.assertCountEqual(asked, ['InRelease', 'closure-manifest.json', 'cache/nix-cache-info',
                                          *(f['path'] for f in package['files'])])
            detect, imported, ensure, boot = commands
            current = root / 'current-system'
            self.assertEqual(detect, [str(self.engine.FIRMWARE_TOOL), 'detect', '--system', str(current)])
            self.assertEqual([path for path in imported if path.startswith('/nix/store/')],
                             [package['store_path']])
            self.assertEqual(ensure, [str(self.engine.FIRMWARE_TOOL), 'ensure', str(current),
                                      '--add', 'ath9k_htc', 'rtw89'])
            self.assertEqual(boot, [str(current / 'bin/switch-to-configuration'), 'boot'])

    def test_firmware_verb_with_nothing_new_changes_nothing(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            root = Path(tmp)
            invoke, asked, commands, _, _ = self._device_firmware(root, installed=('rtw88',))
            self.assertEqual(invoke(), {'status': 'nothing-needed', 'packages': []})
            self.assertEqual(asked, [])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])
            self.assertFalse((root / 'firmware-download').exists())

    def test_firmware_waits_for_a_pending_update(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            invoke, asked, commands, _, _ = self._device_firmware(root)
            trigger = root / 'system-update'
            trigger.symlink_to(root / 'not-present')
            with self.assertRaisesRegex(ValueError, 'Finish or cancel the staged update'):
                invoke()
            self.assertTrue(trigger.is_symlink())
            self.assertEqual(asked, [])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])

    def test_firmware_verb_returns_update_first_for_a_different_store_path(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            invoke, asked, commands, _, _ = self._device_firmware(
                Path(tmp), detected=('rtw88', 'ath9k_htc'), different='rtw88')
            self.assertEqual(invoke(), {'status': 'update-first', 'packages': ['rtw88']})
            self.assertEqual(asked, ['InRelease', 'closure-manifest.json'])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])

    def test_firmware_uses_the_running_systems_package_from_the_store(self):
        with tempfile.TemporaryDirectory() as tmp:
            invoke, asked, commands, packages, _ = self._device_firmware(
                Path(tmp), detected=('rtw88', 'ath9k_htc'), present=('rtw88',), different='rtw88')
            self.assertEqual(invoke(), {'status': 'added', 'packages': ['ath9k_htc', 'rtw88']})
            self.assertCountEqual(asked, ['InRelease', 'closure-manifest.json', 'cache/nix-cache-info',
                                          *(f['path'] for f in packages['ath9k-htc']['files'])])
            self.assertEqual([cmd[1] for cmd in commands if cmd[0] != 'nix'], ['detect', 'ensure', 'boot'])

    def test_firmware_verb_reports_packages_absent_from_the_channel(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            invoke, asked, commands, _, _ = self._device_firmware(Path(tmp), detected=('unlisted',))
            self.assertEqual(invoke(), {'status': 'not-in-channel', 'packages': ['unlisted']})
            self.assertEqual(asked, ['InRelease', 'closure-manifest.json'])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])

    def test_firmware_verb_refuses_a_bad_signed_archive_hash(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            root = Path(tmp)
            invoke, _, commands, packages, _ = self._device_firmware(root, stick=True)
            archive = root / 'bundle' / packages['rtw88']['files'][1]['path']
            archive.write_bytes(b'X' * archive.stat().st_size)
            with mock.patch.object(self.engine, 'RETRY_PAUSE', 0):
                with self.assertRaisesRegex(ValueError, 'failed SHA-256'):
                    invoke()
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])

    def test_firmware_verb_preserves_the_default_boot_generation(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            root = Path(tmp)
            invoke, asked, commands, _, _ = self._device_firmware(root)
            default = root / 'store' / ('a' * 32 + '-default')
            default.mkdir()
            (root / 'system').unlink()
            (root / 'system').symlink_to(default)
            with self.assertRaisesRegex(ValueError, 'default WrOS version'):
                invoke()
            self.assertEqual(asked, ['InRelease', 'closure-manifest.json'])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])

    def test_firmware_verb_refuses_a_symlinked_download_directory(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            root = Path(tmp)
            invoke, asked, commands, _, _ = self._device_firmware(root)
            other = root / 'other'
            other.mkdir()
            (root / 'firmware-download').symlink_to(other)
            with self.assertRaisesRegex(ValueError, 'wrong type: firmware-download'):
                invoke()
            self.assertEqual(asked, [])
            self.assertEqual([cmd[1] for cmd in commands], ['detect'])
            self.assertEqual(list(other.iterdir()), [])

    def test_firmware_verb_can_retry_a_failed_boot_refresh(self):
        with tempfile.TemporaryDirectory(prefix='wros-device-firmware-') as tmp:
            invoke, asked, commands, _, boot = self._device_firmware(Path(tmp))
            boot.side_effect = [1, 0]
            with self.assertRaisesRegex(ValueError, 'boot refresh failed'):
                invoke()
            asked.clear()
            commands.clear()
            self.assertEqual(invoke(), {'status': 'added', 'packages': ['rtw88']})
            self.assertEqual(asked, [])
            self.assertEqual([cmd[-1] for cmd in commands if cmd[1:] == ['boot']], ['boot'])
            self.assertFalse(any(cmd[0] == 'nix' for cmd in commands))

    def _stage_firmware_update(self, root, *, target_missing, tamper=False):
        got, paths, online, cache, commands, asked, closure = self._firmware_update(
            root, target_missing=target_missing)
        before_staging = list(asked)
        state = dict(state_dir=root / 'state', trigger_path=root / 'system-update', gcroots_dir=root / 'gcroots')
        review = self.engine.review_bundle(got['path'], state_dir=state['state_dir'], **paths)

        def stage():
            return self.engine.stage_update(got['path'], review['review_id'], allowed_prefixes=(str(root),),
                                            download_cache=cache, **online, **paths, **state)

        if tamper:
            archive = root / 'bundle' / closure['firmware']['ath9k-htc']['files'][1]['path']
            archive.write_bytes(b'X' * archive.stat().st_size)
            with mock.patch.object(self.engine, 'RETRY_PAUSE', 0):
                with self.assertRaisesRegex(ValueError, 'failed SHA-256'):
                    stage()
            self.assertFalse(os.path.lexists(state['trigger_path']))
            package = closure['firmware']['ath9k-htc']['store_path']
            self.assertFalse(any(package in cmd for cmd in commands))
            return
        staged = stage()
        self.assertEqual(staged['status'], 'staged')
        self.assertFalse(any(cmd[-1] == 'boot' for cmd in commands))
        store = self.engine.Store(state['state_dir'])
        store.publish(state['trigger_path'])
        recovery = self.engine.inspect_recovery(state_dir=state['state_dir'], trigger_path=state['trigger_path'])
        self.assertEqual(recovery['firmware_missing'], staged['firmware_missing'])
        self.engine.prune_old_generations_and_gc(
            store, profile=root / 'profile',
            current_system=paths['current_system'], run=online['runner'],
            gcroots_dir=state['gcroots_dir'], trigger_path=state['trigger_path'])
        self.assertFalse(any(cmd[1:2] == ['prune'] for cmd in commands))
        applied = self.engine.execute_offline_boot_transaction(
            profile=root / 'profile', runner=online['runner'], **paths, **state)
        self.assertEqual(applied['status'], 'completed')
        recovery = self.engine.inspect_recovery(state_dir=state['state_dir'], trigger_path=state['trigger_path'])
        self.assertEqual(recovery['firmware_missing'], [])
        return staged, commands, asked[len(before_staging):], closure

    def test_staged_status_publishes_missing_firmware_in_its_first_write(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            store = self.engine.Store(root / 'state')
            store.staged.mkdir(parents=True)
            trigger = root / 'system-update'
            trigger.symlink_to(store.staged, target_is_directory=True)
            record = {'state': 'staged', 'transaction_id': 'update', 'firmware_missing': ['rtw88', 'i915']}
            base = self.engine._base
            with mock.patch.object(base, 'atomic_write', wraps=base.atomic_write) as write, \
                    mock.patch.object(self.engine, 'atomic_write', write):
                store.publish(trigger, [record])
            write.assert_called_once()
            path, data = write.call_args.args
            self.assertEqual(path, store.status_path)
            self.assertEqual(json.loads(data)['firmware_missing'], ['i915', 'rtw88'])

    def test_staging_imports_the_firmware_and_writes_the_new_generations_set_before_boot(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-stage-') as tmp:
            staged, commands, late, closure = self._stage_firmware_update(Path(tmp), target_missing=('unlisted',))
            self.assertEqual(staged['firmware_missing'], ['unlisted'])
            self.assertEqual(late, [])
            firmware = closure['firmware']['rtw88']['store_path']
            imported = next(i for i, cmd in enumerate(commands) if cmd[0] == 'nix' and firmware in cmd)
            ensured = commands.index([str(self.engine.FIRMWARE_TOOL), 'ensure', closure['toplevel']])
            boot = commands.index([closure['toplevel'] + '/bin/switch-to-configuration', 'boot'])
            self.assertLess(imported, ensured)
            self.assertLess(ensured, boot)

    def test_staging_fetches_firmware_detected_only_by_the_target_before_boot(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-target-') as tmp:
            staged, commands, late, closure = self._stage_firmware_update(Path(tmp), target_missing=('ath9k_htc',))
            self.assertEqual(staged['firmware_missing'], [])
            package = closure['firmware']['ath9k-htc']
            self.assertCountEqual(late, [f['path'] for f in package['files']])
            imported = next(i for i, cmd in enumerate(commands) if cmd[0] == 'nix' and package['store_path'] in cmd)
            ensures = [i for i, cmd in enumerate(commands)
                       if cmd == [str(self.engine.FIRMWARE_TOOL), 'ensure', closure['toplevel']]]
            boot = commands.index([closure['toplevel'] + '/bin/switch-to-configuration', 'boot'])
            self.assertEqual(len(ensures), 2)
            self.assertLess(ensures[0], imported)
            self.assertLess(imported, ensures[1])
            self.assertLess(ensures[1], boot)

    def test_staging_resumes_a_target_firmware_download_after_a_failed_attempt(self):
        for firmware_subdir in (False, True):
            with self.subTest(firmware_subdir=firmware_subdir):
                self._check_target_firmware_resume(firmware_subdir)

    def _check_target_firmware_resume(self, firmware_subdir):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            got, paths, online, cache, _, _, closure = self._firmware_update(
                root, target_missing=('ath9k_htc',), firmware_subdir=firmware_subdir)
            state = dict(state_dir=root / 'state', trigger_path=root / 'system-update', gcroots_dir=root / 'gcroots')
            review = self.engine.review_bundle(got['path'], state_dir=state['state_dir'], **paths)
            prefix = 'firmware/' if firmware_subdir else ''
            nar = prefix + closure['firmware']['ath9k-htc']['files'][1]['path']
            late_url = online['base_url'] + nar
            ranges = []
            online_opener = online['opener']

            def open_download(request, timeout):
                url = request if isinstance(request, str) else request.full_url
                if url != late_url:
                    return online_opener.open(url, timeout)
                byte_range = None if isinstance(request, str) else request.get_header('Range')
                ranges.append(byte_range)
                data = (root / 'bundle' / nar).read_bytes()
                if len(ranges) <= self.engine.FETCH_TRIES:
                    return io.BytesIO(data[:3])
                response = io.BytesIO(data[3:] if byte_range == 'bytes=3-' else data)
                if byte_range == 'bytes=3-':
                    response.status = 206
                    response.headers = {'Content-Range': f'bytes 3-{len(data) - 1}/{len(data)}'}
                return response

            online['opener'] = mock.Mock(open=open_download)

            def stage():
                return self.engine.stage_update(got['path'], review['review_id'], allowed_prefixes=(str(root),),
                                                download_cache=cache, **online, **paths, **state)

            with mock.patch.object(self.engine, 'RETRY_PAUSE', 0):
                with self.assertRaisesRegex(ValueError, 'cut short'):
                    stage()
                self.assertFalse(os.path.lexists(state['trigger_path']))
                self.assertEqual(list(state['state_dir'].glob('staged.*.partial')), [])
                self.assertEqual(stage()['status'], 'staged')
            self.assertEqual(ranges[-1], 'bytes=3-')

    def test_staging_refuses_target_firmware_with_a_bad_signed_hash(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-bad-hash-') as tmp:
            self._stage_firmware_update(Path(tmp), target_missing=('ath9k_htc',), tamper=True)

    def test_staging_refuses_to_drop_required_early_firmware(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-early-') as tmp:
            root = Path(tmp)
            got, paths, online, cache, _, _, _ = self._firmware_update(
                root, running=('old_early',), target_missing=('old_early',), early=('old_early',))
            state = dict(state_dir=root / 'state', trigger_path=root / 'system-update', gcroots_dir=root / 'gcroots')
            review = self.engine.review_bundle(got['path'], state_dir=state['state_dir'], **paths)
            with self.assertRaisesRegex(ValueError, 'required early-boot firmware: old_early'):
                self.engine.stage_update(got['path'], review['review_id'], allowed_prefixes=(str(root),),
                                         download_cache=cache, **online, **paths, **state)
            self.assertFalse(os.path.lexists(state['trigger_path']))

    def test_bundle_verification_requires_real_cache_directories(self):
        closure = {'cache_files': [], 'firmware': {}}
        for relative in ('cache', 'firmware', 'firmware/cache', 'cache/nar'):
            for symlink in (False, True):
                with self.subTest(relative=relative, symlink=symlink), tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    bundle = root / 'bundle'
                    path = bundle / relative
                    path.parent.mkdir(parents=True)
                    if symlink:
                        outside = root / 'outside'
                        outside.mkdir()
                        path.symlink_to(outside, target_is_directory=True)
                    else:
                        path.touch()
                    with self.assertRaisesRegex(ValueError, 'binary-cache directory must be a real directory'):
                        self.engine.verify_closure_archives(bundle, closure, firmware_prefix='firmware/')

    def test_bundle_verification_allows_an_absent_optional_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            closure = {'cache_files': [], 'firmware': {}}
            self.engine.verify_closure_archives(tmp, closure, firmware_prefix='firmware/')

    def test_staging_requires_real_cache_directories(self):
        for firmware in (False, True):
            with self.subTest(firmware=firmware), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                bundle = root / 'bundle'
                cache = bundle / 'cache'
                cache.mkdir(parents=True)
                (cache / 'nar').symlink_to(root / 'archives', target_is_directory=True)
                (root / 'archives').mkdir()
                data = b'signed archive'
                (root / 'archives' / 'test.nar.zst').write_bytes(data)
                item = {'path': 'cache/nar/test.nar.zst', 'size': len(data),
                        'sha256': hashlib.sha256(data).hexdigest()}
                staged = root / 'staged'
                when = datetime.now(timezone.utc)
                run = mock.Mock(return_value=subprocess.CompletedProcess([], 0))
                with mock.patch.object(self.engine, 'require_free_space'):
                    with self.assertRaisesRegex(ValueError, 'symlinked directory'):
                        if firmware:
                            (staged / 'cache/nar').mkdir(parents=True)
                            package = {'files': [item], 'store_path': '/nix/store/' + 'a' * 32 + '-firmware'}
                            self.engine.import_update_firmware(bundle, staged, [package],
                                                               store_dir=root / 'store', run=run)
                        else:
                            raw = {'closure': {'toplevel': 'test', 'cache_files': [item], 'version': 'test'},
                                   'meta': {}, 'closure_raw': b'{}', 'review_id': 'test',
                                   'fingerprint': 'test', 'action': 'upgrade',
                                   'release': {'suite': 'test', 'date': when, 'valid_until': when}}
                            self.engine.write_nixos_tree(bundle, raw, staged, 'test', when)
                self.assertFalse(os.path.lexists(staged / item['path']))
                run.assert_not_called()

    def test_old_generation_folders_are_pruned_after_generations_are_deleted(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-prune-') as tmp:
            root = Path(tmp)
            _, commands, _, closure = self._stage_firmware_update(root, target_missing=())
            profile = root / 'profile'

            def run(cmd):
                commands.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            self.engine.prune_old_generations_and_gc(
                self.engine.Store(root / 'state'), profile=profile, gcroots_dir=root / 'gcroots',
                current_system=root / 'current-system', trigger_path=root / 'system-update', run=run)
            set_profile = ['nix-env', '-p', str(profile), '--set', closure['toplevel']]
            delete = ['nix-env', '-p', str(profile), '--delete-generations', '+2']
            prune = [str(self.engine.FIRMWARE_TOOL), 'prune', '--profile', str(profile)]
            self.assertLess(commands.index(set_profile), commands.index(delete))
            self.assertLess(commands.index(delete), commands.index(prune))
            self.assertLess(commands.index(prune), commands.index(['nix-collect-garbage']))

    # --- Thin bundles (rc23, #169) ---

    def _thin_fetch(self, root, *, served=None, fail_with=None):
        """fetch_online against a thin bundle: the channel from root/bundle, cache.nixos.org's
        files from root/upstream, through a mirror base named in the system configuration."""
        bundle, keyring, signers, moment = self._make_signed_bundle(
            root, version='0.1.0~rc18', upstream=True,
            toplevel='/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc18')
        (root / 'version').write_text('0.1.0~rc16\n', encoding='utf-8')
        (root / 'store').mkdir()
        mirror_file = root / 'update-upstream-url'
        mirror_file.write_text('http://mirror.test/\n', encoding='utf-8')
        asked = []
        online = self.engine.ONLINE_URL

        class Response(io.BytesIO):
            status = 200

        class Opener:
            def open(self, url, timeout=None):
                asked.append(url)
                if url.startswith('http://mirror.test/'):
                    if fail_with is not None:
                        raise fail_with
                    rel = url.removeprefix('http://mirror.test/')
                    data = (served or {}).get(rel) or (root / 'upstream' / rel).read_bytes()
                    return Response(data)
                return Response((bundle / url.removeprefix(online)).read_bytes())

        def get_metadata(url, _limit, _opener, **_kwargs):
            return (bundle / url.removeprefix(self.engine.ONLINE_URL)).read_bytes()

        cache = root / 'cache'
        cache.mkdir()
        with mock.patch.object(self.engine, 'http_get', side_effect=get_metadata), \
                mock.patch.object(self.engine, 'RETRY_PAUSE', 0):
            try:
                result = self.engine.fetch_online(
                    cache=cache, keyring=keyring, signers=signers,
                    now=moment + timedelta(minutes=1), version_file=root / 'version',
                    current_system=root / 'current-system', store_dir=root / 'store',
                    opener=Opener(), upstream_file=mirror_file)
            finally:
                staged = [p.name for p in cache.iterdir() if p.name != 'progress.json']
        return result, asked, staged

    def test_fetch_downloads_upstream_files_and_imports_like_hosted_ones(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-thin-') as tmp:
            result, asked, _ = self._thin_fetch(Path(tmp))
            self.assertEqual(result['status'], 'fetched')
            mirrored = [u for u in asked if u.startswith('http://mirror.test/')]
            self.assertEqual(sorted(mirrored), [
                'http://mirror.test/abcdfghijklmnpqrsvwxyz0123456789.narinfo',
                'http://mirror.test/nar/' + 'q' * 52 + '.nar.xz'])
            fetched = Path(result['path'])
            self.assertTrue((fetched / 'cache/abcdfghijklmnpqrsvwxyz0123456789.narinfo').is_file())
            self.assertTrue((fetched / 'cache/nar' / ('q' * 52 + '.nar.xz')).is_file())

    def test_a_tampered_upstream_file_is_refused(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-thin-') as tmp:
            bad = {'nar/' + 'q' * 52 + '.nar.xz': b'upstream-nar-paylo4d'}
            with self.assertRaisesRegex(ValueError, 'SHA-256'):
                self._thin_fetch(Path(tmp), served=bad)
            self._kept_partial(Path(tmp))

    def test_fetch_reports_an_unreachable_upstream_and_stages_nothing(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-thin-') as tmp:
            with self.assertRaisesRegex(ValueError, "^Couldn't reach cache.nixos.org for .*mpv"):
                self._thin_fetch(Path(tmp), fail_with=urllib.error.URLError('timed out'))
            self._kept_partial(Path(tmp))

    def test_a_missing_upstream_file_is_named_and_stages_nothing(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-thin-') as tmp:
            gone = urllib.error.HTTPError('http://mirror.test/x', 404, 'Not Found', {}, None)
            with self.assertRaisesRegex(ValueError, '^cache.nixos.org no longer has .*mpv-0.41.0'):
                self._thin_fetch(Path(tmp), fail_with=gone)
            self._kept_partial(Path(tmp))

    def _kept_partial(self, root):
        digest = hashlib.sha256((root / 'bundle/InRelease').read_bytes()).hexdigest()[:16]
        partial = root / 'cache' / ('.partial-' + digest)
        left = [p for p in (root / 'cache').iterdir() if p.name != self.engine.FETCH_LOCK_NAME]
        self.assertEqual(left, [partial], 'nothing was staged')
        self.assertTrue(partial.is_dir())
        return partial

    def test_an_offline_thin_bundle_is_refused_with_a_reason(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-thin-') as tmp:
            root = Path(tmp)
            bundle, keyring, signers, moment = self._make_signed_bundle(
                root, version='0.1.0~rc18', upstream=True,
                toplevel='/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc18')
            (root / 'store').mkdir()
            args = dict(keyring=keyring, signers=signers, now=moment + timedelta(minutes=1),
                        version_file=Path('/nonexistent'), current_system=Path('/nonexistent'),
                        store_dir=root / 'store')
            with self.assertRaisesRegex(ValueError, '^This update needs the internet'):
                self.engine.verify_bundle(bundle, **args)
            # The Pages channel of a thin bundle is checked without them.
            self.assertTrue(self.engine.verify_bundle(bundle, allow_upstream_missing=True, **args)['verified'])

    def test_upstream_urls_must_be_cache_nixos_org(self):
        good = 'https://cache.nixos.org/nar/' + 'q' * 52 + '.nar.xz'
        self.assertTrue(self.engine.UPSTREAM_URL_RE.fullmatch(good))
        for bad in ('https://evil.example/nar/' + 'q' * 52 + '.nar.xz',
                    'http://cache.nixos.org/nar/' + 'q' * 52 + '.nar.xz',
                    'https://cache.nixos.org/nar/../' + 'q' * 49 + '.nar.xz',
                    'https://cache.nixos.org/nar/' + 'Q' * 52 + '.nar.xz',
                    'https://cache.nixos.org/' + 'e' * 32 + '.narinfo',
                    'https://cache.nixos.org.evil/' + 'a' * 32 + '.narinfo'):
            self.assertIsNone(self.engine.UPSTREAM_URL_RE.fullmatch(bad), bad)
        with tempfile.TemporaryDirectory() as tmp:
            conf = Path(tmp) / 'update-upstream-url'
            self.assertEqual(self.engine.upstream_base(conf), 'https://cache.nixos.org/')
            conf.write_text('http://10.0.2.2:8080/cache/\n', encoding='utf-8')
            self.assertEqual(self.engine.upstream_base(conf), 'http://10.0.2.2:8080/cache/')
            conf.write_text('file:///etc/shadow\n', encoding='utf-8')
            with self.assertRaises(ValueError):
                self.engine.upstream_base(conf)

    def test_check_online_requires_baseline_only_for_a_newer_delta(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-check-') as tmp:
            root = Path(tmp)
            delta = '/nix/store/abcdfghijklmnpqrsvwxyz0123456789-nixos-system-writing-room-0.1.0-rc17'
            for name, baseline in (('delta', delta), ('full', None)):
                work = root / name
                work.mkdir()
                _, paths, serve = self._online_bundle(work, baseline)
                with self.subTest(bundle=name), serve:
                    result = self.engine.check_online(**paths)
                    self.assertEqual(result['version'], '0.1.0~rc18')
                    if baseline is None:
                        self.assertEqual(result['status'], 'available')
                        continue
                    self.assertEqual(result['status'], 'needs-earlier-update')
                    self.assertEqual(result['needs'], '0.1.0~rc17')

                    baseline_dir = paths['store_dir'] / Path(baseline).name
                    baseline_dir.mkdir()
                    self.assertEqual(self.engine.check_online(**paths)['status'], 'available')
                    baseline_dir.rmdir()
                    for installed in ('0.1.0~rc18', '0.1.0~rc19'):
                        paths['version_file'].write_text(installed + '\n', encoding='utf-8')
                        result = self.engine.check_online(**paths)
                        self.assertEqual(result['status'], 'current')
                        self.assertNotIn('needs', result)

    def test_missing_delta_baseline_names_version_before_downloading_archives(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-fetch-') as tmp:
            root = Path(tmp)
            baseline = '/nix/store/abcdfghijklmnpqrsvwxyz0123456789-nixos-system-wros-0.1.0-rc17'
            bundle, paths, serve = self._online_bundle(root, baseline)
            message = r'^This update needs WrOS 0\.1\.0~rc17 first$'
            with self.assertRaisesRegex(ValueError, message):
                self.engine.verify_bundle(bundle, **paths)
            with serve, mock.patch.object(self.engine, 'http_stream_to_file') as download:
                with self.assertRaisesRegex(ValueError, message):
                    self.engine.fetch_online(cache=root / 'cache', **paths)
                download.assert_not_called()

            fallback = '/nix/store/abcdfghijklmnpqrsvwxyz0123456789-custom_system'
            self.assertEqual(self.engine.missing_baseline({'baseline': fallback}, paths['store_dir']),
                             Path(fallback).name)

    def test_parallel_fetch_verifies_every_file_reuses_connections_and_reports_progress(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-progress-') as tmp:
            root = Path(tmp)
            paths, files, archives = self._signed_download_channel(root, extra_files=6)
            cache = root / 'cache'
            cache.mkdir()
            progress_path = cache / 'progress.json'
            progress_path.write_text('{"step": "download", "done": 9}', encoding='utf-8')
            seen, ports = [], []
            write = self.engine.UpdateProgress.write
            wave = threading.Barrier(self.engine.FETCH_WORKERS, timeout=5)

            def before(handler):
                if handler.path == '/InRelease':
                    self.assertFalse(progress_path.exists(), 'a killed fetch may have left progress')
                if handler.path in archives:
                    ports.append(handler.client_address)
                if handler.path in archives[:self.engine.FETCH_WORKERS]:
                    wave.wait()

            def record(progress, step, force=False):
                write(progress, step, force=True)
                seen.append(json.loads(progress_path.read_bytes()))

            url, asked = self._serve_downloads(files, before=before, keep_alive=True)
            with mock.patch.object(self.engine.UpdateProgress, 'write', record), \
                    mock.patch.object(self.engine.syslog, 'syslog') as log:
                result = self.engine.fetch_online(base_url=url + '/', cache=cache, **paths)
            self.assertEqual(result['status'], 'fetched')
            self.assertEqual(Counter(path for path, _ in asked),
                             Counter(['/InRelease', '/closure-manifest.json', *archives]))
            self.assertEqual(len(set(ports)), self.engine.FETCH_WORKERS)
            for name in archives:
                self.assertEqual((Path(result['path']) / name[1:]).read_bytes(), files[name])
            total = sum(len(files[name]) for name in archives)
            downloads = [record['done'] for record in seen if record['step'] == 'download']
            self.assertEqual(downloads, sorted(downloads))
            self.assertEqual((downloads[0], downloads[-1]), (0, total))
            self.assertTrue(all(record['total'] == total for record in seen))
            self.assertEqual(seen[-1]['step'], 'verify')
            self.assertFalse(progress_path.exists())
            self.assertFalse((cache / '.progress.json.tmp').exists())

            timings = [json.loads(call.args[1].removeprefix('wros-update-download '))
                       for call in log.call_args_list]
            self.assertCountEqual([record['path'] for record in timings], [p[1:] for p in archives])
            for record in timings:
                self.assertEqual(record['host'], '127.0.0.1')
                self.assertEqual(record['expected_bytes'], record['received_bytes'])
                self.assertEqual(record['outcome'], 'verified')
                self.assertEqual(record['attempt'], 1)
                self.assertLessEqual(0, record['first_byte_s'])
                self.assertLessEqual(record['first_byte_s'], record['elapsed_s'])

    def _serve_downloads(self, files, *, short=None, ignore_range=False, before=None,
                         keep_alive=False, redirects=None):
        asked = []
        short = {} if short is None else short

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = 'HTTP/1.1' if keep_alive else 'HTTP/1.0'

            def do_GET(self):
                wanted = self.headers.get('Range')
                asked.append((self.path, wanted))
                if before is not None:
                    before(self)
                if redirects and self.path in redirects:
                    self.send_response(302)
                    self.send_header('Location', redirects[self.path])
                    self.send_header('Content-Length', '0')
                    self.end_headers()
                    return
                if self.path not in files:
                    self.send_error(404)
                    return
                body = files[self.path]
                start = 0
                if wanted and not ignore_range:
                    start = int(wanted.removeprefix('bytes=').removesuffix('-'))
                self.send_response(206 if start else 200)
                if start:
                    self.send_header('Content-Range', f'bytes {start}-{len(body) - 1}/{len(body)}')
                self.send_header('Content-Length', str(len(body) - start))
                self.end_headers()
                cuts = short.get(self.path)
                end = cuts.pop(0) if cuts else len(body)
                try:
                    self.wfile.write(body[start:end])
                except ConnectionError:
                    pass  # the fetch can cancel while the server is still writing
                if end != len(body):
                    self.close_connection = True

            def log_message(self, *args):
                pass

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.enterContext(mock.patch.object(self.engine, 'RETRY_PAUSE', 0))
        return f'http://127.0.0.1:{server.server_address[1]}', asked

    def test_failing_parallel_file_stops_other_downloads_and_keeps_its_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, archives = self._signed_download_channel(root, extra_files=6)
            cache = root / 'cache'
            first_wave = archives[:self.engine.FETCH_WORKERS]
            failed = first_wave[0]
            del files[failed]
            wave = threading.Barrier(self.engine.FETCH_WORKERS, timeout=5)
            release = threading.Event()
            released = []

            def before(handler):
                if handler.path in first_wave:
                    wave.wait()
                    if handler.path != failed:
                        release.wait(10)
                        released.append(handler.path)

            url, asked = self._serve_downloads(files, before=before, keep_alive=True)
            try:
                with self.assertRaisesRegex(urllib.error.HTTPError, 'HTTP Error 404: Not Found') as exc:
                    self.engine.fetch_online(base_url=url + '/', cache=cache, **paths)
                self.assertEqual(exc.exception.url, url + failed)
                self.assertEqual(released, [], 'the fetch stopped while the peers awaited headers')
                self.assertCountEqual([path for path, _ in asked],
                                      ['/InRelease', '/closure-manifest.json', *first_wave])
                self._kept_partial(root)
                self.assertFalse((cache / 'progress.json').exists())
            finally:
                release.set()

    def test_parallel_fetch_refuses_a_redirect(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, archives = self._signed_download_channel(root)
            files['/elsewhere'] = files[archives[0]]
            url, asked = self._serve_downloads(
                files, keep_alive=True, redirects={archives[0]: '/elsewhere'})
            with self.assertRaisesRegex(urllib.error.HTTPError, 'HTTP Error 302: Found'):
                self.engine.fetch_online(base_url=url + '/', cache=root / 'cache', **paths)
            self.assertNotIn(('/elsewhere', None), asked)

    def test_parallel_fetch_resumes_after_a_connection_drops_mid_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, archives = self._signed_download_channel(root)
            archive = archives[2]
            url, asked = self._serve_downloads(files, short={archive: [7]}, keep_alive=True)
            result = self.engine.fetch_online(base_url=url + '/', cache=root / 'cache', **paths)
            self.assertEqual((Path(result['path']) / archive[1:]).read_bytes(), files[archive])
            self.assertEqual([entry for entry in asked if entry[0] == archive],
                             [(archive, None), (archive, 'bytes=7-')])

    def test_archive_connection_retries_a_transient_error(self):
        body = b'the whole archive, every byte of it'
        errors = (socket.gaierror(socket.EAI_AGAIN, 'temporary DNS failure'),
                  ConnectionRefusedError(), ConnectionResetError(), TimeoutError())
        for error in errors:
            with self.subTest(error=type(error).__name__), tempfile.TemporaryDirectory() as tmp:
                dest = Path(tmp) / 'archive'
                stopped = threading.Event()
                opener = self.engine.DownloadConnections(stopped)
                self.addCleanup(opener.close)
                sock = mock.Mock(spec=socket.socket)
                sock.makefile.return_value = io.BytesIO(
                    f'HTTP/1.1 200 OK\r\nContent-Length: {len(body)}\r\n\r\n'.encode() + body)
                with (
                    mock.patch.object(socket, 'create_connection', side_effect=[error, sock]) as connect,
                    mock.patch.object(stopped, 'wait', return_value=False) as wait,
                ):
                    self.engine.http_stream_to_file(
                        'http://updates.invalid/archive', dest, len(body),
                        hashlib.sha256(body).hexdigest(), opener=opener, stopped=stopped)
                self.assertEqual(dest.read_bytes(), body)
                self.assertEqual(connect.call_count, 2)
                wait.assert_called_once_with(self.engine.RETRY_PAUSE)

    def test_archive_connection_stops_after_a_permanent_dns_error(self):
        error = socket.gaierror(socket.EAI_NONAME, 'host not found')
        stopped = threading.Event()
        opener = self.engine.DownloadConnections(stopped)
        self.addCleanup(opener.close)
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(socket, 'create_connection', side_effect=error) as connect,
            mock.patch.object(stopped, 'wait', return_value=False) as wait,
        ):
            dest = Path(tmp) / 'archive'
            with self.assertRaises(socket.gaierror) as caught:
                self.engine.http_stream_to_file(
                    'http://updates.invalid/archive', dest, 1, '0' * 64, opener=opener, stopped=stopped)
            self.assertIs(caught.exception, error)
            self.assertEqual(list(Path(tmp).iterdir()), [])
            self.assertEqual(connect.call_count, 1)
            wait.assert_not_called()

    def _download_cut_short(self, *, ignore_range):
        body = b'the whole archive, every byte of it'
        url, asked = self._serve_downloads({'/archive': body}, short={'/archive': [7]},
                                           ignore_range=ignore_range)
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / 'archive'
            chunks = []
            self.engine.http_stream_to_file(url + '/archive', dest, len(body),
                                            hashlib.sha256(body).hexdigest(), on_chunk=chunks.append)
            self.assertEqual(dest.read_bytes(), body)
            self.assertEqual(list(Path(tmp).iterdir()), [dest])
            self.assertEqual(sum(chunks), len(body))
        self.assertEqual(asked, [('/archive', None), ('/archive', 'bytes=7-')])

    def test_a_download_cut_short_resumes_with_a_range_request(self):
        self._download_cut_short(ignore_range=False)

    def test_a_server_that_ignores_range_starts_the_file_again(self):
        self._download_cut_short(ignore_range=True)

    def test_a_download_always_cut_short_fails_after_four_tries(self):
        body = b'the whole archive, every byte of it'
        url, asked = self._serve_downloads({'/archive': body}, short={'/archive': [7] * 4})
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / 'archive'
            with self.assertRaisesRegex(ValueError, 'cut short.*files are kept'):
                self.engine.http_stream_to_file(url + '/archive', dest, len(body),
                                                hashlib.sha256(body).hexdigest())
            self.assertFalse(dest.exists())
            self.assertEqual((Path(tmp) / 'archive.part').read_bytes(), body[:7])
        self.assertEqual(asked, [('/archive', None)] + [('/archive', 'bytes=7-')] * 3)

    def test_a_tls_connection_closed_early_is_retried(self):
        import ssl
        body = b'the whole archive, every byte of it'
        url, asked = self._serve_downloads({'/archive': body})
        download = self.engine._stream_download
        calls = []

        def drop_first(*args):
            calls.append(args[2])
            if len(calls) == 1:
                raise ssl.SSLEOFError(8, 'EOF occurred in violation of protocol')
            return download(*args)

        with tempfile.TemporaryDirectory() as tmp,                 mock.patch.object(self.engine, '_stream_download', side_effect=drop_first):
            dest = Path(tmp) / 'archive'
            self.engine.http_stream_to_file(url + '/archive', dest, len(body),
                                            hashlib.sha256(body).hexdigest())
            self.assertEqual(dest.read_bytes(), body)
        self.assertEqual(len(calls), 2)

    def test_a_second_fetch_while_one_runs_is_refused(self):
        import fcntl
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, _ = self._signed_download_channel(root)
            url, asked = self._serve_downloads(files)
            cache = root / 'cache'
            cache.mkdir()
            (cache / 'progress.json').write_text('{"step": "download"}')
            with open(cache / self.engine.FETCH_LOCK_NAME, 'w',
                      opener=lambda path, flags: os.open(path, flags, 0o600)) as held:
                fcntl.flock(held, fcntl.LOCK_EX)
                with self.assertRaisesRegex(ValueError, 'already being downloaded'):
                    self.engine.fetch_online(**{**paths, 'base_url': url + '/', 'cache': cache})
            self.assertEqual(asked, [], 'nothing was downloaded')
            self.assertTrue((cache / 'progress.json').exists(), "the running fetch's progress stays")

    def test_a_404_is_not_retried(self):
        url, asked = self._serve_downloads({})
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(urllib.error.HTTPError) as caught:
                self.engine.http_stream_to_file(url + '/archive', Path(tmp) / 'archive', 1, '0' * 64)
            self.assertEqual(caught.exception.code, 404)
        self.assertEqual(asked, [('/archive', None)])

    def _signed_download_channel(self, root, **fixture):
        bundle, paths, _ = self._online_bundle(root, None, **fixture)
        manifest = json.loads((bundle / 'closure-manifest.json').read_bytes())
        archives = ['/' + item['path'] for item in manifest['cache_files']]
        files = {'/' + p.relative_to(bundle).as_posix(): p.read_bytes()
                 for p in bundle.rglob('*') if p.is_file()}
        return paths, files, archives

    def _fetch_twice(self, *, change_kept_file):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, archives = self._signed_download_channel(root)
            archive = archives[2]
            verified = {name[1:]: threading.Event() for name in archives[:2]}

            def before(handler):
                if handler.path == archive:
                    for ready in verified.values():
                        self.assertTrue(ready.wait(5))

            url, asked = self._serve_downloads(files, short={archive: [7] * 4}, before=before)
            cache = root / 'cache'
            paths.update(base_url=url + '/', cache=cache)
            download = self.engine.http_stream_to_file

            def record_verified(file_url, *args, **kwargs):
                download(file_url, *args, **kwargs)
                if ready := verified.get(file_url.removeprefix(url + '/')):
                    ready.set()

            with mock.patch.object(self.engine, 'http_stream_to_file', side_effect=record_verified):
                with self.assertRaisesRegex(ValueError, 'files are kept'):
                    self.engine.fetch_online(**paths)
            partial = self._kept_partial(root)
            for name in archives[:2]:
                self.assertEqual((partial / name[1:]).read_bytes(), files[name])
            self.assertEqual((partial / (archive[1:] + '.part')).read_bytes(), files[archive][:7])
            if change_kept_file:
                kept = partial / archives[0][1:]
                data = kept.read_bytes()
                kept.write_bytes(bytes([data[0] ^ 1]) + data[1:])

            progress = []
            def read_progress(current, step, force=False):
                if step == 'download':
                    progress.append((current.done, current.total))
                return write(current, step, force=force)

            asked.clear()
            write = self.engine.UpdateProgress.write
            with mock.patch.object(self.engine, 'require_free_space', wraps=self.engine.require_free_space) as space, \
                    mock.patch.object(self.engine.UpdateProgress, 'write', read_progress):
                result = self.engine.fetch_online(**paths)
            remaining = len(files[archive]) - 7
            needed = ['/InRelease', '/closure-manifest.json', archive]
            if change_kept_file:
                remaining += len(files[archives[0]])
                needed.append(archives[0])
            self.assertEqual(Counter(path for path, _ in asked), Counter(needed))
            self.assertIn((archive, 'bytes=7-'), asked)
            space.assert_called_once_with(cache, remaining)
            total = sum(len(files[path]) for path in archives)
            self.assertEqual(progress[0], (total - remaining, total))
            self.assertFalse(partial.exists())
            for name in archives:
                self.assertEqual((Path(result['path']) / name[1:]).read_bytes(), files[name])

    def test_a_second_fetch_reuses_files_already_verified(self):
        self._fetch_twice(change_kept_file=False)

    def test_a_kept_file_that_was_changed_is_fetched_again(self):
        self._fetch_twice(change_kept_file=True)

    def test_a_partial_folder_for_another_release_is_removed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, archives = self._signed_download_channel(root)
            url, _ = self._serve_downloads(files, short={archives[2]: [7] * 4})
            stale = root / 'cache/.partial-0000000000000000'
            stale.mkdir(parents=True)
            (stale / 'archive.part').write_bytes(b'incomplete')
            with self.assertRaisesRegex(ValueError, 'files are kept'):
                self.engine.fetch_online(base_url=url + '/', cache=stale.parent, **paths)
            self.assertFalse(stale.exists())
            self._kept_partial(root)

    def test_the_partial_folder_must_not_be_a_symlink(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths, files, _ = self._signed_download_channel(root)
            url, asked = self._serve_downloads(files)
            digest = hashlib.sha256(files['/InRelease']).hexdigest()[:16]
            cache = root / 'cache'
            cache.mkdir()
            elsewhere = root / 'elsewhere'
            elsewhere.mkdir()
            partial = cache / ('.partial-' + digest)
            partial.symlink_to(elsewhere, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, 'root-owned directory'):
                self.engine.fetch_online(base_url=url + '/', cache=cache, **paths)
            self.assertTrue(partial.is_symlink())
            self.assertEqual(list(elsewhere.iterdir()), [])
            self.assertEqual(asked, [('/InRelease', None), ('/closure-manifest.json', None)])

    def test_ci_accepts_a_signed_delta_without_a_nix_store(self):
        """The Pages workflow checks a release's delta bundle on a runner with no Nix store;
        the release it updates from only has to exist on the machines being updated."""
        import tarfile
        publish = load_nixos_publisher()
        with tempfile.TemporaryDirectory(prefix='wros-nixos-publish-') as tmp:
            root = Path(tmp)
            baseline = '/nix/store/abcdfghijklmnpqrsvwxyz0123456789-nixos-system-unnamed-0.1.0-rc14'
            now = datetime.now(timezone.utc) - timedelta(minutes=2)
            for name, tamper, orphan in (('good', False, False), ('bad', True, False),
                                         ('orphan', False, True)):
                work = root / name
                work.mkdir()
                bundle, keyring, signers, _ = self._make_signed_bundle(
                    work, version='0.1.0~rc15', moment=now, baseline=baseline, tamper_nar=tamper,
                    orphan_narinfo=orphan)
                tar = work / 'wros-nixos-updates.tar'
                with tarfile.open(tar, 'w') as archive:
                    for item in sorted(bundle.rglob('*')):
                        archive.add(item, arcname=item.relative_to(bundle).as_posix(), recursive=False)
                check = lambda: publish.check_bundle(tar, work / 'site/nixos-updates', '0.1.0~rc15',
                                                     keyring=keyring, pin=signers)
                if tamper:
                    with self.assertRaisesRegex(ValueError, 'SHA-256'):
                        check()
                elif orphan:
                    with self.assertRaisesRegex(ValueError, 'archive the bundle lacks'):
                        check()
                else:
                    self.assertEqual(check()['version'], '0.1.0~rc15')
                    self.assertTrue((work / 'site/nixos-updates/InRelease').is_file())

    def test_ci_counts_whole_days_until_channel_expiry(self):
        publish = load_nixos_publisher()
        now = datetime(2026, 11, 19, 12, tzinfo=timezone.utc)
        with tempfile.TemporaryDirectory() as tmp:
            inrelease = Path(tmp) / 'InRelease'
            for remaining, expected in ((timedelta(days=10), 10),
                                        (timedelta(days=10, seconds=-1), 9),
                                        (timedelta(seconds=-1), -1)):
                with self.subTest(remaining=remaining):
                    until = now + remaining
                    header = format_datetime(until, usegmt=True).replace('GMT', 'UTC')
                    inrelease.write_text(
                        '-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nOrigin: WrOS\n'
                        f'Valid-Until: {header}\n-----BEGIN PGP SIGNATURE-----\n',
                        encoding='utf-8')
                    self.assertEqual(publish.channel_expiry(inrelease, now=now),
                                     (expected, until.date().isoformat()))

    def test_ci_rejects_missing_or_malformed_channel_expiry(self):
        publish = load_nixos_publisher()
        with tempfile.TemporaryDirectory() as tmp:
            inrelease = Path(tmp) / 'InRelease'
            for header, error in (('', 'missing'), ('Valid-Until: not a date\n', 'malformed')):
                with self.subTest(error=error):
                    inrelease.write_text(f'Origin: WrOS\n{header}', encoding='utf-8')
                    with self.assertRaisesRegex(ValueError, f'{error} Valid-Until'):
                        publish.channel_expiry(inrelease)

    def test_downgrade_and_equal_version_refused_on_fresh_install(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-ver-') as tmp:
            root = Path(tmp)
            ver_file = root / 'version'
            ver_file.write_text('0.1.0~rc14\n', encoding='utf-8')
            cur_sys = root / 'current-system'
            store_dir = root / 'nix/store'
            store_dir.mkdir(parents=True)

            # Equal version refused
            eq_root = root / 'eq'
            eq_root.mkdir()
            b_eq, kr, sig, moment = self._make_signed_bundle(eq_root, version='0.1.0~rc14')
            with self.assertRaisesRegex(ValueError, 'already installed'):
                self.engine.verify_bundle(
                    b_eq, keyring=kr, signers=sig, now=moment + timedelta(minutes=1),
                    version_file=ver_file, current_system=cur_sys, store_dir=store_dir)

            # Older version (downgrade) refused on fresh install without replay.json
            old_root = root / 'old'
            old_root.mkdir()
            b_old, kr2, sig2, moment2 = self._make_signed_bundle(old_root, version='0.1.0~rc13')
            with self.assertRaisesRegex(ValueError, 'downgrade from 0.1.0~rc14 to 0.1.0~rc13 refused'):
                self.engine.verify_bundle(
                    b_old, keyring=kr2, signers=sig2, now=moment2 + timedelta(minutes=1),
                    version_file=ver_file, current_system=cur_sys, store_dir=store_dir)

    def _refuses_their_bundle(self, message, *, keyring_of):
        """Review and stage, with our pins, an update that someone else signed.

        `keyring_of` picks whose keyring the laptop has. The same bundle passes with its own
        keyring and pins, so only the signature can be what stops it.
        """
        with tempfile.TemporaryDirectory(prefix='wros-wrong-key-') as tmp:
            root = Path(tmp)
            signed = {}
            for name in ('ours', 'theirs'):
                (root / name).mkdir()
                signed[name] = self._make_signed_bundle(root / name)
            bundle, their_keyring, their_signers, moment = signed['theirs']
            our_signers = signed['ours'][2]
            state_dir, trigger = root / 'state', root / 'system-update'
            store_dir = root / 'nix/store'
            store_dir.mkdir(parents=True)
            version_file = root / 'version'
            version_file.write_text('0.1.0~rc13\n', encoding='utf-8')
            common = dict(state_dir=state_dir, now=moment + timedelta(minutes=1), version_file=version_file,
                          current_system=root / 'current-system', store_dir=store_dir)
            staging = dict(trigger_path=trigger, allowed_prefixes=(str(root),), gcroots_dir=root / 'gcroots')

            accepted = self.engine.review_bundle(
                bundle, keyring=their_keyring, signers=their_signers, **common)
            self.assertEqual(accepted['status'], 'reviewed')

            wrong = dict(keyring=signed[keyring_of][1], signers=our_signers)
            with self.subTest('review'), self.assertRaisesRegex(ValueError, message):
                self.engine.review_bundle(bundle, **wrong, **common)
            with self.subTest('stage'), self.assertRaisesRegex(ValueError, message):
                self.engine.stage_update(bundle, accepted['review_id'], **wrong, **common, **staging)
            self.assertFalse(os.path.lexists(trigger))
            self.assertEqual(list(state_dir.glob('staged*')), [])

            # The control: nothing else about this bundle or this laptop stops it being staged.
            staged = self.engine.stage_update(
                bundle, accepted['review_id'], keyring=their_keyring, signers=their_signers,
                **common, **staging)
            self.assertEqual(staged['status'], 'staged')

    def test_a_bundle_signed_by_an_unknown_key_is_refused(self):
        self._refuses_their_bundle('GPG signature verification failed for update bundle', keyring_of='ours')

    def test_a_known_key_that_is_not_pinned_is_refused(self):
        self._refuses_their_bundle('update signature is not from a pinned WrOS signing key', keyring_of='theirs')

    def test_nar_hash_checked_before_import_and_stage_apply_rollback_gc(self):
        self._two_signed_versions(expired=False)

    def test_signed_fallback_after_expiry(self):
        self._two_signed_versions(expired=True)

    def _two_signed_versions(self, *, expired):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-upd-') as tmp:
            root = Path(tmp)
            bad_root = root / 'bad'
            bad_root.mkdir()
            bad_bundle, bad_kr, bad_sig, moment = self._make_signed_bundle(bad_root, tamper_nar=True)
            with self.assertRaisesRegex(ValueError, 'failed SHA-256 or size check'):
                self.engine.verify_bundle(
                    bad_bundle, keyring=bad_kr, signers=bad_sig, now=moment + timedelta(minutes=1),
                    version_file=root / 'nonexistent')

            # Valid bundle v1 -> stage -> apply -> v2 -> stage -> apply -> healthy GC -> rollback to v1
            v1_root = root / 'v1'
            v1_root.mkdir()
            top1 = '/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc13'
            b1, kr, sig, t1 = self._make_signed_bundle(
                v1_root, version='0.1.0~rc13', toplevel=top1,
                moment=datetime(2026, 11, 14, 10, 0, tzinfo=timezone.utc))

            state_dir = root / 'state'
            trigger = root / 'system-update'
            store_dir = root / 'nix/store'
            store_dir.mkdir(parents=True)
            gcroots = root / 'gcroots'
            profile = root / 'profile'
            ver_file = root / 'version'
            ver_file.write_text('0.1.0~rc12\n', encoding='utf-8')
            cur_sys = root / 'current-system'

            rev1 = self.engine.review_bundle(
                b1, keyring=kr, signers=sig, state_dir=state_dir,
                now=t1 + timedelta(minutes=1), version_file=ver_file,
                current_system=cur_sys, store_dir=store_dir)
            self.assertEqual(rev1['status'], 'reviewed')
            self.assertEqual(rev1['packages'][0]['to_version'], '0.1.0~rc13')

            staged1 = self.engine.stage_update(
                b1, rev1['review_id'], keyring=kr, signers=sig, state_dir=state_dir,
                trigger_path=trigger, now=t1 + timedelta(minutes=2),
                allowed_prefixes=(str(root),), version_file=ver_file,
                current_system=cur_sys, store_dir=store_dir, gcroots_dir=gcroots)
            self.assertEqual(staged1['status'], 'staged')
            self.assertEqual(os.readlink(gcroots / 'staged'), top1)

            commands = []
            def fake_runner(cmd):
                commands.append(cmd)
                if len(cmd) >= 4 and cmd[0] == 'nix' and 'copy' in cmd:
                    # The engine copies the staged paths, not a closure: --no-recursive.
                    self.assertIn('--no-recursive', cmd)
                    for arg in cmd:
                        if arg.startswith('/nix/store/'):
                            (store_dir / Path(arg).name).mkdir(parents=True, exist_ok=True)
                return subprocess.CompletedProcess(cmd, 0, b'', b'')

            apply_progress = state_dir / 'public/apply-progress.json'
            steps = []
            write = self.engine.UpdateProgress.write

            def record(progress, step, force=False):
                write(progress, step, force=force)
                steps.append(json.loads(apply_progress.read_bytes())['step'])

            with mock.patch.object(self.engine.UpdateProgress, 'write', record):
                applied1 = self.engine.execute_offline_boot_transaction(
                    state_dir=state_dir, trigger_path=trigger, keyring=kr, signers=sig,
                    store_dir=store_dir, profile=profile, current_system=cur_sys,
                    gcroots_dir=gcroots, runner=fake_runner, now=t1 + timedelta(minutes=5))
            self.assertEqual(applied1['status'], 'completed')
            self.assertEqual(steps, ['verify', 'unpack', 'boot'])
            self.assertFalse(apply_progress.exists())
            # Verify staged/cache was removed before keeping installed/ so no NAR duplicates remain (U4)
            self.assertFalse((state_dir / 'installed/cache').exists())
            ver_file.write_text('0.1.0~rc13\n', encoding='utf-8')

            # Stage and apply v2 (0.1.0~rc14)
            v2_root = root / 'v2'
            v2_root.mkdir()
            top2 = '/nix/store/1123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc14'
            b2, kr2, sig2, t2 = self._make_signed_bundle(
                v2_root, version='0.1.0~rc14', toplevel=top2,
                moment=datetime(2026, 11, 14, 12, 0, tzinfo=timezone.utc))
            rev2 = self.engine.review_bundle(
                b2, keyring=kr2, signers=sig2, state_dir=state_dir,
                now=t2 + timedelta(minutes=1), version_file=ver_file,
                current_system=cur_sys, store_dir=store_dir)
            self.engine.stage_update(
                b2, rev2['review_id'], keyring=kr2, signers=sig2, state_dir=state_dir,
                trigger_path=trigger, now=t2 + timedelta(minutes=2),
                allowed_prefixes=(str(root),), version_file=ver_file,
                current_system=cur_sys, store_dir=store_dir, gcroots_dir=gcroots)
            self.engine.execute_offline_boot_transaction(
                state_dir=state_dir, trigger_path=trigger, keyring=kr2, signers=sig2,
                store_dir=store_dir, profile=profile, current_system=cur_sys,
                gcroots_dir=gcroots, runner=fake_runner, now=t2 + timedelta(minutes=5))
            ver_file.write_text('0.1.0~rc14\n', encoding='utf-8')
            self.assertEqual(os.readlink(gcroots / 'previous'), top1)
            self.assertFalse((state_dir / 'previous/cache').exists())

            if expired:
                when = t2 + timedelta(days=35)
                args = dict(keyring=kr, signers=sig, state_dir=state_dir, trigger_path=trigger,
                            version_file=ver_file, current_system=cur_sys, store_dir=store_dir,
                            gcroots_dir=gcroots, profile=profile)
                store = self.engine.Store(state_dir)
                floor = store.last_applied()
                self.engine.stage_rollback(**args, now=when)
                with self.assertRaisesRegex(ValueError, 'older than 30'):
                    self.engine.apply_staged_transaction(**args, runner=fake_runner, now=when + timedelta(days=31))
                self.engine.stage_rollback(**args, now=when)
                prev = store.previous / 'manifest.json'
                original = prev.read_bytes()
                self.engine.json_write(prev, json.loads(original) | {'transaction_id': 'f' * 32})
                with self.assertRaises(ValueError):
                    self.engine.apply_staged_transaction(**args, runner=fake_runner, now=when)
                prev.write_bytes(original)
                self.engine.stage_rollback(**args, now=when)
                atomic_write, said = self.engine.atomic_write, io.StringIO()

                def full(path, *rest, **kwargs):
                    if path == store.installed / 'manifest.json':
                        raise OSError(28, 'No space left on device')
                    return atomic_write(path, *rest, **kwargs)

                with mock.patch.object(self.engine, 'atomic_write', full), contextlib.redirect_stderr(said):
                    result = self.engine.apply_staged_transaction(**args, runner=fake_runner, now=when)
                self.assertIn(self.engine.ORIGINAL_MANIFEST, said.getvalue())
                self.assertEqual(result['toplevel'], top1)
                self.assertEqual(store.last_applied(), floor)
                # Stopped before its own manifest was back: the next start sees to that.
                self.assertNotEqual((store.installed / 'manifest.json').read_bytes(), original)
                self.engine.reconcile(**args, runner=fake_runner, now=when)
                self.assertFalse((store.installed / self.engine.ORIGINAL_MANIFEST).exists())
                self.assertEqual((store.installed / 'manifest.json').read_bytes(), original)

                # After another update it can be gone back to again.
                ver_file.write_text('0.1.0~rc13\n', encoding='utf-8')
                v3_root = root / 'v3'
                v3_root.mkdir()
                t3 = when + timedelta(days=1)
                b3, kr3, sig3, _ = self._make_signed_bundle(
                    v3_root, version='0.1.0~rc15', moment=t3,
                    toplevel='/nix/store/2123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc15')
                signed = args | dict(keyring=kr3, signers=sig3)
                review = self.engine.review_bundle(b3, **{k: v for k, v in signed.items() if k in (
                    'keyring', 'signers', 'state_dir', 'version_file', 'current_system', 'store_dir')},
                    now=t3 + timedelta(minutes=1))
                self.engine.stage_update(
                    b3, review['review_id'], allowed_prefixes=(str(root),), now=t3 + timedelta(minutes=2),
                    **{k: v for k, v in signed.items() if k != 'profile'})
                self.engine.apply_staged_transaction(**signed, runner=fake_runner, now=t3 + timedelta(minutes=5))
                ver_file.write_text('0.1.0~rc15\n', encoding='utf-8')
                self.assertEqual((store.previous / 'manifest.json').read_bytes(), original)
                # Even if it was never put back before that update.
                (store.previous / self.engine.ORIGINAL_MANIFEST).write_bytes(original)
                self.engine.json_write(prev, json.loads(original) | {
                    'rollback': True, 'transaction_id': 'e' * 32, 'recorded_at_utc': when.isoformat()})
                self.engine.stage_rollback(**args, now=t3 + timedelta(minutes=6))
                self.assertEqual(prev.read_bytes(), original)
                result = self.engine.apply_staged_transaction(
                    **args, runner=fake_runner, now=t3 + timedelta(minutes=7))
                self.assertEqual(result['toplevel'], top1)
                return

            # Stage rollback to v1 (signed with kr/sig)
            rb = self.engine.stage_rollback(
                keyring=kr, signers=sig, state_dir=state_dir, trigger_path=trigger,
                now=t2 + timedelta(minutes=10), version_file=ver_file,
                current_system=cur_sys, store_dir=store_dir, gcroots_dir=gcroots, profile=profile)
            self.assertTrue(rb['rollback'])
            self.assertEqual(rb['toplevel'], top1)

    def _rc36_generations(self, root):
        profile = root / 'system'
        tops = {}
        for number in (1, 2):
            top = f'/nix/store/{number}123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-rc{number}'
            tops[number] = top
            etc = root / 'store' / Path(top).name / 'etc/wros'
            etc.mkdir(parents=True)
            (etc / 'version').write_text(f'0.1.0~rc{number}\n')
            (root / f'system-{number}-link').symlink_to(top)
        profile.symlink_to('system-2-link')
        (root / 'version').write_text('0.1.0~rc2\n')
        (root / 'current').symlink_to(tops[2])
        args = dict(profile=profile, trigger_path=root / 'trigger', state_dir=root / 'state',
                    current_system=root / 'current', store_dir=root / 'store',
                    version_file=root / 'version', gcroots_dir=root / 'roots')
        store = self.engine.Store(args['state_dir'])
        with store.exclusive():
            self.engine.start_probation(store, 'a' * 32)
        return args, store, tops

    def test_rc36_maj_d_001(self):
        for stop in ('mkdir', 'trigger', 'publish', 'foreign'):
            with self.subTest(stop=stop), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                args, store, _ = self._rc36_generations(root)
                trigger = args['trigger_path']
                self.engine.json_write(store.probation_path, self.engine.read_probation(store) |
                                       {'failed_logins': 1, 'started_boot': 'earlier'})
                mkdir, symlink = Path.mkdir, os.symlink

                def make_dir(path, *a, **kw):
                    if path.name.endswith('.partial'):
                        raise OSError(28, 'full')
                    return mkdir(path, *a, **kw)

                def make_link(source, dest, *a, **kw):
                    if Path(dest) == trigger:
                        raise OSError(28, 'full')
                    return symlink(source, dest, *a, **kw)

                if stop == 'foreign':
                    trigger.symlink_to(root / 'foreign')
                    with self.assertRaises(ValueError):
                        self.engine.reconcile(**args)
                    self.assertEqual(trigger.readlink(), root / 'foreign')
                    trigger.unlink()
                else:
                    failure = {'mkdir': mock.patch.object(Path, 'mkdir', make_dir),
                               'trigger': mock.patch.object(os, 'symlink', make_link),
                               'publish': mock.patch.object(type(store), 'publish', side_effect=OSError('full'))}
                    with failure[stop], self.assertRaises(OSError):
                        self.engine.reconcile(**args)
                self.assertEqual(self.engine.read_probation(store)['failed_logins'], 2)
                self.assertEqual(self.engine.reconcile(**args)['status'], 'going-back')
                self.assertFalse(self.engine.read_public_status(store.dir)['probation'])
                self.assertTrue(self.engine.owned_trigger(trigger, store.staged))
                self.assertIsNone(self.engine.read_probation(store))
                with mock.patch.object(self.engine, 'clear_or_report') as clear:
                    self.engine.reconcile(**args)
                clear.assert_not_called()  # the version that failed can be tried again offline
                self.assertTrue(self.engine.going_back_by_itself(store))
                self.assertIsNotNone(self.engine.version_on_probation(store, '0.1.0~rc2'))
                self.assertEqual(sum(r['state'] == 'staged' for r in store.records()), 1)

    def test_rc36_maj_d_002(self):
        for fail_repair in (False, True):
            with self.subTest(fail_repair=fail_repair), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                args, store, tops = self._rc36_generations(root)
                self.engine.stage_rollback(**args)
                profile, grub = args['profile'], root / 'grub.cfg'
                commands = []

                def run(cmd):
                    commands.append(cmd)
                    if '--switch-generation' in cmd:
                        profile.unlink()
                        profile.symlink_to(f'system-{cmd[-1]}-link')
                    elif cmd[-1] == 'boot':
                        if cmd[0].startswith(tops[1]):
                            return subprocess.CompletedProcess(cmd, 1, '', 'boot failed')
                        grub.write_text('broken' if fail_repair else tops[2])
                    return subprocess.CompletedProcess(cmd, 0, '', '')

                with self.assertRaisesRegex(ValueError, 'boot'):
                    self.engine.apply_staged_transaction(**args, runner=run, grub_cfg=grub)
                self.assertEqual(self.engine.system_generations(profile), (tops, 2))
                self.assertFalse(any('--delete-generations' in cmd for cmd in commands))
                failure = store.records()[-1]
                self.assertEqual(failure['state'], 'failed')
                if fail_repair:
                    self.assertTrue(failure.get('cleanup_errors'))
                else:
                    self.assertIn(tops[2], grub.read_text())
                    self.assertTrue(self.engine.stage_rollback(**args)['rollback'])

    def test_installed_downloads_are_cleared_once_the_version_is_ready(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args, store, tops = self._rc36_generations(root)
            cache = root / 'online'
            cache.mkdir()

            def download(name, version):
                folder = cache / name
                (folder / 'cache').mkdir(parents=True)
                if version:
                    (folder / 'closure-manifest.json').write_text(json.dumps({'version': version}))
                return folder

            older = download('a' * 16, '0.1.0~rc1')
            running = download('b' * 16, '0.1.0~rc2')
            damaged = download('c' * 16, None)
            waiting = download('d' * 16, '0.1.0~rc3')
            partial = download('.partial-' + 'e' * 16, None)
            other = download('keep-me', None)
            outside = root / 'outside'
            outside.mkdir()
            (outside / 'file').write_text('safe')
            link = cache / ('f' * 16)
            link.symlink_to(outside)
            shared = download('9' * 16, '0.1.0~rc1')
            shared.chmod(0o777)  # anyone could have put anything in it

            def ready(what='ready'):
                with mock.patch.object(self.engine, 'current_toplevel', return_value=tops[2]):
                    return self.engine.report_health(what, download_cache=cache, state_dir=store.dir,
                        profile=args['profile'], version_file=args['version_file'],
                        current_system=args['current_system'], gcroots_dir=args['gcroots_dir'],
                        trigger_path=args['trigger_path'],
                        runner=lambda cmd: subprocess.CompletedProcess(cmd, 0, '', ''))

            ready('started')
            self.assertTrue(running.exists())  # not proved yet
            lock = self.engine.open_fetch_lock(cache)
            self.engine.clear_installed_downloads(cache=cache, version_file=args['version_file'],
                                                  current_system=args['current_system'])
            self.assertTrue(older.exists())  # a download is running
            os.close(lock)
            self.assertEqual(ready()['status'], 'ready')
            for gone in (older, running, damaged):
                self.assertFalse(gone.exists(), gone)
            for kept in (waiting, partial, other, link, shared, outside / 'file'):
                self.assertTrue(kept.exists(), kept)

            # One that couldn't be cleared then goes at the next start, but not while a version is
            # still proving itself.
            missed = download('b' * 16, '0.1.0~rc2')

            def start():
                return self.engine.reconcile(
                    state_dir=store.dir, trigger_path=args['trigger_path'], profile=args['profile'],
                    version_file=args['version_file'], current_system=args['current_system'],
                    gcroots_dir=args['gcroots_dir'], download_cache=cache,
                    runner=lambda cmd: subprocess.CompletedProcess(cmd, 0, '', ''))

            with mock.patch.object(self.engine, 'read_probation', return_value={'failed_logins': 0}):
                start()
            self.assertTrue(missed.exists())
            store.probation_path.unlink(missing_ok=True)
            self.assertEqual(start()['status'], 'idle')
            self.assertFalse(missed.exists())
            self.assertTrue(waiting.exists())

    def test_a_new_fetch_clears_the_downloads_it_replaces(self):
        with tempfile.TemporaryDirectory(prefix='wros-firmware-fetch-') as tmp:
            got, paths, online, cache, *_ = self._firmware_update(Path(tmp))
            replaced = cache / ('0' * 16)
            replaced.mkdir()
            unrelated = cache / 'keep-me'
            unrelated.mkdir()
            again = self.engine.fetch_online(cache=cache, **online, **paths)
            self.assertEqual(again['path'], got['path'])
            self.assertTrue(Path(got['path']).is_dir())
            self.assertFalse(replaced.exists())
            self.assertTrue(unrelated.exists())

            # One newer than what the channel offers now isn't replaced by it.
            newer = cache / ('1' * 16)
            newer.mkdir()
            (newer / 'closure-manifest.json').write_text(json.dumps({'version': '99.0.0'}))
            self.engine.fetch_online(cache=cache, **online, **paths)
            self.assertTrue(newer.exists())
            shutil.rmtree(newer)

            # An earlier update that isn't installed stays until this one is ready.
            def waiting():
                replaced.mkdir()
                (replaced / 'closure-manifest.json').write_text(json.dumps({'version': '0.1.0~rc13'}))

            # The installed one's goes at once, but not while that version is still proving itself.
            state = Path(tmp) / 'probation-state'
            state.mkdir()
            running = Path(tmp) / 'running-version'
            running.write_text('0.1.0~rc1')
            for proving in (True, False):
                (state / 'probation.json').write_text('{}') if proving else (state / 'probation.json').unlink()
                replaced.mkdir(exist_ok=True)
                (replaced / 'closure-manifest.json').write_text(json.dumps({'version': '0.1.0~rc1'}))
                with mock.patch.object(self.engine, '_fetch_files', side_effect=OSError('no network')), \
                        self.assertRaises(OSError):
                    self.engine.fetch_online(
                        cache=cache, **online, **{**paths, 'state_dir': state, 'version_file': running})
                self.assertEqual(replaced.exists(), proving)
            # That is the installed one, whichever the writer has started.
            store = self.engine.Store(state)
            (state / 'probation.json').write_text('{}')
            self.assertEqual(self.engine.version_on_probation(store, '0.1.0~rc1'), '0.1.0~rc1')
            store.installed.mkdir()
            (store.installed / 'manifest.json').write_text(json.dumps({'wros_version': '0.1.0~rc2'}))
            self.assertEqual(self.engine.version_on_probation(store, '0.1.0~rc1'), '0.1.0~rc2')
            shutil.rmtree(store.installed)
            (state / 'probation.json').unlink()
            self.assertIsNone(self.engine.version_on_probation(store, '0.1.0~rc1'))
            # Not even to make room.
            (state / 'probation.json').write_text('{}')
            replaced.mkdir(exist_ok=True)
            (replaced / 'closure-manifest.json').write_text(json.dumps({'version': '0.1.0~rc1'}))
            for proving in ('0.1.0~rc1', None):
                with mock.patch.object(self.engine, 'require_free_space', side_effect=ValueError('full')), \
                        mock.patch.object(self.engine.os, 'statvfs',
                                          return_value=mock.Mock(f_bavail=1 << 40, f_frsize=1)), \
                        self.assertRaisesRegex(ValueError, 'full'):
                    self.engine.make_room(cache, 1, '0.1.0~rc2', Path(got['path']), proving)
                self.assertEqual(replaced.exists(), proving is not None)
            # Nor does a newer one that arrives meanwhile clear it.
            for proving in (True, False):
                (state / 'probation.json').write_text('{}') if proving else (state / 'probation.json').unlink()
                replaced.mkdir(exist_ok=True)
                (replaced / 'closure-manifest.json').write_text(json.dumps({'version': '0.1.0~rc1'}))
                self.engine.fetch_online(
                    cache=cache, **online, **{**paths, 'state_dir': state, 'version_file': running})
                self.assertEqual(replaced.exists(), proving)

            waiting()
            with mock.patch.object(self.engine, '_fetch_files', side_effect=OSError('no network')), \
                    self.assertRaises(OSError):
                self.engine.fetch_online(cache=cache, **online, **paths)
            self.assertTrue(replaced.exists())
            self.assertEqual(self.engine.fetch_online(cache=cache, **online, **paths)['path'], got['path'])
            self.assertFalse(replaced.exists())

            # Without room for both, it goes before the download rather than blocking every update.
            waiting()
            real, room = self.engine.require_free_space, []

            def tight(target, needed):
                room.append(replaced.exists())
                if replaced.exists():
                    self.engine.fail('not enough free disk space')
                return real(target, needed)

            with mock.patch.object(self.engine, 'require_free_space', tight):
                self.engine.fetch_online(cache=cache, **online, **paths)
            self.assertEqual(room, [True, False])
            waiting()
            (replaced / 'closure-manifest.json').write_text(json.dumps({'version': '99.0.0'}))
            room.clear()
            with mock.patch.object(self.engine, 'require_free_space', tight):
                self.engine.fetch_online(cache=cache, **online, **paths)
            self.assertEqual(room, [True, True, False])
            # Neither goes if that wouldn't be enough.
            for version in ('0.1.0~rc13', '99.0.0'):
                waiting()
                (replaced / 'closure-manifest.json').write_text(json.dumps({'version': version}))
                full = mock.Mock(f_bavail=0, f_frsize=4096)
                with mock.patch.object(self.engine.os, 'statvfs', return_value=full), \
                        self.assertRaisesRegex(ValueError, 'not enough free disk space'):
                    self.engine.fetch_online(cache=cache, **online, **paths)
                self.assertTrue(replaced.exists())
                shutil.rmtree(replaced)
            # One that can't be removed doesn't stop the update.
            waiting()
            real_rmtree = shutil.rmtree

            def stubborn(path, *args, **kwargs):
                if Path(path) == replaced:
                    raise OSError(5, 'Input/output error')
                return real_rmtree(path, *args, **kwargs)

            with mock.patch.object(self.engine.shutil, 'rmtree', stubborn):
                again = self.engine.fetch_online(cache=cache, **online, **paths)
            self.assertEqual((again['status'], replaced.exists()), ('fetched', True))
            shutil.rmtree(replaced)

            # Nothing is taken from under staging, and no fetch starts.
            waiting()
            paths['version_file'].write_text('0.1.0~rc13\n')  # so that it could be cleared
            with self.engine.bundle_in_use(got['path'], cache):
                with self.assertRaisesRegex(ValueError, 'being downloaded or installed'):
                    self.engine.fetch_online(cache=cache, **online, **paths)
                self.engine.clear_installed_downloads(
                    cache=cache, version_file=paths['version_file'], current_system=paths['current_system'])
                self.assertTrue(replaced.exists())
                self.assertTrue(Path(got['path'], 'closure-manifest.json').is_file())
                # Staging doesn't wait for ever either, and one from a stick needs no lock.
                with mock.patch.object(self.engine, 'BUNDLE_WAIT', 1), \
                        self.assertRaisesRegex(ValueError, 'being downloaded right now'), \
                        self.engine.bundle_in_use(replaced, cache):
                    pass
                with self.engine.bundle_in_use(Path(tmp) / 'stick/update', cache):
                    pass
            self.engine.clear_installed_downloads(
                cache=cache, version_file=paths['version_file'], current_system=paths['current_system'])
            self.assertFalse(replaced.exists())

            # Nobody else can hold the lock, or needs to let go of the one an older WrOS made.
            self.assertEqual((cache / self.engine.FETCH_LOCK_NAME).stat().st_mode & 0o777, 0o600)
            old = os.open(cache / '.fetch.lock', os.O_RDWR | os.O_CREAT, 0o644)
            self.addCleanup(os.close, old)
            fcntl.flock(old, fcntl.LOCK_EX)
            self.assertEqual(self.engine.fetch_online(cache=cache, **online, **paths)['status'], 'fetched')

    def test_a_version_file_that_says_nothing_never_lets_an_older_update_in(self):
        with tempfile.TemporaryDirectory() as tmp:
            version, system = Path(tmp) / 'version', Path(tmp) / 'system'
            read = lambda: self.engine.current_installed_version(version_file=version, current_system=system)
            self.assertIsNone(read())
            cache = Path(tmp) / 'cache'
            cache.mkdir()
            for empty in (b'', b'\n', b'\xff'):
                version.write_bytes(empty)
                with self.assertRaisesRegex(ValueError, 'can not be read'):
                    read()
                # Clearing up after a healthy start stops there, and nothing else does.
                self.engine.clear_installed_downloads(
                    cache=cache, version_file=version, current_system=system)
            newer = cache / ('0' * 16)
            newer.mkdir(mode=0o755)
            (newer / 'closure-manifest.json').write_text('{"version": "99.0.0"}')
            version.write_text('bad:1\n')
            self.engine.clear_installed_downloads(
                cache=cache, version_file=version, current_system=system)
            self.assertTrue(newer.exists())
            version.write_bytes(b'')
            (system / 'etc/wros').mkdir(parents=True)
            (system / 'etc/wros/version').write_text('0.1.0~rc36\n')
            self.assertEqual(read(), '0.1.0~rc36')

    def test_rc36_i186(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args, store, tops = self._rc36_generations(root)
            calls = []

            def run(cmd):
                calls.append(cmd)
                status = int('prune' in cmd and sum('prune' in c for c in calls) == 1)
                return subprocess.CompletedProcess(cmd, status, '', '')

            def ready():
                with mock.patch.object(self.engine, 'current_toplevel', return_value=tops[2]):
                    return self.engine.report_health('ready', state_dir=store.dir, profile=args['profile'],
                        current_system=args['current_system'], gcroots_dir=args['gcroots_dir'],
                        trigger_path=args['trigger_path'], runner=run)

            self.assertEqual(ready()['status'], 'ready')
            args['trigger_path'].symlink_to(store.staged)
            ready()
            self.assertEqual(sum('prune' in c for c in calls), 1)
            args['trigger_path'].unlink()
            ready()
            ready()
            self.assertEqual(sum('prune' in c for c in calls), 2)
            self.assertEqual(sum('--delete-generations' in c for c in calls), 1)

    def test_the_cleanup_waits_for_another_request(self):
        for busy, removed in ((2, 1), (99, 0)):
            with self.subTest(busy=busy), tempfile.TemporaryDirectory() as tmp:
                args, store, tops = self._rc36_generations(Path(tmp))
                calls, waits, held = [], [], contextlib.ExitStack()

                def run(cmd):
                    calls.append(cmd)
                    return subprocess.CompletedProcess(cmd, 0, '', '')

                def ended(store):
                    end(store)
                    # The lock is free again once this returns, and then someone else has it.
                    waits.append('held')

                def wait(seconds):
                    waits.append(seconds)
                    if len(waits) > busy:
                        held.close()

                end, prune = self.engine._base.end_probation, self.engine.prune_old_generations_and_gc

                def cleanup(store, **kwargs):
                    if waits == ['held']:
                        held.enter_context(store.exclusive())
                    prune(store, **kwargs)

                with mock.patch.object(self.engine._base, 'end_probation', ended),                         mock.patch.object(self.engine, 'prune_old_generations_and_gc', cleanup),                         mock.patch.object(self.engine, 'current_toplevel', return_value=tops[2]),                         mock.patch.object(self.engine.time, 'sleep', wait):
                    status = self.engine.report_health('ready', state_dir=store.dir, profile=args['profile'],
                        current_system=args['current_system'], gcroots_dir=args['gcroots_dir'],
                        trigger_path=args['trigger_path'], runner=run)['status']
                held.close()
                self.assertEqual(status, 'ready')
                self.assertIsNone(self.engine.read_probation(store))
                self.assertEqual(sum('--delete-generations' in c for c in calls), removed)
                self.assertLess(len(waits), self.engine.CLEANUP_WAIT + 1)

    def test_a_failed_firmware_prune_is_tried_again_at_the_next_start(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, store, tops = self._rc36_generations(Path(tmp))
            replies = [1, 1, 0]
            calls = []

            def run(cmd):
                if 'prune' not in cmd:
                    return subprocess.CompletedProcess(cmd, 0, '', '')
                calls.append(cmd)
                return subprocess.CompletedProcess(cmd, replies.pop(0), '', '')

            pending = store.dir / 'firmware-prune.json'
            with mock.patch.object(self.engine, 'current_toplevel', return_value=tops[2]):
                self.engine.report_health('ready', state_dir=store.dir, profile=args['profile'],
                    current_system=args['current_system'], gcroots_dir=args['gcroots_dir'],
                    trigger_path=args['trigger_path'], runner=run)
                self.assertTrue(pending.exists())
                for left in (True, False, False):
                    self.assertEqual(self.engine.reconcile(**args, runner=run)['status'], 'idle')
                    self.assertEqual(pending.exists(), left)
            self.assertEqual(len(calls), 3)

    def test_a_full_disk_does_not_stop_the_cleanup_that_makes_room(self):
        for lasting in (False, True):
            with self.subTest(lasting=lasting), tempfile.TemporaryDirectory() as tmp:
                args, store, tops = self._rc36_generations(Path(tmp))
                pending, calls, write = store.dir / 'firmware-prune.json', [], self.engine.json_write

                def run(cmd):
                    calls.append(cmd[0].rsplit('/', 1)[-1])
                    return subprocess.CompletedProcess(cmd, int('prune' in cmd), '', '')

                def full(path, value, *rest):
                    if path == pending and (lasting or 'nix-collect-garbage' not in calls):
                        raise OSError(28, 'No space left on device')
                    return write(path, value, *rest)

                def ready():
                    return self.engine.report_health('ready', state_dir=store.dir, profile=args['profile'],
                        current_system=args['current_system'], gcroots_dir=args['gcroots_dir'],
                        trigger_path=args['trigger_path'], runner=run)

                with mock.patch.object(self.engine, 'current_toplevel', return_value=tops[2]), \
                        mock.patch.object(self.engine, 'json_write', full), \
                        contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(ready()['status'], 'ready')
                self.assertIn('nix-collect-garbage', calls)
                self.assertEqual(pending.exists(), not lasting)

                # A public status left from before is put right when the app asks again.
                status = json.loads(store.status_path.read_text())
                self.assertFalse(status['probation'])
                store.status_path.write_text(json.dumps(status | {'probation': True}))
                self.assertEqual(ready()['status'], 'none')
                self.assertFalse(json.loads(store.status_path.read_text())['probation'])

    def test_interrupted_boot_switch_keeps_probation(self):
        for stop in ('keep_installed', 'start_probation', 'old', 'mismatch', 'ready'):
            with self.subTest(stop=stop), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                args, store, tops = self._rc36_generations(root)
                self.engine.end_probation(store)
                profile = args['profile']
                profile.unlink()
                profile.symlink_to('system-1-link')
                args['version_file'].write_text('0.1.0~rc1\n')
                bundle, kr, sig, now = self._make_signed_bundle(root, version='0.1.0~rc2', toplevel=tops[2])
                args.update(keyring=kr, signers=sig, now=now + timedelta(minutes=3))
                review = self.engine.review_bundle(bundle, **{k: v for k, v in args.items()
                    if k not in ('profile', 'trigger_path', 'gcroots_dir')})
                self.engine.stage_update(bundle, review['review_id'], allowed_prefixes=(str(root),), **args)

                def run(cmd):
                    if '--set' in cmd:
                        profile.unlink()
                        profile.symlink_to('system-2-link')
                    return subprocess.CompletedProcess(cmd, 0, '', '')

                cut = 'keep_installed' if stop == 'keep_installed' else 'start_probation'
                with mock.patch.object(self.engine, cut, side_effect=KeyboardInterrupt), self.assertRaises(KeyboardInterrupt):
                    self.engine.apply_staged_transaction(**args, runner=run)
                args['version_file'].write_text('0.1.0~rc2\n')
                if stop == 'mismatch':
                    path = store.installed / 'manifest.json'
                    self.engine.json_write(path, json.loads(path.read_bytes()) | {'transaction_id': 'b' * 32})
                booted = root / 'booted'
                booted.symlink_to(tops[1 if stop == 'old' else 2])
                args['booted_system'] = booted
                with mock.patch.object(self.engine, 'current_toplevel',
                                       side_effect=lambda p: os.readlink(p)):
                    self.engine.reconcile(**args)
                    self.engine.reconcile(**args)
                if stop in ('old', 'mismatch'):
                    self.assertIsNone(self.engine.read_probation(store))
                    continue
                self.assertEqual(self.engine.read_probation(store)['failed_logins'], 0)
                if stop == 'ready':
                    self.engine._base.report_health('ready', state_dir=store.dir, trigger_path=args['trigger_path'])
                    self.assertIsNone(self.engine.read_probation(store))
                    continue
                for boot in ('one', 'two'):
                    with mock.patch.object(self.engine._base, 'read_boot_id', return_value=boot):
                        self.engine.report_health('started', state_dir=store.dir, trigger_path=args['trigger_path'])
                    with mock.patch.object(self.engine, 'read_boot_id', return_value=boot + '-next'):
                        result = self.engine.reconcile(**args)
                self.assertEqual(result['status'], 'going-back')
                self.assertEqual(sum(bool(r.get('automatic')) for r in store.records()), 1)

    def test_going_back_uses_previous_system_generation(self):
        """NixOS keeps the previous generation, so even the first update can go back, by
        nix-env --switch-generation, with no kept update tree."""
        with tempfile.TemporaryDirectory(prefix='wros-nixos-gen-') as tmp:
            root = Path(tmp)
            store_dir = root / 'nix/store'
            top1 = '/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc13'
            top2 = '/nix/store/1123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc14'
            for top, ver in ((top1, '0.1.0~rc13'), (top2, '0.1.0~rc14')):
                etc = store_dir / Path(top).name / 'etc/wros'
                etc.mkdir(parents=True)
                (etc / 'version').write_text(ver + '\n', encoding='utf-8')
            profiles = root / 'profiles'
            profiles.mkdir()
            os.symlink(top1, profiles / 'system-1-link')
            os.symlink(top2, profiles / 'system-2-link')
            os.symlink('system-2-link', profiles / 'system')
            profile = profiles / 'system'
            ver_file = root / 'version'
            ver_file.write_text('0.1.0~rc14\n', encoding='utf-8')
            state_dir, trigger = root / 'state', root / 'system-update'
            gcroots, cur_sys = root / 'gcroots', root / 'current-system'
            moment = datetime(2026, 11, 14, 12, 0, tzinfo=timezone.utc)

            rb = self.engine.stage_rollback(
                state_dir=state_dir, trigger_path=trigger, now=moment, version_file=ver_file,
                current_system=cur_sys, store_dir=store_dir, gcroots_dir=gcroots, profile=profile)
            self.assertEqual((rb['status'], rb['rollback'], rb['toplevel']), ('staged', True, top1))
            self.assertTrue(trigger.is_symlink())

            commands = []

            def fake_runner(cmd):
                commands.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            applied = self.engine.execute_offline_boot_transaction(
                state_dir=state_dir, trigger_path=trigger, store_dir=store_dir, profile=profile,
                current_system=cur_sys, gcroots_dir=gcroots, runner=fake_runner,
                now=moment + timedelta(minutes=5))
            self.assertEqual(applied['status'], 'completed')
            self.assertIn(['nix-env', '-p', str(profile), '--switch-generation', '1'], commands)
            self.assertFalse(any('--set' in cmd for cmd in commands))
            self.assertFalse(any(cmd[0] == 'nix' for cmd in commands))  # nothing to import

            # Back on generation 1 there is nothing older: going back again is refused.
            os.unlink(profile)
            os.symlink('system-1-link', profile)
            ver_file.write_text('0.1.0~rc13\n', encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'no previous version'):
                self.engine.stage_rollback(
                    state_dir=state_dir, trigger_path=trigger, now=moment + timedelta(minutes=10),
                    version_file=ver_file, current_system=cur_sys, store_dir=store_dir,
                    gcroots_dir=gcroots, profile=profile)

    def test_same_version_generation_is_not_a_previous_version_and_repair_adds_none(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-gen2-') as tmp:
            root = Path(tmp)
            store_dir = root / 'nix/store'
            tops = {
                1: ('/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc13', '0.1.0~rc13'),
                2: ('/nix/store/1123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc14', '0.1.0~rc14'),
                3: ('/nix/store/2123456789abcdfghijklmnpqrsvwxyz-nixos-system-wros-0.1.0-rc14', '0.1.0~rc14'),
            }
            profiles = root / 'profiles'
            profiles.mkdir()
            for number, (top, ver) in tops.items():
                etc = store_dir / Path(top).name / 'etc/wros'
                etc.mkdir(parents=True)
                (etc / 'version').write_text(ver + '\n', encoding='utf-8')
                os.symlink(top, profiles / f'system-{number}-link')
            os.symlink('system-3-link', profiles / 'system')
            profile = profiles / 'system'
            # Generation 2 carries the running version; going back skips it to generation 1.
            self.assertEqual(self.engine.previous_generation(profile, store_dir=store_dir),
                             (1, tops[1][0], '0.1.0~rc13'))

            commands = []

            def fake_runner(cmd):
                commands.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            res = self.engine.repair_updates(
                state_dir=root / 'state', trigger_path=root / 'system-update', profile=profile,
                current_system=root / 'current-system', gcroots_dir=root / 'gcroots',
                runner=fake_runner)
            self.assertEqual(res['status'], 'recovered', res)
            self.assertIn([tops[3][0] + '/bin/switch-to-configuration', 'boot'], commands)
            self.assertFalse(any(cmd[:1] == ['nix-env'] for cmd in commands), commands)

            # The contents checked are the closure of what will boot, not the whole store: a path
            # only an older generation keeps must not fail the repair.
            commands.clear()
            closure = [tops[3][0], '/nix/store/3123456789abcdfghijklmnpqrsvwxyz-wros-helpers']

            def closure_runner(cmd):
                commands.append(cmd)
                out = '\n'.join(closure) + '\n' if cmd[:3] == ['nix-store', '--query', '--requisites'] else ''
                return subprocess.CompletedProcess(cmd, 0, out, '')

            res = self.engine.repair_updates(
                state_dir=root / 'state', trigger_path=root / 'system-update', profile=profile,
                current_system=root / 'current-system', gcroots_dir=root / 'gcroots',
                runner=closure_runner)
            self.assertEqual(res['status'], 'recovered', res)
            self.assertIn(['nix-store', '--verify-path', *closure], commands)
            self.assertNotIn(['nix-store', '--verify', '--check-contents'], commands)

            def failing_runner(cmd):
                failed = cmd[:2] == ['nix-store', '--verify-path']
                return subprocess.CompletedProcess(cmd, 1 if failed else 0, '',
                                                   "path '/nix/store/x' was modified!" if failed else '')

            res = self.engine.repair_updates(
                state_dir=root / 'state', trigger_path=root / 'system-update', profile=profile,
                current_system=root / 'current-system', gcroots_dir=root / 'gcroots',
                runner=failing_runner)
            self.assertEqual(res['status'], 'failed', res)
            self.assertIn('was modified', res['message'])


    def test_a_failed_boot_apply_continues_the_boot_with_a_systemctl_that_exists(self):
        calls = []

        def fake_run(cmd, **kwargs):
            calls.append((cmd, kwargs))
            return subprocess.CompletedProcess(cmd, 0, '', '')

        stderr = io.StringIO()
        with (
            mock.patch.object(self.engine, 'reserved_role'),
            mock.patch.object(self.engine, 'owned_trigger', return_value=True),
            mock.patch.object(self.engine, 'execute_offline_boot_transaction',
                              side_effect=ValueError('switch-to-configuration boot failed: disk full')),
            mock.patch.object(self.engine.subprocess, 'run', side_effect=fake_run),
            mock.patch('sys.stderr', stderr),
        ):
            with self.assertRaisesRegex(ValueError, 'switch-to-configuration boot failed'):
                self.engine.main(['run-offline-boot'], {'WROS_SYSTEMD_OFFLINE_UPDATE': '1'})

        self.assertEqual(len(calls), 1, calls)
        cmd = calls[0][0]
        self.assertEqual(cmd, [self.engine.SYSTEMCTL, '--no-block', 'isolate', 'graphical.target'])
        self.assertTrue(os.path.isabs(cmd[0]), cmd[0])
        self.assertNotEqual(cmd[0], '/usr/bin/systemctl')
        self.assertTrue(Path(cmd[0]).is_file(), f'configured systemctl does not exist: {cmd[0]}')
        self.assertIn('offline update failed', stderr.getvalue())
        self.assertIn('graphical.target', stderr.getvalue())

    def test_when_continuing_the_boot_fails_it_reboots_into_the_current_version(self):
        for label, first_outcome in (
            ('nonzero', subprocess.CompletedProcess([], 1, '', 'isolate refused')),
            ('oserror', OSError('exec failed')),
        ):
            with self.subTest(label):
                calls = []

                def fake_run(cmd, **kwargs):
                    calls.append(cmd)
                    if len(calls) == 1:
                        if isinstance(first_outcome, Exception):
                            raise first_outcome
                        return first_outcome
                    return subprocess.CompletedProcess(cmd, 0, '', '')

                stderr = io.StringIO()
                with mock.patch('sys.stderr', stderr):
                    self.engine.continue_boot_after_failure(run=fake_run)

                self.assertEqual(calls, [
                    [self.engine.SYSTEMCTL, '--no-block', 'isolate', 'graphical.target'],
                    [self.engine.SYSTEMCTL, '--no-block', 'reboot'],
                ])
                log = stderr.getvalue()
                self.assertIn('graphical.target', log)
                self.assertIn('reboot', log)

    def test_a_cache_folder_swapped_for_a_symlink_after_the_check_is_refused(self):
        with tempfile.TemporaryDirectory(prefix='wros-cache-swap-') as tmp:
            root = Path(tmp)
            bundle = root / 'bundle'
            nar_dir = bundle / 'cache/nar'
            nar_dir.mkdir(parents=True)
            outside = root / 'outside'
            outside.mkdir()
            (outside / 'sneaky.nar.zst').write_bytes(b'sneaky')
            closure = {'cache_files': [], 'firmware': {}}

            def swap_nar_for_symlink():
                shutil.rmtree(nar_dir)
                nar_dir.symlink_to(outside, target_is_directory=True)

            with self.assertRaisesRegex(ValueError, r'cache/nar'):
                self.engine.verify_closure_archives(bundle, closure, before_walk=swap_nar_for_symlink)

    def test_a_symlinked_firmware_prefix_is_refused(self):
        with tempfile.TemporaryDirectory(prefix='wros-fw-prefix-link-') as tmp:
            root = Path(tmp)
            bundle = root / 'bundle'
            (bundle / 'cache').mkdir(parents=True)
            outside = root / 'outside'
            (outside / 'cache').mkdir(parents=True)
            (bundle / 'firmware').symlink_to(outside, target_is_directory=True)
            closure = {'cache_files': [], 'firmware': {}}

            with self.assertRaisesRegex(ValueError, r'binary-cache directory must be a real directory: firmware'):
                self.engine.verify_closure_archives(bundle, closure, firmware_prefix='firmware/')

    def test_a_fifo_in_place_of_a_cache_file_is_refused_without_waiting(self):
        # CodeRabbit, PR #189: a blocking open() on a FIFO with no writer never returns.
        import signal
        with tempfile.TemporaryDirectory(prefix='wros-fifo-cache-') as tmp:
            os.mkfifo(Path(tmp) / 'x.narinfo')
            item = {'path': 'cache/x.narinfo', 'sha256': '0' * 64, 'size': 1}
            dir_fd = os.open(tmp, os.O_RDONLY | os.O_DIRECTORY)
            previous = signal.signal(signal.SIGALRM, lambda *_: self.fail('opening the FIFO blocked'))
            signal.alarm(5)
            try:
                with self.assertRaisesRegex(ValueError, 'must be a regular file: cache/x.narinfo'):
                    self.engine._verify_cache_file_at(dir_fd, 'x.narinfo', item)
            finally:
                signal.alarm(0)
                signal.signal(signal.SIGALRM, previous)
                os.close(dir_fd)

    def test_an_absent_optional_cache_is_still_allowed(self):
        with tempfile.TemporaryDirectory(prefix='wros-absent-opt-cache-') as tmp:
            bundle = Path(tmp) / 'bundle'
            (bundle / 'cache').mkdir(parents=True)
            closure = {'cache_files': [], 'firmware': {}}
            self.engine.verify_closure_archives(bundle, closure, firmware_prefix='firmware/')

    def test_failed_apply_removes_added_generation_prunes_firmware_and_records_status(self):
        with tempfile.TemporaryDirectory(prefix='wros-cleanup-apply-') as tmp:
            root = Path(tmp)
            profiles = root / 'profiles'
            profiles.mkdir()
            profile = profiles / 'system'
            old_top = '/nix/store/' + '1' * 32 + '-nixos-system-wros-old'
            new_top = '/nix/store/' + '2' * 32 + '-nixos-system-wros-new'
            (profiles / 'system-1-link').symlink_to(old_top)
            profile.symlink_to('system-1-link')

            store_dir = root / 'store'
            (store_dir / Path(old_top).name).mkdir(parents=True)
            (store_dir / Path(new_top).name).mkdir(parents=True)
            current_sys = root / 'current-system'
            current_sys.symlink_to(store_dir / Path(old_top).name)
            booted_file = root / 'booted-generations'
            booted_file.write_text(f'{Path(old_top).name}\n', encoding='utf-8')
            gcroots = root / 'gcroots'
            gcroots.mkdir()
            (gcroots / 'staged').symlink_to(new_top)

            state_dir = root / 'state'
            store = self.engine.Store(state_dir)
            store.staged.mkdir(parents=True, mode=0o700)
            tx_id = 'a' * 32
            self.engine.json_write(store.staged / 'manifest.json', {
                'version': self.engine.MANIFEST_VERSION,
                'format': 'wros-nixos-cache-v2',
                'verified': True,
                'transaction_id': tx_id,
                'wros_version': '0.1.0~rc35',
                'toplevel': new_top,
            })
            trigger = root / 'system-update'
            trigger.symlink_to(store.staged)

            calls = []
            def fake_run(cmd, **kwargs):
                calls.append(cmd)
                if cmd[:4] == ['nix-env', '-p', str(profile), '--set']:
                    (profiles / 'system-2-link').symlink_to(new_top)
                    profile.unlink()
                    profile.symlink_to('system-2-link')
                    return subprocess.CompletedProcess(cmd, 0, '', '')
                if cmd[0].endswith('/bin/switch-to-configuration'):
                    return subprocess.CompletedProcess(cmd, 1, '', 'bootloader full')
                if cmd[:4] == ['nix-env', '-p', str(profile), '--switch-generation']:
                    profile.unlink()
                    profile.symlink_to(f'system-{cmd[4]}-link')
                    return subprocess.CompletedProcess(cmd, 0, '', '')
                if cmd[:4] == ['nix-env', '-p', str(profile), '--delete-generations']:
                    for num in cmd[4:]:
                        (profiles / f'system-{num}-link').unlink(missing_ok=True)
                    return subprocess.CompletedProcess(cmd, 0, '', '')
                return subprocess.CompletedProcess(cmd, 0, '', '')

            fake_details = {
                'manifest': {
                    'transaction_id': tx_id,
                    'wros_version': '0.1.0~rc35',
                    'toplevel': new_top,
                },
                'closure': {'toplevel': new_top, 'cache_files': []},
                'release': None,
                'rollback': False,
            }
            stderr = io.StringIO()
            with (
                mock.patch.object(self.engine, 'revalidate_staged_nixos', return_value=fake_details),
                mock.patch.object(self.engine, 'import_verified_closure'),
                mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()),
                mock.patch('sys.stderr', stderr),
            ):
                with self.assertRaisesRegex(ValueError, 'switch-to-configuration boot failed'):
                    self.engine.apply_staged_transaction(
                        state_dir=state_dir, trigger_path=trigger,
                        store_dir=store_dir, profile=profile,
                        current_system=current_sys, booted_system=current_sys,
                        booted_file=booted_file, gcroots_dir=gcroots,
                        runner=fake_run,
                    )

            gens, cur = self.engine.system_generations(profile)
            self.assertEqual(gens, {1: old_top})
            self.assertEqual(cur, 1)
            self.assertFalse((gcroots / 'staged').exists() or (gcroots / 'staged').is_symlink())
            self.assertIn(['nix-env', '-p', str(profile), '--switch-generation', '1'], calls)
            self.assertIn(['nix-env', '-p', str(profile), '--delete-generations', '2'], calls)
            self.assertIn([str(self.engine.FIRMWARE_TOOL), 'prune', '--profile', str(profile)], calls)
            self.assertIn('removed failed generation(s) [2]', stderr.getvalue())
            records = store.records()
            self.assertEqual(records[-1]['state'], 'failed')
            self.assertEqual(records[-1]['cleaned_generations'], [2])
            public = self.engine.read_public_status(state_dir)
            self.assertEqual(public['cleaned_generations'], [2])

    def test_failed_apply_never_removes_a_booted_generation(self):
        with tempfile.TemporaryDirectory(prefix='wros-cleanup-booted-') as tmp:
            root = Path(tmp)
            profiles = root / 'profiles'
            profiles.mkdir()
            profile = profiles / 'system'
            old_top = '/nix/store/' + '1' * 32 + '-nixos-system-wros-old'
            booted_top = '/nix/store/' + '3' * 32 + '-nixos-system-wros-booted'
            (profiles / 'system-1-link').symlink_to(old_top)
            (profiles / 'system-2-link').symlink_to(booted_top)
            profile.symlink_to('system-2-link')
            booted_file = root / 'booted-generations'
            booted_file.write_text(f'{Path(booted_top).name}\n', encoding='utf-8')

            calls = []
            def fake_run(cmd, **kwargs):
                calls.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                result = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=booted_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=booted_file,
                    gcroots_dir=root / 'gcroots', prune_firmware=False, run=fake_run,
                )
            self.assertEqual(result['cleaned_generations'], [])
            self.assertEqual(calls, [])

    def test_cleanup_verifies_failures_and_preserves_unrelated_generations_and_staged_root(self):
        with tempfile.TemporaryDirectory(prefix='wros-cleanup-strict-') as tmp:
            root = Path(tmp)
            profiles = root / 'profiles'
            profiles.mkdir()
            profile = profiles / 'system'
            old_top = '/nix/store/' + '1' * 32 + '-nixos-system-wros-old'
            failed_top = '/nix/store/' + '4' * 32 + '-nixos-system-wros-fail'
            unrelated_top = '/nix/store/' + '5' * 32 + '-nixos-system-wros-other'
            (profiles / 'system-1-link').symlink_to(old_top)
            (profiles / 'system-2-link').symlink_to(failed_top)
            (profiles / 'system-3-link').symlink_to(unrelated_top)
            profile.symlink_to('system-2-link')
            gcroots = root / 'gcroots'
            gcroots.mkdir()
            (gcroots / 'staged').symlink_to(unrelated_top)
            failed_file = root / 'failed-generations'
            booted_file = root / 'booted-generations'
            booted_file.write_text(f'{Path(old_top).name}\n', encoding='utf-8')

            # 1. Switch failure: must not delete generation 2 or unlink unrelated staged root, and must record error.
            def failing_switch(cmd, **kwargs):
                return subprocess.CompletedProcess(cmd, 1, '', 'switch refused')

            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res1 = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=booted_file,
                    failed_file=failed_file, gcroots_dir=gcroots, prune_firmware=True,
                    run=failing_switch,
                )
            self.assertEqual(res1['cleaned_generations'], [])
            self.assertFalse(res1['profile_restored'])
            self.assertTrue(any('could not restore profile' in e for e in res1['errors']))
            self.assertTrue((profiles / 'system-2-link').is_symlink())
            self.assertTrue((profiles / 'system-3-link').is_symlink())
            self.assertEqual(os.readlink(gcroots / 'staged'), unrelated_top)
            self.assertIn(Path(failed_top).name, failed_file.read_text(encoding='utf-8'))

            # 2. Delete and prune failure: must report errors truthfully and keep unrelated gen 3 untouched.
            def failing_delete(cmd, **kwargs):
                if '--switch-generation' in cmd:
                    profile.unlink()
                    profile.symlink_to('system-1-link')
                    return subprocess.CompletedProcess(cmd, 0, '', '')
                return subprocess.CompletedProcess(cmd, 1, '', 'delete/prune failed')

            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res2 = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=booted_file,
                    failed_file=failed_file, gcroots_dir=gcroots, prune_firmware=True,
                    run=failing_delete,
                )
            self.assertEqual(res2['cleaned_generations'], [])
            self.assertTrue(res2['profile_restored'])
            self.assertFalse(res2['firmware_pruned'])
            self.assertGreaterEqual(len(res2['errors']), 2)
            self.assertTrue((profiles / 'system-3-link').is_symlink())
            self.assertEqual(os.readlink(gcroots / 'staged'), unrelated_top)

            # 3. Clean delete with unrelated generation 3 present: removes ONLY gen 2, preserves gen 3 & unrelated staged root.
            def clean_delete(cmd, **kwargs):
                if '--delete-generations' in cmd:
                    for num in cmd[4:]:
                        (profiles / f'system-{num}-link').unlink(missing_ok=True)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res3 = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=booted_file,
                    failed_file=failed_file, gcroots_dir=gcroots, prune_firmware=True,
                    run=clean_delete,
                )
            self.assertEqual(res3['cleaned_generations'], [2])
            self.assertEqual(res3['errors'], [])
            self.assertFalse((profiles / 'system-2-link').exists())
            self.assertTrue((profiles / 'system-3-link').is_symlink())
            self.assertEqual(os.readlink(gcroots / 'staged'), unrelated_top)

    def test_stage_update_cleans_up_firmware_on_failure(self):
        with tempfile.TemporaryDirectory(prefix='wros-stage-fail-') as tmp:
            root = Path(tmp)
            bundle = root / 'bundle'
            bundle.mkdir()
            state_dir = root / 'state'
            trigger = root / 'system-update'
            profiles = root / 'profiles'
            profiles.mkdir()
            profile = profiles / 'system'
            old_top = '/nix/store/' + '1' * 32 + '-nixos-system-wros-old'
            new_top = '/nix/store/' + '6' * 32 + '-nixos-system-wros-new'
            (profiles / 'system-1-link').symlink_to(old_top)
            profile.symlink_to('system-1-link')

            calls = []
            def fake_run(cmd, **kwargs):
                calls.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            fake_raw = {
                'review_id': 'b' * 64,
                'meta': {'InRelease': b'sig'},
                'closure': {'toplevel': new_top, 'firmware': {'rtw88': {'store_path': new_top, 'files': []}}},
                'release': {'suite': 'wros-nixos-updates', 'date': self.engine.clock()},
                'fingerprint': 'F' * 40,
            }
            fake_manifest = {'toplevel': new_top, 'wros_version': '0.1.0~rc35'}
            with (
                mock.patch.object(self.engine, 'verify_open_nixos_bundle', return_value=fake_raw),
                mock.patch.object(self.engine, 'write_nixos_tree', return_value=(fake_manifest, False)),
                mock.patch.object(self.engine, 'prepare_update_firmware', side_effect=ValueError('firmware missing')),
                mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()),
            ):
                with self.assertRaisesRegex(ValueError, 'firmware missing'):
                    self.engine.stage_update(
                        bundle, 'b' * 64, state_dir=state_dir, trigger_path=trigger,
                        allowed_prefixes=(str(root),), profile=profile,
                        gcroots_dir=root / 'gcroots', runner=fake_run,
                    )
            self.assertIn([str(self.engine.FIRMWARE_TOOL), 'prune', '--profile', str(profile)], calls)


    def test_cleanup_preserves_generation_on_missing_malformed_history_or_concurrent_links(self):
        with tempfile.TemporaryDirectory(prefix='wros-cleanup-conservative-') as tmp:
            root = Path(tmp)
            profiles = root / 'profiles'
            profiles.mkdir()
            profile = profiles / 'system'
            old_top = '/nix/store/' + '1' * 32 + '-nixos-system-wros-old'
            failed_top = '/nix/store/' + '4' * 32 + '-nixos-system-wros-fail'
            (profiles / 'system-1-link').symlink_to(old_top)
            (profiles / 'system-2-link').symlink_to(failed_top)
            profile.symlink_to('system-2-link')

            calls = []
            def fake_run(cmd, **kwargs):
                calls.append(cmd)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            # Missing boot history -> conservative: refuses to delete generation 2.
            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res_missing = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=root / 'missing-booted',
                    gcroots_dir=root / 'gcroots', prune_firmware=False, run=fake_run,
                )
            self.assertEqual(res_missing['cleaned_generations'], [])
            self.assertTrue(any('boot history' in e for e in res_missing['errors']))
            self.assertEqual(calls, [])

            # Malformed boot history -> conservative: refuses to delete generation 2.
            bad_hist = root / 'bad-booted'
            bad_hist.write_text('not a valid store path!\n', encoding='utf-8')
            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res_bad = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=bad_hist,
                    gcroots_dir=root / 'gcroots', prune_firmware=False, run=fake_run,
                )
            self.assertEqual(res_bad['cleaned_generations'], [])
            self.assertEqual(calls, [])

            # Concurrent second link to the same toplevel -> ambiguous: preserves both links.
            good_hist = root / 'good-booted'
            good_hist.write_text(f'{Path(old_top).name}\n', encoding='utf-8')
            (profiles / 'system-3-link').symlink_to(failed_top)
            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res_ambig = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=good_hist,
                    failed_file=root / 'failed-gens', gcroots_dir=root / 'gcroots',
                    prune_firmware=False, run=fake_run,
                )
            self.assertEqual(res_ambig['cleaned_generations'], [])
            self.assertTrue(any('ambiguous concurrent' in e for e in res_ambig['errors']))

    def test_cleanup_repairs_partial_grub_menu_before_pruning_firmware(self):
        with tempfile.TemporaryDirectory(prefix='wros-cleanup-grub-') as tmp:
            root = Path(tmp)
            profiles = root / 'profiles'
            profiles.mkdir()
            profile = profiles / 'system'
            old_top = '/nix/store/' + '1' * 32 + '-nixos-system-wros-old'
            failed_top = '/nix/store/' + '4' * 32 + '-nixos-system-wros-fail'
            (profiles / 'system-1-link').symlink_to(old_top)
            (profiles / 'system-2-link').symlink_to(failed_top)
            profile.symlink_to('system-2-link')
            good_hist = root / 'good-booted'
            good_hist.write_text(f'{Path(old_top).name}\n', encoding='utf-8')
            grub_cfg = root / 'grub.cfg'
            # Simulate partial activation leaving only failed_top in grub.cfg
            grub_cfg.write_text(f'menuentry "WrOS" {{ linux {failed_top}/kernel }}\n', encoding='utf-8')

            calls = []
            def fake_run(cmd, **kwargs):
                calls.append(cmd)
                if '--switch-generation' in cmd:
                    profile.unlink()
                    profile.symlink_to('system-1-link')
                elif cmd[0].endswith('/bin/switch-to-configuration'):
                    grub_cfg.write_text(f'menuentry "WrOS" {{ linux {old_top}/kernel }}\n', encoding='utf-8')
                elif '--delete-generations' in cmd:
                    (profiles / 'system-2-link').unlink(missing_ok=True)
                return subprocess.CompletedProcess(cmd, 0, '', '')

            with mock.patch.object(self.engine, 'TRUSTED_UID', os.geteuid()):
                res = self.engine.cleanup_failed_generation(
                    profile=profile, before_gens={1: old_top}, before_current=1,
                    failed_toplevel=failed_top, current_system=root / 'none',
                    booted_system=root / 'none', booted_file=good_hist,
                    grub_cfg=grub_cfg, gcroots_dir=root / 'gcroots',
                    prune_firmware=True, run=fake_run,
                )
            self.assertTrue(res['grub_ok'])
            self.assertEqual(res['cleaned_generations'], [2])
            self.assertTrue(res['firmware_pruned'])
            self.assertIn([f'{old_top}/bin/switch-to-configuration', 'boot'], calls)
            self.assertIn(old_top, grub_cfg.read_text(encoding='utf-8'))


    # -------------------------------------------- who may ask, and for what

    def test_the_helpers_refuse_anything_but_an_exact_call_through_polkit(self):
        bundle, review_id = '/run/media/writer/WROS-UPDATE/bundle', 'a' * 64
        cases = {
            'not root': ('stage', [bundle, review_id], '1000', 1000, 'must run as root'),
            'no polkit caller': ('stage', [bundle, review_id], None, 0, 'through polkit'),
            'forged caller': ('stage', [bundle, review_id], '1000; rm', 0, 'through polkit'),
            'extra argument': ('stage', [bundle, review_id, 'x'], '1000', 0, 'usage'),
            'bad review id': ('stage', [bundle, 'A' * 64], '1000', 0, 'invalid review id'),
            'path outside media': ('stage', ['/home/writer/bundle', review_id], '1000', 0, 'removable-media'),
            'parent traversal': ('stage', ['/media/../etc', review_id], '1000', 0, 'unsupported component'),
            'media without mount': ('media', [], '1000', 0, 'usage'),
            'nothing to report': ('healthy', [], '1000', 0, 'usage'),
            'an unknown report': ('healthy', ['fine'], '1000', 0, 'usage'),
            'two reports': ('healthy', ['ready', 'x'], '1000', 0, 'usage'),
            'unknown verb': ('shell', [], '1000', 0, 'unavailable; no system changes were made'),
        }
        for verb in ('cancel', 'repair', 'fetch', 'apply', 'rollback', 'firmware'):
            cases[f'{verb} with an argument'] = (verb, ['--force'], '1000', 0, f'usage: wros-update-{verb}')
        for verb in self.engine.LAUNCHER_VERBS:
            cases[f'{verb} without polkit'] = (verb, [], None, 0, 'through polkit')
        work = ('stage_update', 'cancel_staged', 'repair_updates', 'apply_staged_now', 'stage_rollback', 'report_health',
                'fetch_online', 'add_device_firmware', 'find_update_media')
        previous = os.umask(0o022)
        try:
            with contextlib.ExitStack() as stack:
                called = [stack.enter_context(mock.patch.object(self.engine, name)) for name in work]
                for name, (verb, argv, uid, euid, pattern) in cases.items():
                    with self.subTest(name), self.assertRaisesRegex(ValueError, pattern):
                        self.engine.launcher_main(verb, argv, uid, euid=euid)
                for function in called:
                    function.assert_not_called()
                # Each exact call reaches its own function.
                for verb, argv in (('stage', [bundle, review_id]), ('cancel', []), ('repair', []), ('apply', []),
                                   ('rollback', []), ('healthy', ['started']), ('fetch', []), ('firmware', []),
                                   ('media', ['mount'])):
                    self.engine.launcher_main(verb, argv, '1000', euid=0)
                self.assertEqual([len(function.mock_calls) for function in called], [1] * len(work))
            self.assertEqual(os.umask(0o022), 0o077, 'nothing the helpers make is open to others')
        finally:
            os.umask(previous)

    def test_the_boot_commands_belong_to_systemd_and_the_rescue_stick(self):
        for argv, marker in ((['run-offline-boot'], 'WROS_SYSTEMD_OFFLINE_UPDATE'),
                             (['reconcile'], 'WROS_SYSTEMD_RECONCILE'), (['rescue-repair'], 'WROS_RESCUE')):
            for environ in ({marker: '1', 'PKEXEC_UID': '1000'}, {}, {marker: '0'}):
                with self.subTest(argv=argv, environ=environ), self.assertRaisesRegex(ValueError, 'no system changes'):
                    self.engine.main(argv, environ)

    def test_the_command_everyone_can_run_changes_nothing(self):
        names = ('stage_update', 'cancel_staged', 'repair_updates', 'execute_offline_boot_transaction', 'reconcile')
        with contextlib.ExitStack() as stack:
            called = [stack.enter_context(mock.patch.object(self.engine, name)) for name in names]
            for argv in ([], ['stage', '/media/x'], ['cancel-staged'], ['cancel'], ['repair'], ['mount'], ['review'],
                         ['recovery-status', 'x']):
                with self.subTest(argv), self.assertRaisesRegex(ValueError, 'unavailable; no system changes'):
                    self.engine.main(argv, {'WROS_UPDATE_TRIGGER': '/tmp/x', 'WROS_UPDATE_KEYRING': '/tmp/x'})
            for function in called:
                function.assert_not_called()

    def test_the_restart_after_going_back_by_itself(self):
        for status, commands in (('going-back', [[self.engine.SYSTEMCTL, '--no-block', 'reboot']]), ('idle', [])):
            with self.subTest(status), mock.patch.object(self.engine, 'reserved_role'), \
                    mock.patch.object(self.engine, 'reconcile', return_value={'status': status}), \
                    mock.patch.object(self.engine.subprocess, 'run') as run, contextlib.redirect_stdout(io.StringIO()):
                self.engine.main(['reconcile'], {})
                self.assertEqual([call.args[0] for call in run.call_args_list], commands)

    def test_only_a_login_that_never_reached_the_app_counts_against_a_new_version(self):
        with tempfile.TemporaryDirectory(prefix='wros-probation-') as tmp:
            args, store, _ = self._rc36_generations(Path(tmp))

            def boot(name, *reports):
                with mock.patch.object(self.engine, 'read_boot_id', return_value=name), \
                        mock.patch.object(self.engine._base, 'read_boot_id', return_value=name):
                    self.assertEqual(self.engine.reconcile(**args)['status'], 'idle')
                    for what in reports:
                        self.engine._base.report_health(what, state_dir=store.dir, trigger_path=args['trigger_path'])
                return (self.engine.read_probation(store) or {}).get('failed_logins')
            # Switched off at the login screen, however often: that says nothing about the new version.
            self.assertEqual([boot('1'), boot('2'), boot('3')], [0, 0, 0])
            self.assertEqual([boot('4', 'started'), boot('4'), boot('5')], [0, 0, 1])
            # A login that reaches the app settles it, and later ones are not counted.
            self.assertIsNone(boot('6', 'started', 'ready', 'started'))
            self.assertIsNone(boot('7'))
            self.assertFalse(os.path.lexists(args['trigger_path']))

    def test_a_second_operation_does_not_wait_or_change_anything(self):
        with tempfile.TemporaryDirectory(prefix='wros-busy-') as tmp:
            args, store, _ = self._rc36_generations(Path(tmp))
            store.append('applying', 'c' * 32, datetime.now(timezone.utc))
            run = mock.Mock()
            with store.exclusive():
                self.assertEqual(self.engine.reconcile(**args, runner=run)['status'], 'busy')
                self.assertEqual(self.engine.repair_updates(**args, runner=run)['status'], 'failed')
            run.assert_not_called()
            self.assertEqual([r['state'] for r in store.records()], ['applying'])
            # Once nobody holds it, the same record means that the work was cut short.
            self.engine.reconcile(**args, runner=run)
            self.assertEqual([r['state'] for r in store.records()], ['applying', 'interrupted'])

    # ------------------------------------------ what the check for updates says

    def test_check_online_names_what_is_wrong(self):
        with tempfile.TemporaryDirectory(prefix='wros-nixos-check-') as tmp:
            root = Path(tmp)
            _, paths, serve = self._online_bundle(root, None)
            now = paths.pop('now')

            def status(when=now, error=None, server=None):
                def answer(url, limit, opener, seen=None):
                    if seen is not None:
                        seen['date'] = server and format_datetime(server, usegmt=True)
                    if error is not None:
                        raise error
                    return get(url, limit, opener)
                with serve as get, mock.patch.object(self.engine, 'http_get', answer):
                    return self.engine.check_online(now=when, **paths)
            self.assertEqual(status()['status'], 'available')
            late, early, reset = now + timedelta(days=40), now - timedelta(days=2), datetime(2001, 1, 1, tzinfo=timezone.utc)
            for when in (late, early, reset):
                result = status(when)
                self.assertEqual((result['status'], result['clock']),
                                 ('clock', when.astimezone().strftime('%Y-%m-%d %H:%M')))
            # The signature lapsed and the server's clock agrees with ours: nobody signed it again.
            self.assertEqual(status(late, server=late)['status'], 'expired')
            self.assertEqual(status(early, server=early)['status'], 'clock')
            tls = ssl.SSLCertVerificationError(1, 'certificate verify failed')
            tls.verify_code = 9
            for error, expected in ((urllib.error.URLError('no route'), 'unreachable'), (TimeoutError(), 'unreachable'),
                                    (urllib.error.URLError(tls), 'clock'), (ValueError('exceeds the expected size'), 'invalid'),
                                    (urllib.error.HTTPError('https://x/InRelease', 404, 'Not Found', {}, None), 'unpublished'),
                                    (urllib.error.HTTPError('https://x/other', 404, 'Not Found', {}, None), 'unreachable')):
                with self.subTest(error=error):
                    self.assertEqual(status(error=error)['status'], expected)
            self.assertEqual(status(reset, error=urllib.error.URLError('no route'))['status'], 'clock')
            # Someone else's keys.
            (root / 'other').mkdir()
            paths['keyring'] = self._make_signed_bundle(root / 'other')[1]
            self.assertEqual(status()['status'], 'invalid')
            self.assertEqual(status(reset)['status'], 'clock')

    # -------------------------------------- from the review to the restart

    def _ready_to_stage(self, root, **bundle):
        bundle, keyring, signers, moment = self._make_signed_bundle(root, **bundle)
        (root / 'version').write_text('0.1.0~rc13\n', encoding='utf-8')
        (root / 'store').mkdir()
        trust = dict(keyring=keyring, signers=signers, state_dir=root / 'state', store_dir=root / 'store')
        where = dict(version_file=root / 'version', current_system=root / 'current-system')
        staging = dict(trigger_path=root / 'system-update', allowed_prefixes=(str(root),), gcroots_dir=root / 'gcroots',
                       profile=root / 'profile')
        review = self.engine.review_bundle(bundle, now=moment + timedelta(minutes=1), **trust, **where)

        def stage(review_id=review['review_id'], **extra):
            return self.engine.stage_update(bundle, review_id, **(dict(
                now=moment + timedelta(minutes=2), **trust, **where, **staging) | extra))
        return bundle, trust, staging, moment, stage

    def test_staging_is_bound_to_the_review_and_happens_once(self):
        with tempfile.TemporaryDirectory(prefix='wros-stage-') as tmp:
            root = Path(tmp)
            _, trust, staging, moment, stage = self._ready_to_stage(root)
            trigger, store = staging['trigger_path'], self.engine.Store(trust['state_dir'])
            for review_id, reason in (('0' * 64, 'changed since it was reviewed'), ('A' * 64, 'invalid review id')):
                with self.subTest(reason), self.assertRaisesRegex(ValueError, reason):
                    stage(review_id)
            self.assertFalse(os.path.lexists(trigger))
            # The power goes just before the update is in place: nothing is left, and staging works again.
            with mock.patch.object(self.engine.os, 'rename', side_effect=OSError('power lost')), self.assertRaises(OSError):
                stage()
            self.assertFalse(os.path.lexists(trigger))
            self.assertEqual(list(store.dir.glob('staged*')), [])
            stage()
            self.assertEqual(os.readlink(trigger), str(store.staged))
            with self.assertRaisesRegex(ValueError, 'already pending'):
                stage()
            self.engine.unlink_trigger(trigger)
            store.append('applying', 'b' * 32, moment)
            with self.assertRaisesRegex(ValueError, 'must be reconciled'):
                stage()

    def test_an_update_is_never_installed_twice_or_older_than_the_last(self):
        with tempfile.TemporaryDirectory(prefix='wros-replay-') as tmp:
            root = Path(tmp)
            bundle, trust, staging, moment, stage = self._ready_to_stage(root)
            store = self.engine.Store(trust['state_dir'])
            stage()
            store.record_applied(moment, 'a' * 32, 'b' * 64)
            with self.assertRaisesRegex(ValueError, 'replay refused'):
                self.engine.revalidate_staged_nixos(
                    store.staged, now=moment + timedelta(hours=1), last_applied=store.last_applied(),
                    **{k: trust[k] for k in ('keyring', 'signers', 'store_dir')})
            self.engine.cancel_staged(state_dir=store.dir, trigger_path=staging['trigger_path'], gcroots_dir=root / 'gcroots',
                                      current_system=root / 'current-system', now=moment)
            self.assertFalse(store.staged.exists())
            with self.assertRaisesRegex(ValueError, 'replay refused'):
                stage()
            with self.assertRaisesRegex(ValueError, 'replay refused'):
                self.engine.review_bundle(bundle, now=moment + timedelta(minutes=1), version_file=root / 'version',
                                          current_system=root / 'current-system', **trust)

    def test_what_was_staged_is_checked_again_at_the_restart(self):
        def manifest(**changes):
            def change(store):
                path = store.staged / 'manifest.json'
                self.engine.json_write(path, json.loads(path.read_text()) | changes)
            return change

        def edit(name, data):
            return lambda store: (store.staged / name).write_bytes(data)

        def other_pin(store):
            (store.dir.parent / 'update-signers').write_text('A' * 40 + '\n', encoding='utf-8')
        cases = {
            'an archive changed': (lambda store: next((store.staged / 'cache/nar').iterdir()).write_bytes(b'x'), {}, 'SHA-256'),
            'the signed text changed': (edit('metadata/InRelease', b'x'), {}, 'no longer matches the staged digest'),
            'the list changed': (edit('metadata/closure-manifest.json', b'{}'), {}, 'no longer matches the staged digest'),
            'another key is trusted now': (other_pin, {}, 'not from a pinned'),
            'another signer is noted': (manifest(signer_fingerprint='B' * 40), {}, 'signer differs'),
            'another system is noted': (manifest(toplevel='/nix/store/' + 'c' * 32 + '-x'), {}, 'does not match the signed'),
            'not marked as checked': (manifest(verified=False), {}, 'invalid staged NixOS'),
            'no proper number': (manifest(transaction_id='x'), {}, 'invalid staged update transaction id'),
            'no metadata noted': (manifest(metadata={}), {}, 'invalid staged update metadata'),
            'others can write to it': (lambda store: (store.staged / 'manifest.json').chmod(0o666), {}, 'not root-owned'),
            'staged too long ago': (lambda store: None, {'days': 31}, 'older than 30 days'),
            'staged in the future': (lambda store: None, {'hours': -2}, 'clock is earlier'),
        }
        for name, (change, shift, reason) in cases.items():
            with self.subTest(name), tempfile.TemporaryDirectory(prefix='wros-restart-') as tmp:
                root = Path(tmp)
                _, trust, staging, moment, stage = self._ready_to_stage(root)
                stage()
                store = self.engine.Store(trust['state_dir'])
                change(store)
                run = mock.Mock(return_value=subprocess.CompletedProcess([], 0, '', ''))
                with self.assertRaisesRegex(ValueError, reason):
                    self.engine.execute_offline_boot_transaction(
                        now=moment + timedelta(minutes=5) + timedelta(**shift), runner=run,
                        current_system=root / 'current-system', booted_file=root / 'booted', failed_file=root / 'failed',
                        **{k: v for k, v in (trust | staging).items() if k != 'allowed_prefixes'})
                self.assertEqual([c.args[0] for c in run.call_args_list if 'copy' in c.args[0]], [], 'nothing is installed')
                self.assertEqual(store.records()[-1]['state'], 'failed')
                self.assertFalse(os.path.lexists(staging['trigger_path']), 'a failed start must not repeat')
                self.assertTrue(store.staged.is_dir(), 'the files stay for repair')

    def test_the_restart_leaves_another_updaters_mark_alone(self):
        with tempfile.TemporaryDirectory(prefix='wros-foreign-') as tmp:
            root = Path(tmp)
            _, trust, staging, moment, stage = self._ready_to_stage(root)
            stage()
            trigger = staging['trigger_path']
            trigger.unlink()
            trigger.symlink_to('/elsewhere')
            run = mock.Mock()
            with self.assertRaisesRegex(ValueError, 'no verified staged update owns the update trigger'):
                self.engine.execute_offline_boot_transaction(
                    now=moment + timedelta(minutes=5), runner=run, current_system=root / 'current-system',
                    **{k: v for k, v in (trust | staging).items() if k != 'allowed_prefixes'})
            run.assert_not_called()
            self.assertEqual(os.readlink(trigger), '/elsewhere')

    def test_an_update_that_needs_a_restart_waits_for_it(self):
        with tempfile.TemporaryDirectory(prefix='wros-wait-') as tmp:
            root = Path(tmp)
            _, trust, staging, moment, stage = self._ready_to_stage(root)
            self.assertTrue(stage()['restart_required'])
            run = mock.Mock()
            with self.assertRaisesRegex(ValueError, 'requires a system restart'):
                self.engine.apply_staged_now(
                    now=moment + timedelta(minutes=5), runner=run, current_system=root / 'current-system',
                    **{k: v for k, v in (trust | staging).items() if k != 'allowed_prefixes'})
            run.assert_not_called()
            self.assertTrue(staging['trigger_path'].is_symlink(), 'still staged for the restart')

    def test_the_recovery_status_needs_only_the_public_file(self):
        with tempfile.TemporaryDirectory(prefix='wros-status-') as tmp:
            root = Path(tmp)
            _, trust, staging, _, stage = self._ready_to_stage(root)
            stage()
            store = self.engine.Store(trust['state_dir'])
            # A writer can't read these. A test that runs as root could, so they are gone.
            store.journal_path.unlink()
            shutil.rmtree(store.staged)
            status = self.engine.inspect_recovery(state_dir=store.dir, trigger_path=staging['trigger_path'],
                                                  mountinfo_text='22 1 254:1 / / rw - ext4 /dev/mapper/root rw\n')
            self.assertEqual((status['update_state'], status['staged_packages'], status['root_filesystem']),
                             ('staged', ['wros 0.1.0~rc14'], 'ext4'))

    def test_going_back_needs_the_record_of_the_version_that_runs(self):
        """Without generations, the kept record is all there is, so it has to be about this system."""
        with tempfile.TemporaryDirectory(prefix='wros-record-') as tmp:
            root = Path(tmp)
            _, trust, staging, moment, _ = self._ready_to_stage(root)
            store = self.engine.Store(trust['state_dir'])
            store.prepare()

            def go_back(reason):
                with self.subTest(reason), self.assertRaisesRegex(ValueError, reason):
                    self.engine.stage_rollback(now=moment, version_file=root / 'version', current_system=root / 'current-system',
                                               **{k: v for k, v in (trust | staging).items() if k != 'allowed_prefixes'})
                self.assertFalse(os.path.lexists(staging['trigger_path']))
            go_back('no previous version')
            store.previous.mkdir(mode=0o700)
            go_back('not recorded')
            store.installed.mkdir(mode=0o700)
            self.engine.json_write(store.installed / 'manifest.json', {'wros_version': '0.1.0~rc14'})
            go_back('does not match the recorded')

    def test_a_download_made_as_root_can_be_reviewed_by_the_writer(self):
        with tempfile.TemporaryDirectory(prefix='wros-fetched-') as tmp:
            root = Path(tmp)
            paths, files, _ = self._signed_download_channel(root)
            url, _ = self._serve_downloads(files)
            cache = root / 'var/cache/wros-update/online'
            previous = os.umask(0o022)
            try:
                # The helper sets umask 077, and the review then reads the files without root.
                result = self.engine.launcher_main('fetch', [], '1000', euid=0, base_url=url + '/', cache=cache, **paths)
            finally:
                os.umask(previous)
            fetched = Path(result['path'])
            for path in (cache.parent, cache, fetched, *fetched.rglob('*')):
                with self.subTest(path=path.name):
                    self.assertEqual(path.stat().st_mode & 0o777, 0o755 if path.is_dir() else 0o644)


class StickFirmwareMountlessTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.engine = load_nixos_engine()
        reader_path = REPO / 'nixos/scripts/wros-stick-reader'
        loader = importlib.machinery.SourceFileLoader('wros_stick_reader_test', str(reader_path))
        spec = importlib.util.spec_from_loader(loader.name, loader)
        cls.reader = importlib.util.module_from_spec(spec)
        loader.exec_module(cls.reader)

    def _dump_nar(self, pkg_dir, pkg_base):
        buf = self.reader._BoundedNarBuffer(1024 * 1024, pkg_base)
        buf.write_str(b'nix-archive-1')
        self.reader._dump_nar_node(buf, str(pkg_dir), '', pkg_base)
        return buf.getvalue()

    def _make_package_tree(self, store_root, pkg_base, payload=b'test firmware bytes'):
        pkg = store_root / pkg_base
        fw = pkg / 'lib/firmware/example.bin'
        fw.parent.mkdir(parents=True, exist_ok=True)
        fw.write_bytes(payload)
        (fw.parent / 'alias.bin').symlink_to('example.bin')
        return pkg

    def _build_squashfs(self, src_dir, dest_sqfs):
        subprocess.run(
            ['mksquashfs', str(src_dir), str(dest_sqfs), '-quiet', '-noappend'],
            check=True, capture_output=True,
        )

    def _build_stick_image(self, root, fstype, sqfs_path, *, symlink_sqfs=False):
        if fstype == 'vfat':
            img = root / 'stick.vfat'
            with open(img, 'wb') as fh:
                fh.truncate(34 * 1024 * 1024)
            subprocess.run(
                ['mkfs.vfat', '-F', '32', '-n', 'WROS_LIVE', str(img)],
                check=True, capture_output=True,
            )
            subprocess.run(
                ['mcopy', '-i', str(img), str(sqfs_path), '::/nix-store.squashfs'],
                check=True, capture_output=True,
            )
            return img
        if fstype == 'iso9660':
            iso_dir = root / f'iso-root-{symlink_sqfs}'
            iso_dir.mkdir(exist_ok=True)
            target = iso_dir / 'nix-store.squashfs'
            if target.exists() or target.is_symlink():
                target.unlink()
            if symlink_sqfs:
                (iso_dir / 'real.squashfs').write_bytes(sqfs_path.read_bytes())
                target.symlink_to('real.squashfs')
            else:
                target.write_bytes(sqfs_path.read_bytes())
            img = root / f'stick-{symlink_sqfs}.iso'
            subprocess.run(
                ['xorriso', '-as', 'mkisofs', '-V', 'WROS_LIVE', '-R', '-J',
                 '-o', str(img), str(iso_dir)],
                check=True, capture_output=True,
            )
            return img
        if fstype == 'ext4':
            ext4_dir = root / f'ext4-root-{symlink_sqfs}'
            ext4_dir.mkdir(exist_ok=True)
            target = ext4_dir / 'nix-store.squashfs'
            if target.exists() or target.is_symlink():
                target.unlink()
            if symlink_sqfs:
                (ext4_dir / 'real.squashfs').write_bytes(sqfs_path.read_bytes())
                target.symlink_to('real.squashfs')
            else:
                target.write_bytes(sqfs_path.read_bytes())
            img = root / f'stick-{symlink_sqfs}.ext4'
            with open(img, 'wb') as fh:
                fh.truncate(8 * 1024 * 1024)
            subprocess.run(
                ['mkfs.ext4', '-q', '-L', 'WROS_LIVE', '-d', str(ext4_dir), str(img)],
                check=True, capture_output=True,
            )
            return img
        raise AssertionError(fstype)

    def _run_mountless_import(self, root, fstype, img_path, entries, *,
                              lsblk_line=None, expect_import=True):
        commands = []
        imported_exports = []
        if lsblk_line is None:
            lsblk_line = f'/dev/sdb {fstype} WROS_LIVE disk 1 usb  sdb\n'

        def fake_run(cmd, **streams):
            commands.append(cmd)
            exe = Path(cmd[0]).name
            if exe == 'lsblk':
                return subprocess.CompletedProcess(cmd, 0, lsblk_line, '')
            if exe == 'systemd-run':
                sep = cmd.index('--')
                inner = [sys.executable, *cmd[sep + 1:]]
                return subprocess.run(inner, stderr=subprocess.PIPE, text=True, **streams)
            if cmd == ['nix-store', '--import']:
                imported_exports.append(streams['stdin'].read())
                return subprocess.CompletedProcess(cmd, 0, '', '')
            raise AssertionError(f'unexpected command: {cmd}')

        def open_img(device_path):
            self.assertEqual(device_path, '/dev/sdb')
            return os.open(img_path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)

        outcome = self.engine.import_stick_firmware(
            entries,
            media_root=root / 'media',
            sets_dir=root / 'sets',
            run=fake_run,
            open_device=open_img,
        )
        self.assertFalse(any(Path(cmd[0]).name in ('mount', 'umount') for cmd in commands))
        if expect_import:
            self.assertEqual(len(imported_exports), 1)
        return outcome, commands, imported_exports

    def test_reads_valid_package_from_unmounted_vfat_iso9660_and_ext4_without_mount(self):
        pkg_base = 'a' * 32 + '-rtw88'
        other_base = 'b' * 32 + '-ath9k-htc'
        store_path = '/nix/store/' + pkg_base
        for fstype in ('vfat', 'iso9660', 'ext4'):
            with self.subTest(fstype=fstype), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                src = root / 'store-src'
                pkg = self._make_package_tree(src, pkg_base, payload=f'fw-{fstype}'.encode())
                self._make_package_tree(src, other_base, payload=b'unrequested')
                nar = self._dump_nar(pkg, pkg_base)
                sqfs = root / 'nix-store.squashfs'
                self._build_squashfs(src, sqfs)
                img = self._build_stick_image(root, fstype, sqfs)
                entries = {
                    'rtw88': {
                        'store_path': store_path,
                        'nar_size': len(nar),
                        'nar_sha256': hashlib.sha256(nar).hexdigest(),
                    },
                }
                outcome, commands, exports = self._run_mountless_import(root, fstype, img, entries)
                self.assertIsNone(outcome)
                self.assertEqual([Path(c[0]).name for c in commands],
                                 ['lsblk', 'systemd-run', 'nix-store'])
                sandbox_cmd = commands[1]
                for prop in (
                    'DynamicUser=yes',
                    'CacheDirectory=wros-stick-reader',
                    'PrivateTmp=yes',
                    'PrivateNetwork=yes',
                    'PrivateDevices=yes',
                    'DevicePolicy=closed',
                    'DeviceAllow=/dev/sdb r',
                    # The tools reopen the stick through /proc/self/fd/0, which checks the
                    # device node's group; the closed policy keeps that to this one stick.
                    'SupplementaryGroups=disk',
                    'ProtectSystem=strict',
                    'ProtectHome=yes',
                    'NoNewPrivileges=yes',
                    'CapabilityBoundingSet=',
                    'MemoryMax=256M',
                    'TasksMax=16',
                    'LimitCORE=0',
                ):
                    self.assertIn(prop, sandbox_cmd)
                # Verify exact NIXE export stream contains the verified NAR and store_path.
                export_bytes = exports[0]
                self.assertEqual(struct.unpack('<Q', export_bytes[:8])[0], 1)
                self.assertEqual(export_bytes[8:8 + len(nar)], nar)
                self.assertEqual(struct.unpack('<Q', export_bytes[8 + len(nar):16 + len(nar)])[0],
                                 0x4558494E)
                self.assertIn(store_path.encode('ascii'), export_bytes[16 + len(nar):])
                self.assertNotIn(other_base.encode('ascii'), export_bytes)
                self.assertFalse((root / 'media').exists())

    def test_refuses_wrong_hash_and_wrong_size_on_unmounted_images(self):
        pkg_base = 'a' * 32 + '-rtw88'
        store_path = '/nix/store/' + pkg_base
        for mode in ('wrong-hash', 'extra-bytes', 'short-bytes'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                src = root / 'store-src'
                pkg = self._make_package_tree(src, pkg_base, payload=b'good-firmware-data')
                nar = self._dump_nar(pkg, pkg_base)
                expected_sha = hashlib.sha256(nar).hexdigest()
                expected_size = len(nar)
                if mode == 'wrong-hash':
                    (pkg / 'lib/firmware/example.bin').write_bytes(b'BAD!-firmware-data')
                elif mode == 'extra-bytes':
                    (pkg / 'lib/firmware/example.bin').write_bytes(b'good-firmware-data' + b'X' * 512)
                elif mode == 'short-bytes':
                    (pkg / 'lib/firmware/example.bin').write_bytes(b'short')
                sqfs = root / 'nix-store.squashfs'
                self._build_squashfs(src, sqfs)
                img = self._build_stick_image(root, 'vfat', sqfs)
                entries = {
                    'rtw88': {
                        'store_path': store_path,
                        'nar_size': expected_size,
                        'nar_sha256': expected_sha,
                    },
                }
                with self.assertRaisesRegex(ValueError, 'failed SHA-256 or size check'):
                    self._run_mountless_import(root, 'vfat', img, entries, expect_import=False)

    def test_refuses_symlinked_package_and_symlinked_squashfs(self):
        pkg_base = 'a' * 32 + '-rtw88'
        other_base = 'c' * 32 + '-other'
        store_path = '/nix/store/' + pkg_base
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / 'store-src'
            other = self._make_package_tree(src, other_base)
            nar = self._dump_nar(other, other_base)
            (src / pkg_base).symlink_to(other_base)
            sqfs = root / 'nix-store.squashfs'
            self._build_squashfs(src, sqfs)
            img = self._build_stick_image(root, 'iso9660', sqfs)
            entries = {
                'rtw88': {
                    'store_path': store_path,
                    'nar_size': len(nar),
                    'nar_sha256': hashlib.sha256(nar).hexdigest(),
                },
            }
            with self.assertRaisesRegex(ValueError, 'wrong type'):
                self._run_mountless_import(root, 'iso9660', img, entries, expect_import=False)

        for fstype in ('iso9660', 'ext4'):
            with self.subTest(symlink_sqfs=fstype), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                src = root / 'store-src'
                pkg = self._make_package_tree(src, pkg_base)
                nar = self._dump_nar(pkg, pkg_base)
                sqfs = root / 'nix-store.squashfs'
                self._build_squashfs(src, sqfs)
                img = self._build_stick_image(root, fstype, sqfs, symlink_sqfs=True)
                entries = {
                    'rtw88': {
                        'store_path': store_path,
                        'nar_size': len(nar),
                        'nar_sha256': hashlib.sha256(nar).hexdigest(),
                    },
                }
                with self.assertRaisesRegex(ValueError, 'wrong type'):
                    self._run_mountless_import(root, fstype, img, entries, expect_import=False)

    def test_refuses_escaping_and_absolute_symlinks_in_package(self):
        pkg_base = 'a' * 32 + '-rtw88'
        store_path = '/nix/store/' + pkg_base
        for target, pattern in (
            ('../../../etc/passwd', 'escaping symlink not allowed'),
            ('/etc/passwd', 'absolute symlink not allowed'),
        ):
            with self.subTest(target=target), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                src = root / 'store-src'
                pkg = self._make_package_tree(src, pkg_base)
                (pkg / 'lib/firmware/evil.bin').symlink_to(target)
                sqfs = root / 'nix-store.squashfs'
                self._build_squashfs(src, sqfs)
                img = self._build_stick_image(root, 'iso9660', sqfs)
                entries = {
                    'rtw88': {
                        'store_path': store_path,
                        'nar_size': 4096,
                        'nar_sha256': '0' * 64,
                    },
                }
                with self.assertRaisesRegex(ValueError, pattern):
                    self._run_mountless_import(root, 'iso9660', img, entries, expect_import=False)

    def test_refuses_dotdot_hardlink_and_special_file_entries(self):
        pkg_base = 'a' * 32 + '-rtw88'
        specs = [('rtw88', pkg_base, 4096)]
        # 1. .. path component in squashfs listing
        bad_listing = (
            f'drwxr-xr-x root/root 10 2026-01-01 00:00 squashfs-root/{pkg_base}\n'
            f'-rw-r--r-- root/root 5 2026-01-01 00:00 squashfs-root/{pkg_base}/../evil\n'
        )
        with mock.patch.object(
            self.reader.subprocess, 'run',
            return_value=subprocess.CompletedProcess([], 0, bad_listing, ''),
        ):
            with self.assertRaisesRegex(self.reader.ReaderError, 'unsafe path'):
                self.reader.inspect_squashfs_entries(Path('/nonexistent'), specs)

        # 2. Device node in squashfs listing
        dev_listing = (
            f'drwxr-xr-x root/root 10 2026-01-01 00:00 squashfs-root/{pkg_base}\n'
            f'crw-rw-rw- root/root 1, 3 2026-01-01 00:00 squashfs-root/{pkg_base}/null\n'
        )
        with mock.patch.object(
            self.reader.subprocess, 'run',
            return_value=subprocess.CompletedProcess([], 0, dev_listing, ''),
        ):
            with self.assertRaisesRegex(self.reader.ReaderError, 'disallowed file type'):
                self.reader.inspect_squashfs_entries(Path('/nonexistent'), specs)

        # 3. Hard link and FIFO during NAR serialization
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pkg = self._make_package_tree(root, pkg_base)
            os.link(pkg / 'lib/firmware/example.bin', pkg / 'lib/firmware/hardlink.bin')
            with self.assertRaisesRegex(self.reader.ReaderError, 'hard link not allowed'):
                self.reader.serialize_validated_nar(pkg, pkg_base, 65536)
            (pkg / 'lib/firmware/hardlink.bin').unlink()
            os.mkfifo(pkg / 'lib/firmware/pipe')
            with self.assertRaisesRegex(self.reader.ReaderError, 'disallowed file type'):
                self.reader.serialize_validated_nar(pkg, pkg_base, 65536)

    def test_refuses_unsupported_filesystem_and_fixed_disks(self):
        def run_with(output):
            return lambda cmd, **kw: subprocess.CompletedProcess(cmd, 0, output, '')

        # exFAT removable USB stick -> refused with plain message
        with self.assertRaisesRegex(ValueError, 'unsupported filesystem on the WrOS USB stick: exfat'):
            self.engine.find_firmware_stick_device(
                run_with('/dev/sdb exfat WROS_LIVE disk 1 usb  sdb\n')
            )

        # Fixed internal SATA disk with WROS_LIVE label -> ignored (None)
        self.assertIsNone(
            self.engine.find_firmware_stick_device(
                run_with('/dev/sda1 vfat WROS_LIVE part 0  sda sda1\n/dev/sda   disk 0 sata  sda\n')
            )
        )

        # Removable USB partition inheriting RM=1 and TRAN=usb from parent disk -> accepted
        self.assertEqual(
            self.engine.find_firmware_stick_device(
                run_with('/dev/sdb   disk 1 usb  sdb\n/dev/sdb1 vfat WROS_LIVE part 1  sdb sdb1\n')
            ),
            ('/dev/sdb1', 'vfat'),
        )

    def test_stick_scratch_reserve(self):
        mib = 1024 * 1024
        base = '0123456789abcdfghijklmnpqrsvwxyz-firmware'
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            stale = cache / 'wros-stick-abcdefgh'
            stale.mkdir()
            (stale / 'nix-store.squashfs').write_bytes(b'partial')
            package = stale / 'package/lib'
            package.mkdir(parents=True)
            (package / 'example.bin').write_bytes(b'firmware')
            (package / 'elsewhere').symlink_to(REPO)
            for folder in (package, package.parent, stale):
                folder.chmod(0o555)
            link = cache / 'wros-stick-ijklmnop'
            link.symlink_to(stale)
            seen = []

            def copy(fstype, path, limit):
                seen.append(limit)
                if limit < 1024 * mib:
                    raise self.reader.ReaderError('image too large')

            with mock.patch.dict(os.environ, CACHE_DIRECTORY=tmp), \
                    mock.patch.object(self.reader.resource, 'setrlimit'), \
                    mock.patch.object(self.reader.os, 'umask'), \
                    mock.patch.object(self.reader.os, 'statvfs', return_value=mock.Mock(f_bavail=800, f_frsize=mib)), \
                    mock.patch.object(self.reader, 'extract_squashfs_from_fd0', side_effect=copy), \
                    mock.patch.object(self.reader, 'inspect_squashfs_entries', return_value=['missing']):
                with self.assertRaisesRegex(self.reader.ReaderError, 'image too large'):
                    self.reader.main(['--fstype', 'vfat', '--spec', f'fw={base}:{10 * mib}'])
            self.assertGreater(seen[0], 10 * mib)
            self.assertLessEqual(seen[0], (800 - 512 - 10) * mib)
            self.assertFalse(stale.exists())
            self.assertTrue(link.is_symlink())

    def test_open_stick_device_refuses_symlinks_regular_files_and_invalid_paths(self):
        with self.assertRaisesRegex(ValueError, 'invalid WrOS USB stick device path'):
            self.engine.open_stick_device('/tmp/not-a-dev')
        with self.assertRaisesRegex(ValueError, 'invalid WrOS USB stick device path'):
            self.engine.open_stick_device('/dev/../etc/passwd')
        with self.assertRaisesRegex(ValueError, 'not a block device'):
            self.engine.open_stick_device('/dev/null')

if __name__ == '__main__':
    unittest.main()
