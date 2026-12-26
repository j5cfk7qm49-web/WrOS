"""Throwaway signing keys for the updater's tests (no tests of its own)."""
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import importlib.machinery
import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
# Debian's tool folders first, then the caller's (where Nix keeps them).
GPG_ENV_BASE = {'PATH': '/usr/bin:/bin:' + os.environ.get('PATH', ''), 'LC_ALL': 'C'}


def load_script(name, relative):
    loader = importlib.machinery.SourceFileLoader(name, str(ROOT / relative))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


def load_common():
    common = load_script('wros_update_common_under_test', 'nixos/scripts/wros_update_common.py')
    common.TRUSTED_UID = os.geteuid()  # fixtures are owned by the invoking user, not root
    return common


def rfc2822(moment):
    return format_datetime(moment.astimezone(timezone.utc), usegmt=True).replace('GMT', 'UTC')


def fresh_headers(now=None, date_ago=timedelta(hours=1), valid_for=timedelta(days=7)):
    now = now or datetime.now(timezone.utc)
    return (f'Date: {rfc2822(now - date_ago)}\n'
            f'Valid-Until: {rfc2822(now - date_ago + valid_for)}\n')


class Gpg:
    """A throwaway GNUPGHOME with named keys; each key = certify-only primary + signing subkey."""

    def __init__(self):
        self.temp = tempfile.TemporaryDirectory(prefix='wros-update-gpg-')
        self.home = Path(self.temp.name) / 'gnupg'
        self.home.mkdir(mode=0o700)
        self.env = {**GPG_ENV_BASE, 'GNUPGHOME': str(self.home)}
        self.keys = {}

    def run(self, *args, **kwargs):
        return subprocess.run(['gpg', '--batch', '--yes', *args], env=self.env, check=True,
                              stdout=kwargs.pop('stdout', subprocess.DEVNULL),
                              stderr=subprocess.DEVNULL, **kwargs)

    def make_key(self, name, with_subkey=True):
        """with_subkey: certify-only primary plus a signing subkey; else one sign+cert primary."""
        email = f'{name}@wros.invalid'
        usage = 'cert' if with_subkey else 'sign,cert'
        self.run('--passphrase', '', '--pinentry-mode', 'loopback', '--quick-generate-key', email, 'rsa2048', usage, '0')
        listing = self.run('--with-colons', '--list-keys', email, stdout=subprocess.PIPE, text=True).stdout
        primary = next(line.split(':')[9] for line in listing.splitlines() if line.startswith('fpr:'))
        primary_only = self.run('--export', primary, stdout=subprocess.PIPE).stdout
        subkey = None
        if with_subkey:
            self.run('--passphrase', '', '--pinentry-mode', 'loopback', '--quick-add-key', primary, 'rsa2048', 'sign', '0')
            listing = self.run('--with-colons', '--list-keys', '--with-subkey-fingerprint', email,
                               stdout=subprocess.PIPE, text=True).stdout
            subkey = [line.split(':')[9] for line in listing.splitlines() if line.startswith('fpr:')][1]
        self.keys[name] = {'email': email, 'primary': primary, 'subkey': subkey, 'primary_only': primary_only}
        return self.keys[name]

    def export(self, names, path):
        emails = [self.keys[n]['email'] for n in names]
        self.run('--output', str(path), '--export', *emails)

    def sign_clear(self, text, name, subkey=True):
        key = self.keys[name]
        signer = key['subkey'] + '!' if subkey and key['subkey'] else key['primary']
        return subprocess.run(['gpg', '--batch', '--yes', '--pinentry-mode', 'loopback', '--passphrase', '',
                               '--local-user', signer, '--clearsign'],
                              input=text, text=True, env=self.env, check=True,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout

    def sign_detached(self, data, name, subkey=True):
        key = self.keys[name]
        signer = key['subkey'] + '!' if subkey and key['subkey'] else key['primary']
        return subprocess.run(['gpg', '--batch', '--yes', '--pinentry-mode', 'loopback', '--passphrase', '',
                               '--local-user', signer, '--detach-sign'],
                              input=data, env=self.env, check=True,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout

    def cleanup(self):
        self.temp.cleanup()


_SHARED = {}


def shared_gpg():
    """Two keys (archive, other) generated once per test process."""
    if 'gpg' not in _SHARED:
        gpg = Gpg()
        gpg.make_key('archive')
        gpg.make_key('other')
        gpg.make_key('solo', with_subkey=False)
        _SHARED['gpg'] = gpg
    return _SHARED['gpg']
