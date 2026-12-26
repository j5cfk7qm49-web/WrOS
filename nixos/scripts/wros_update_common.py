"""The part of the WrOS updater that decides what to trust and remembers what it did.

Signature checks against the WrOS keyring and the pinned signers, the append-only journal and
its public status mirror, probation of a new version, mounting the update stick, and the checks
on paths and files that these need. It runs as root. Imported by wros-update-engine.py beside
it, never executed directly.

Test seams are explicit keyword arguments (paths, runner, clock); the launchers and verbs never
expose them.
"""
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from email.utils import parsedate_to_datetime
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import ssl
import stat
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

LIMIT = 16 * 1024 * 1024
ARCHIVE_LIMIT = 1024 * 1024 * 1024
DEFAULT_KEYRING = Path('/usr/share/keyrings/wros-archive-keyring.gpg')
DEFAULT_SIGNERS = Path('/usr/share/wros/update-signers')
PACKAGE_KEYRING = Path('/usr/share/wros/update-keyring.gpg')
KEYRING_LIMIT = 1024 * 1024
RETAINED_KEYRING = 'rollback-keyring'
DEFAULT_STATE_DIR = Path('/var/lib/wros-update')
DEFAULT_TRIGGER = Path('/system-update')
DEFAULT_DPKG_DIR = Path('/var/lib/dpkg')
DEFAULT_MEDIA_ROOT = Path('/run/wros-update/media')
MEDIA_LABEL = 'WROS-UPDATE'
MEDIA_FILESYSTEMS = ('ext4', 'vfat', 'iso9660')
# Online updates are downloaded by the root fetch helper into ONLINE_CACHE, which is reviewed like media.
ONLINE_URL = 'https://j5cfk7qm49-web.github.io/WrOS/updates/'
ONLINE_CACHE = Path('/var/cache/wros-update/online')
ONLINE_TIMEOUT = 10
ALLOWED_MEDIA_PREFIXES = ('/run/wros-update/media/', '/media/', '/run/media/', '/mnt/', '/var/cache/wros-update/online/')
PINNED_ORIGIN = 'WrOS'
PINNED_SUITES = ('wros-updates',)
MAX_VALIDITY = timedelta(days=30)
CLOCK_SKEW = timedelta(minutes=5)
TRUSTED_UID = 0  # tests may point this at the invoking user; production never does
SAFE_PATH = '/usr/sbin:/usr/bin:/sbin:/bin'
MAX_PACKAGES = 256
JOURNAL_LIMIT = 4 * 1024 * 1024
JOURNAL_KEEP = 64
JOURNAL_COMPACT_AT = 256
JOURNAL_STATES = ('staged', 'applying', 'completed', 'failed', 'interrupted', 'recovered', 'cancelled')
UPDATE_STATES = ('idle', 'staged', 'applying', 'failed', 'recovered', 'completed', 'interrupted')
UNAVAILABLE = 'Update installation and package repair are unavailable; no system changes were made.'
VERSION_RE = re.compile(r'^[0-9][A-Za-z0-9.+:~-]{0,127}$')
HEX64_RE = re.compile(r'^[0-9a-f]{64}$')
HEX32_RE = re.compile(r'^[0-9a-f]{32}$')
FINGERPRINT_RE = re.compile(r'^[0-9A-Fa-f]{40}$')
PKEXEC_UID_RE = re.compile(r'^[0-9]{1,10}$')
BUNDLE_COMPONENT_RE = re.compile(r'^[A-Za-z0-9._+@=:,~-](?:[A-Za-z0-9._+@=:,~ -]{0,253}[A-Za-z0-9._+@=:,~-])?$')
DEVICE_RE = re.compile(r'^/dev/[A-Za-z0-9][A-Za-z0-9/_.-]{0,63}$')
DEP_TOKEN_RE = re.compile(
    r'^\s*([a-z0-9][a-z0-9+.-]{0,127})(?::[a-z0-9-]+)?'
    r'(?:\s*\(\s*(<<|<=|=|>=|>>)\s*([0-9][A-Za-z0-9.+:~-]{0,127})\s*\))?\s*$'
)
BAD_SIGNATURE_STATUS = ('BADSIG', 'EXPSIG', 'EXPKEYSIG', 'REVKEYSIG', 'ERRSIG')


def fail(message):
    raise ValueError(message)


class StateBusy(ValueError):
    """Another update operation owns the state lock."""


def clock(now=None):
    return now if now is not None else datetime.now(timezone.utc)


def clean_text(value, limit=500):
    return re.sub(r'[\x00-\x1f\x7f]', ' ', str(value))[:limit]


def safe_env(extra=None):
    env = {'PATH': SAFE_PATH, 'LC_ALL': 'C'}
    if extra:
        env.update(extra)
    return env


# ---------------------------------------------------------------- file helpers

def fsync_dir(path):
    descriptor = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def atomic_write(path, data, mode=0o600, dir_mode=0o700):
    path = Path(path)
    path.parent.mkdir(parents=True, mode=dir_mode, exist_ok=True)
    temporary = path.with_name(f'.{path.name}.{secrets.token_hex(8)}.tmp')
    descriptor = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, mode)
    try:
        with os.fdopen(descriptor, 'wb') as output:
            output.write(data)
            output.flush()
            os.fchmod(output.fileno(), mode)
            os.fsync(output.fileno())
        os.replace(temporary, path)
        fsync_dir(path.parent)
    finally:
        temporary.unlink(missing_ok=True)


def json_bytes(value):
    return (json.dumps(value, indent=2, sort_keys=True) + '\n').encode('utf-8')


def json_write(path, value, mode=0o600, dir_mode=0o700):
    atomic_write(path, json_bytes(value), mode, dir_mode)


def regular_stream(path):
    # No blocking FIFOs or final-component symlink races in caller-owned media.
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    try:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            fail(f'update input is not a regular file: {Path(path).name}')
        return os.fdopen(descriptor, 'rb')
    except BaseException:
        os.close(descriptor)
        raise


def read_regular_bytes(path, limit=LIMIT):
    path = Path(path)
    try:
        with regular_stream(path) as stream:
            data = stream.read(limit + 1)
    except OSError:
        fail(f'missing or symlinked update file: {path.name}')
    if len(data) > limit:
        fail(f'oversized update file: {path.name}')
    return data


def sha256_file(path):
    path = Path(path)
    digest = hashlib.sha256()
    size = 0
    try:
        with regular_stream(path) as stream:
            while chunk := stream.read(65536):
                size += len(chunk)
                if size > ARCHIVE_LIMIT:
                    fail(f'update archive exceeds 1 GiB limit: {path.name}')
                digest.update(chunk)
    except OSError:
        fail(f'missing or symlinked archive: {path.name}')
    return digest.hexdigest(), size


def require_private_entry(path, kind):
    """Staged state must be owned by the trusted uid and not group/other writable."""
    path = Path(path)
    try:
        info = os.lstat(path)
    except OSError:
        fail(f'missing staged update entry: {path.name}')
    wanted = stat.S_ISDIR if kind == 'dir' else stat.S_ISREG
    if not wanted(info.st_mode):
        fail(f'staged update entry has the wrong type: {path.name}')
    if info.st_uid != TRUSTED_UID or info.st_mode & 0o022:
        fail(f'staged update entry is not root-owned and private: {path.name}')


def require_trusted_file(path, what, limit=None):
    """Keyring and pin files: regular, no symlink, trusted owner, not group/other writable."""
    path = Path(path)
    try:
        info = os.lstat(path)
    except OSError:
        fail(f'missing {what}: {path}')
    if not stat.S_ISREG(info.st_mode):
        fail(f'{what} must be a regular non-symlink file: {path}')
    if info.st_uid != TRUSTED_UID or info.st_mode & 0o022:
        fail(f'{what} must be root-owned and not group/other writable: {path}')
    if limit is not None and info.st_size > limit:
        fail(f'oversized {what}')


# ------------------------------------------------------------ bundle directory

class BundleDir:
    """A bundle directory held open by descriptor; every read is O_NOFOLLOW below it."""

    def __init__(self, path, strict=False):
        path = Path(path)
        message = 'update bundle path must be an existing non-symlink directory'
        if not path.is_absolute() or '..' in path.parts:
            fail(message)
        flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
        descriptor = None
        try:
            if strict:
                descriptor = os.open('/', os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
                for part in path.parts[1:]:
                    following = os.open(part, flags, dir_fd=descriptor)
                    os.close(descriptor)
                    descriptor = following
            else:
                descriptor = os.open(path, flags)
        except OSError:
            if descriptor is not None:
                os.close(descriptor)
            fail(message)
        self.fd = descriptor
        self.path = path

    def close(self):
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def _directory_fd(self, parts):
        descriptor = os.dup(self.fd)
        try:
            for part in parts:
                following = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=descriptor)
                os.close(descriptor)
                descriptor = following
            return descriptor
        except OSError:
            os.close(descriptor)
            fail(f'symlinked directory in update bundle: {"/".join(parts)}')

    def open_regular(self, rel):
        parts = rel.split('/')
        if any(part in ('', '.', '..') for part in parts):
            fail(f'unsafe path in update bundle: {rel}')
        parent = self._directory_fd(parts[:-1])
        try:
            descriptor = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=parent)
        except OSError:
            fail(f'missing or symlinked update file: {parts[-1]}')
        finally:
            os.close(parent)
        try:
            if not stat.S_ISREG(os.fstat(descriptor).st_mode):
                fail(f'update input is not a regular file: {parts[-1]}')
            return os.fdopen(descriptor, 'rb')
        except BaseException:
            os.close(descriptor)
            raise

    def exists(self, name):
        try:
            os.stat(name, dir_fd=self.fd, follow_symlinks=False)
            return True
        except FileNotFoundError:
            return False

    def read(self, rel, limit):
        with self.open_regular(rel) as stream:
            data = stream.read(limit + 1)
        if len(data) > limit:
            fail(f'oversized update file: {rel}')
        return data

    def hash(self, rel):
        digest = hashlib.sha256()
        size = 0
        with self.open_regular(rel) as stream:
            while chunk := stream.read(65536):
                size += len(chunk)
                if size > ARCHIVE_LIMIT:
                    fail(f'update archive exceeds 1 GiB limit: {rel}')
                digest.update(chunk)
        return digest.hexdigest(), size

    def copy(self, rel, destination, mode=0o600, *, limit=ARCHIVE_LIMIT):
        """Copy one regular file to a new private destination, hashing the bytes written."""
        digest = hashlib.sha256()
        size = 0
        with self.open_regular(rel) as stream:
            descriptor = os.open(destination, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, mode)
            with os.fdopen(descriptor, 'wb') as target:
                while chunk := stream.read(1024 * 1024):
                    size += len(chunk)
                    if size > limit:
                        maximum = '1 GiB limit' if limit == ARCHIVE_LIMIT else 'signed size'
                        fail(f'update archive exceeds {maximum}: {rel}')
                    digest.update(chunk)
                    target.write(chunk)
                target.flush()
                os.fchmod(target.fileno(), mode)
                os.fsync(target.fileno())
        return digest.hexdigest(), size

    def list_archives(self):
        """Every directory entry named *.deb (any type), so symlinks and strays are seen."""
        found = []
        pending = [((), os.dup(self.fd))]
        entries = 0
        while pending:
            prefix, descriptor = pending.pop()
            try:
                with os.scandir(descriptor) as iterator:
                    for entry in iterator:
                        entries += 1
                        if entries > 4096 or len(prefix) > 8:
                            fail('update bundle has too many entries')
                        rel = '/'.join((*prefix, entry.name))
                        if entry.name.endswith('.deb'):
                            found.append(rel)
                        if entry.is_dir(follow_symlinks=False):
                            try:
                                child = os.open(entry.name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC,
                                                dir_fd=descriptor)
                            except PermissionError:
                                # mkfs.ext4 puts a root-only lost+found on every ext4 stick. The
                                # writer's review cannot read it; staging re-verifies as root, which
                                # can, so a .deb hidden there is still refused before anything stages.
                                if prefix == () and entry.name == 'lost+found':
                                    continue
                                fail(f'unreadable directory in update bundle: {rel}')
                            except OSError:
                                fail(f'symlinked directory in update bundle: {rel}')
                            pending.append(((*prefix, entry.name), child))
            finally:
                os.close(descriptor)
        return found


# -------------------------------------------------------------- version policy

def compare_dpkg_versions(left, op, right):
    if VERSION_RE.fullmatch(left) is None or VERSION_RE.fullmatch(right) is None:
        fail('invalid Debian package version for comparison')
    if op not in ('lt', 'le', 'eq', 'ne', 'ge', 'gt'):
        fail(f'invalid dpkg version operator: {op}')
    res = subprocess.run(
        ['/usr/bin/dpkg', '--compare-versions', left, op, right],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        timeout=5,
        env=safe_env(),
    )
    return res.returncode == 0


def parse_dependency_field(field_text):
    """Parse a Debian Depends/Pre-Depends/Breaks/Conflicts field into OR-clauses."""
    if not field_text or not field_text.strip():
        return []
    clauses = []
    for raw_clause in field_text.split(','):
        raw_clause = raw_clause.strip()
        if not raw_clause:
            continue
        alternatives = []
        for raw_alt in raw_clause.split('|'):
            match = DEP_TOKEN_RE.fullmatch(raw_alt)
            if match is None:
                fail(f'invalid Debian dependency expression: {raw_alt!r}')
            pkg_name, rel, ver = match.groups()
            alternatives.append((pkg_name, rel, ver))
        clauses.append(alternatives)
    return clauses


# ------------------------------------------------------------ signed metadata

def extract_inrelease_payload(raw_bytes):
    text = raw_bytes.decode('utf-8', errors='strict')
    if '\r' in text:
        fail('InRelease must use LF line endings')
    lines = text.splitlines()
    if not lines or lines[0] != '-----BEGIN PGP SIGNED MESSAGE-----':
        fail('invalid InRelease cleartext header')
    idx = 1
    while idx < len(lines) and lines[idx] != '':
        idx += 1
    if idx >= len(lines):
        fail('InRelease missing header separator')
    idx += 1
    body = []
    found_sig = False
    while idx < len(lines):
        line = lines[idx]
        if line == '-----BEGIN PGP SIGNATURE-----':
            found_sig = True
            break
        if line.startswith('- '):
            line = line[2:]
        # Cleartext signatures ignore trailing blanks; parse exactly what was signed.
        body.append(line.rstrip(' \t'))
        idx += 1
    if not found_sig or not body:
        fail('InRelease missing PGP signature block')
    return '\n'.join(body) + '\n'


def load_pinned_signers(path=DEFAULT_SIGNERS):
    """One 40-hex PRIMARY key fingerprint per line; # comments; empty or missing refuses."""
    path = Path(path)
    require_trusted_file(path, 'pinned update signer list', 65536)
    pins = set()
    for raw in read_regular_bytes(path, 65536).decode('utf-8', errors='strict').splitlines():
        line = raw.split('#', 1)[0].strip()
        if not line:
            continue
        if FINGERPRINT_RE.fullmatch(line) is None:
            fail('pinned update signer list contains a line that is not a 40-hex fingerprint')
        pins.add(line.upper())
    if not pins:
        fail('pinned update signer list is empty; no update can be authenticated')
    return pins


def keyring_primary_fingerprints(data):
    """V4 primary-key fingerprints in a binary OpenPGP keyring, in order. gpg is not
    installed on WrOS (only gpgv), so the packets are walked here."""
    primaries, index = [], 0
    while index < len(data):
        header = data[index]
        if not header & 0x80:
            fail('update keyring is not a binary OpenPGP keyring')
        if header & 0x40:  # new format
            tag = header & 0x3F
            if index + 1 >= len(data):
                fail('truncated update keyring')
            first = data[index + 1]
            if first < 192:
                length, index = first, index + 2
            elif first < 224:
                if index + 2 >= len(data):
                    fail('truncated update keyring')
                length, index = ((first - 192) << 8) + data[index + 2] + 192, index + 3
            elif first == 255:
                if index + 5 >= len(data):
                    fail('truncated update keyring')
                length, index = int.from_bytes(data[index + 2:index + 6], 'big'), index + 6
            else:
                fail('partial-length OpenPGP packets are not supported in the update keyring')
        else:  # old format
            tag, kind = (header >> 2) & 0x0F, header & 0x03
            if kind == 3:
                fail('indeterminate-length OpenPGP packets are not supported in the update keyring')
            size = (1, 2, 4)[kind]
            if index + size >= len(data):
                fail('truncated update keyring')
            length, index = int.from_bytes(data[index + 1:index + 1 + size], 'big'), index + 1 + size
        if index + length > len(data):
            fail('truncated update keyring')
        body = data[index:index + length]
        index += length
        if tag in (5, 7):
            fail('update keyring contains secret key material')
        if tag == 6:
            if body[:1] != b'\x04':
                fail('update keyring holds a non-v4 primary key')
            primaries.append(hashlib.sha1(b'\x99' + len(body).to_bytes(2, 'big') + body,
                                          usedforsecurity=False).hexdigest().upper())
    return primaries


def pinned_keyring(data, pins):
    primaries = keyring_primary_fingerprints(data)
    if not primaries or set(primaries) - pins:
        fail('update keyring holds a primary key the signer pin does not name')
    return data


def supplemental_keyring(path, pins, *, retained=False):
    if path is None or not os.path.lexists(path):
        return None
    try:
        limit = KEYRING_LIMIT + 129 if retained else KEYRING_LIMIT
        require_trusted_file(path, 'supplemental update keyring', limit)
        data = read_regular_bytes(path, limit)
        if retained:
            version, separator, data = data.partition(b'\n')
            version = version.decode('ascii')
            if not separator or VERSION_RE.fullmatch(version) is None or len(data) > KEYRING_LIMIT:
                fail('invalid retained update keyring version')
            return version, pinned_keyring(data, pins)
        return pinned_keyring(data, pins)
    except (OSError, ValueError) as exc:
        print(f'wros-update: ignoring {path}: {exc}', file=sys.stderr)
        return None


def verify_signed_metadata(meta, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, package_keyring=None):
    """gpgv against the WrOS keyrings only, then compare the PRIMARY fingerprint to the pins.

    The image keyring and pin are image inputs no package can replace. A `wros`
    package may add PACKAGE_KEYRING to bring a new signing subkey, but only if every
    primary key in it is pinned. The system uses the current package keyring or the
    retained keyring of the newer package it rolled back from. Callers supplying
    their own keyring can opt into a supplemental keyring explicitly.

    meta is {'InRelease': bytes} or {'Release': bytes, 'Release.gpg': bytes}; the very
    bytes verified are the bytes parsed.  Returns (primary_fingerprint, release_text).
    """
    pins = load_pinned_signers(signers)
    keyring = Path(keyring)
    require_trusted_file(keyring, 'update verification keyring')
    retained = None
    if package_keyring is None and keyring == DEFAULT_KEYRING:
        package_keyring = PACKAGE_KEYRING
        retained = supplemental_keyring(DEFAULT_STATE_DIR / RETAINED_KEYRING, pins, retained=True)
    # Once a newer package is installed, use its keyring alone so revoked or
    # retired subkeys do not survive in an indefinitely accumulated keyring.
    extra_data = None
    if retained:
        installed = load_installed_dpkg_database().get('wros', {}).get('version')
        if installed is not None and compare_dpkg_versions(installed, 'lt', retained[0]):
            extra_data = retained[1]
    if extra_data is None:
        extra_data = supplemental_keyring(package_keyring, pins)
    if 'InRelease' in meta:
        names = ['InRelease']
        cmd_tail = ['InRelease']
        release_text = extract_inrelease_payload(meta['InRelease'])
    else:
        names = ['Release', 'Release.gpg']
        cmd_tail = ['Release.gpg', 'Release']
        if b'\r' in meta['Release']:
            fail('Release must use LF line endings')
        release_text = meta['Release'].decode('utf-8', errors='strict')
    with tempfile.TemporaryDirectory(prefix='wros-update-metadata-') as temporary:
        directory = Path(temporary)
        for name in names:
            (directory / name).write_bytes(meta[name])
        extra = []
        if extra_data is not None:
            supplemental = directory / 'supplemental.gpg'
            supplemental.write_bytes(extra_data)
            extra = ['--keyring', str(supplemental)]
        result = subprocess.run(
            ['/usr/bin/gpgv', '--status-fd', '1', '--keyring', str(keyring), *extra, *cmd_tail],
            cwd=directory,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=10,
            env=safe_env(),
        )
    if result.returncode != 0:
        fail('GPG signature verification failed for update bundle')
    goodsig = False
    primaries = []
    for line in result.stdout.splitlines():
        parts = line.split()
        if len(parts) < 2 or parts[0] != '[GNUPG:]':
            continue
        if parts[1] in BAD_SIGNATURE_STATUS:
            fail('gpgv reported a bad, expired or revoked signature on update metadata')
        if parts[1] == 'GOODSIG':
            goodsig = True
        elif parts[1] == 'VALIDSIG':
            # VALIDSIG <signing-fpr> <date> <ts> <expire> <ver> <rsvd> <pk> <hash> <class> <PRIMARY-fpr>
            if len(parts) >= 12 and FINGERPRINT_RE.fullmatch(parts[-1]):
                primaries.append(parts[-1].upper())
    if not goodsig or not primaries:
        fail('gpgv did not confirm a valid signature on update metadata')
    for primary in primaries:
        if primary in pins:
            return primary, release_text
    fail('update signature is not from a pinned WrOS signing key')


def parse_release_time(raw, what):
    try:
        value = parsedate_to_datetime(raw)
    except Exception:
        fail(f'invalid {what} header in signed Release metadata')
    if value is None:
        fail(f'invalid {what} header in signed Release metadata')
    if value.tzinfo is None:
        value = value.replace(tzinfo=timezone.utc)
    return value.astimezone(timezone.utc)


def parse_release(release_text, now=None, suites=PINNED_SUITES):
    fields = {}
    entries = {}
    in_sha256 = False
    for line in release_text.splitlines():
        if line.startswith(' '):
            if not in_sha256:
                continue
            parts = line.split()
            if len(parts) != 3:
                fail('malformed SHA256 entry in signed Release metadata')
            digest, size_str, relpath = parts
            if HEX64_RE.fullmatch(digest) is None or not size_str.isdigit():
                fail('invalid SHA256 digest or byte count in signed Release metadata')
            if relpath.startswith('/') or '..' in Path(relpath).parts:
                fail('unsafe path in signed Release metadata')
            if relpath in entries:
                fail('duplicate SHA256 entry in signed Release metadata')
            entries[relpath] = (digest, int(size_str))
            continue
        in_sha256 = False
        if not line.strip():
            continue
        key, separator, value = line.partition(':')
        if not separator:
            fail('malformed line in signed Release metadata')
        key = key.strip()
        if key == 'SHA256':
            if entries or 'SHA256' in fields:
                fail('duplicate SHA256 block in signed Release metadata')
            fields['SHA256'] = ''
            in_sha256 = True
            continue
        if key in ('Origin', 'Suite', 'Date', 'Valid-Until'):
            if key in fields:
                fail(f'duplicate {key} header in signed Release metadata')
            fields[key] = value.strip()
    if not entries:
        fail('signed Release metadata contains no SHA256 file entries')
    if fields.get('Origin') != PINNED_ORIGIN:
        fail('signed Release metadata Origin is not WrOS')
    if fields.get('Suite') not in suites:
        fail('signed Release metadata Suite is not an accepted WrOS update suite')
    if 'Date' not in fields or 'Valid-Until' not in fields:
        fail('signed Release metadata requires both Date and Valid-Until')
    reference = clock(now)
    date = parse_release_time(fields['Date'], 'Date')
    until = parse_release_time(fields['Valid-Until'], 'Valid-Until')
    if date > reference + CLOCK_SKEW:
        fail('signed Release metadata Date is in the future')
    if until <= reference:
        fail('signed Release metadata has expired (Valid-Until passed)')
    if until <= date:
        fail('signed Release metadata Valid-Until is not after Date')
    if until - date > MAX_VALIDITY:
        fail('signed Release metadata Valid-Until is more than 30 days after Date')
    return {'suite': fields['Suite'], 'origin': fields['Origin'], 'date': date,
            'valid_until': until, 'entries': entries}


# ---------------------------------------------------------------- dpkg policy

def load_installed_dpkg_database(dpkg_dir=DEFAULT_DPKG_DIR):
    status_file = Path(dpkg_dir) / 'status'
    installed = {}
    if not os.path.lexists(status_file):
        return installed
    text = read_regular_bytes(status_file, LIMIT).decode('utf-8', errors='replace')
    for stanza in text.split('\n\n'):
        if not stanza.strip():
            continue
        fields = {}
        for line in stanza.splitlines():
            if line.startswith((' ', '\t')) or ':' not in line:
                continue
            key, _, val = line.partition(':')
            fields[key.strip()] = val.strip()
        name = fields.get('Package', '')
        status = fields.get('Status', '')
        version = fields.get('Version', '')
        if not name or not version:
            continue
        if status in ('install ok installed', 'hold ok installed'):
            provides = []
            for clause in parse_dependency_field(fields.get('Provides', '')):
                for prov_name, _, prov_ver in clause:
                    provides.append((prov_name, prov_ver))
            installed[name] = {
                'version': version,
                'held': status == 'hold ok installed',
                'provides': provides,
            }
    return installed


# --------------------------------------------------------------- bundle verify

def check_bundle_path(value, prefixes=ALLOWED_MEDIA_PREFIXES):
    """Strict token check for writer-typed bundle paths handed to a root helper."""
    if not isinstance(value, str) or not 2 <= len(value) <= 1024 or not value.startswith('/'):
        fail('update bundle path must be an absolute path')
    for part in value.split('/')[1:]:
        if part in ('', '.', '..') or BUNDLE_COMPONENT_RE.fullmatch(part) is None:
            fail('update bundle path contains an unsupported component')
    if prefixes is not None and not any(value.startswith(prefix) and len(value) > len(prefix)
                                        for prefix in prefixes):
        fail('update bundle path is outside the allowed removable-media locations')
    return value


def review_id_of(meta, packages_bytes):
    if 'InRelease' in meta:
        signed = meta['InRelease']
    else:
        signed = meta['Release'] + b'\0' + meta['Release.gpg']
    return hashlib.sha256(signed + b'\0' + packages_bytes).hexdigest()


def default_runner(command, *, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE):
    return subprocess.run(
        command,
        stdin=stdin,
        stdout=stdout,
        stderr=subprocess.PIPE,
        text=True,
        timeout=1800,
        env=safe_env({'DEBIAN_FRONTEND': 'noninteractive'}),
    )


# ----------------------------------------------------------------- dpkg locks

def owned_trigger(trigger_path, staged_dir):
    trigger_path = Path(trigger_path)
    return trigger_path.is_symlink() and os.readlink(trigger_path) == str(Path(staged_dir))


# ------------------------------------------------------- journal and status

def parse_iso(value, what):
    try:
        parsed = datetime.fromisoformat(value)
    except (TypeError, ValueError):
        fail(f'invalid {what} timestamp')
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=timezone.utc)
    return parsed.astimezone(timezone.utc)


def read_boot_id():
    try:
        return Path('/proc/sys/kernel/random/boot_id').read_text(encoding='ascii').strip()
    except OSError:
        return ''


def unresolved_failure(records):
    """Latest transaction whose last record is failed/interrupted (never hidden by newer records)."""
    last = {}
    for record in records:
        last[record.get('transaction_id')] = record
    bad = [r for r in last.values() if r['state'] in ('failed', 'interrupted')]
    return max(bad, key=lambda r: r['seq']) if bad else None


class Store:
    """Private update state (0711 dir, 0600 files) plus a 0755/0644 public status mirror."""

    def __init__(self, state_dir):
        self.dir = Path(state_dir)
        self.journal_path = self.dir / 'journal.jsonl'
        self.public_dir = self.dir / 'public'
        self.status_path = self.public_dir / 'status.json'
        self.replay_path = self.dir / 'replay.json'
        self.probation_path = self.dir / 'probation.json'  # an update not yet proven to start
        self.staged = self.dir / 'staged'
        self.installed = self.dir / 'installed'  # the tree of the update installed last
        self.previous = self.dir / 'previous'  # the one it replaced: what going back installs
        self.work = self.dir / 'work'
        self.lock_path = self.dir / '.lock'

    def prepare(self):
        if self.dir.is_symlink():
            fail('unsafe symlinked update state directory')
        self.dir.mkdir(parents=True, exist_ok=True)
        os.chmod(self.dir, 0o711)  # traversable so the public mirror is reachable; not listable
        self.public_dir.mkdir(exist_ok=True)
        os.chmod(self.public_dir, 0o755)

    @contextmanager
    def exclusive(self):
        """Non-blocking flock; the kernel drops it when the owner dies, which is how reconcile
        distinguishes a crashed 'applying' transaction from a running one."""
        self.prepare()
        descriptor = os.open(self.lock_path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
        try:
            try:
                fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                raise StateBusy('another update operation is in progress') from None
            yield
        finally:
            os.close(descriptor)

    def records(self):
        if not os.path.lexists(self.journal_path):
            return []
        data = read_regular_bytes(self.journal_path, JOURNAL_LIMIT)
        records = []
        for line in data.decode('utf-8', errors='replace').splitlines():
            try:
                value = json.loads(line)
            except ValueError:
                continue  # a torn final line from a crash is ignored, never trusted
            if (isinstance(value, dict) and value.get('state') in JOURNAL_STATES
                    and isinstance(value.get('seq'), int) and isinstance(value.get('transaction_id'), str)):
                records.append(value)
        return records

    def append(self, state, tx_id, when, **fields):
        """Append one durable record: fsync the file, then the directory."""
        self.prepare()
        records = self.records()
        if len(records) >= JOURNAL_COMPACT_AT:
            records = self.compact(records)
        seq = records[-1]['seq'] + 1 if records else 1
        record = {'version': 1, 'seq': seq, 'state': state, 'transaction_id': tx_id,
                  'recorded_at_utc': when.isoformat()} | fields
        line = (json.dumps(record, sort_keys=True) + '\n').encode('utf-8')
        torn = False
        if os.path.lexists(self.journal_path):
            existing = read_regular_bytes(self.journal_path, JOURNAL_LIMIT)
            torn = bool(existing) and not existing.endswith(b'\n')
        descriptor = os.open(self.journal_path, os.O_WRONLY | os.O_APPEND | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
        try:
            os.write(descriptor, (b'\n' if torn else b'') + line)
            os.fsync(descriptor)
        finally:
            os.close(descriptor)
        fsync_dir(self.dir)
        return record

    def compact(self, records):
        """Bounded history: the newest records plus everything for unresolved failures."""
        keep_tx = set()
        pending = unresolved_failure(records)
        if pending is not None:
            keep_tx.add(pending['transaction_id'])
        kept = [r for index, r in enumerate(records)
                if index >= len(records) - JOURNAL_KEEP or r['transaction_id'] in keep_tx]
        atomic_write(self.journal_path, b''.join((json.dumps(r, sort_keys=True) + '\n').encode() for r in kept))
        return kept

    def last_applied(self):
        if not os.path.lexists(self.replay_path):
            return None
        try:
            value = json.loads(read_regular_bytes(self.replay_path, 4096).decode('utf-8'))
            return parse_iso(value['date'], 'last applied')
        except (ValueError, KeyError, TypeError):
            fail('update replay state is unreadable; refusing to continue')

    def record_applied(self, date, tx_id, review_id):
        json_write(self.replay_path, {'version': 1, 'date': date.isoformat(), 'transaction_id': tx_id,
                                      'review_id': review_id})

    def status_fields(self, status, latest):
        """Add platform-specific fields to the public status before it is written."""
        return {}

    def publish(self, trigger_path=None, records=None):
        """Mirror the derived state to public/status.json (best effort never blocks a transaction)."""
        try:
            records = self.records() if records is None else records
            staged_valid = bool(trigger_path) and self.staged.is_dir() and owned_trigger(trigger_path, self.staged)
            status = summarize(records, staged_valid)
            applied = self.last_applied()
            status['last_applied_date'] = applied.isoformat() if applied else None
            status['previous_version'] = kept_version(self.previous)
            status['probation'] = os.path.lexists(self.probation_path)
            last = records[-1] if records else {}
            status['went_back'] = last.get('state') == 'completed' and last.get('rollback') is True
            status['went_back_automatically'] = status['went_back'] and last.get('automatic') is True
            status.update(self.status_fields(status, last))
            self.prepare()
            atomic_write(self.status_path, json_bytes(status), mode=0o644, dir_mode=0o755)
        except (OSError, ValueError):
            pass


def compact_record(record):
    out = {key: record[key] for key in ('seq', 'state', 'transaction_id', 'recorded_at_utc') if key in record}
    if record.get('error'):
        out['error'] = clean_text(record['error'])
    return out


def summarize(records, staged_valid):
    latest = records[-1] if records else None
    state = 'idle'
    tx_id = None
    packages = []
    error = None
    last_state = None
    recorded = None
    if latest is not None:
        last_state = latest['state']
        recorded = latest.get('recorded_at_utc')
        if last_state == 'staged':
            state = 'staged' if staged_valid else 'idle'
        elif last_state != 'cancelled':
            state = last_state
        if state != 'idle':
            tx_id = latest['transaction_id']
            packages = [clean_text(p, 200) for p in latest.get('packages', [])[:MAX_PACKAGES] if isinstance(p, str)]
        if last_state in ('failed', 'interrupted'):
            error = clean_text(latest.get('error', ''))
    pending = unresolved_failure(records)
    return {
        'version': 1,
        'update_state': state,
        'last_state': last_state,
        'transaction_id': tx_id,
        'recorded_at_utc': recorded,
        'packages': packages,
        'error': error,
        'unresolved_failure': compact_record(pending) if pending else None,
        'history': [compact_record(r) for r in records[-8:]],
    }


def read_public_status(state_dir):
    path = Path(state_dir) / 'public' / 'status.json'
    try:
        value = json.loads(read_regular_bytes(path, 65536).decode('utf-8'))
    except (ValueError, OSError):
        return None
    if not isinstance(value, dict) or value.get('update_state') not in UPDATE_STATES:
        return None
    return value


# --------------------------------------------------------- stage / cancel

def clear_partials(store):
    cleared = False
    if store.dir.is_dir():
        for entry in sorted([*store.dir.glob('staged.*.partial'), *store.dir.glob('*.discard')]):
            if entry.is_symlink() or not entry.is_dir():
                entry.unlink(missing_ok=True)
            else:
                shutil.rmtree(entry, ignore_errors=True)
            cleared = True
    return cleared


def remove_staged(store):
    if store.staged.is_symlink():
        store.staged.unlink()
    elif store.staged.exists():
        shutil.rmtree(store.staged, ignore_errors=True)
    if store.dir.is_dir():
        fsync_dir(store.dir)


def kept_version(tree):
    """'0.1.0~rc5' for a kept tree holding the wros package (the usual update), else each
    package's label; None when there is none. Settings and recovery say "Go back to <this>"."""
    try:
        require_private_entry(tree, 'dir')
        manifest = json.loads(read_regular_bytes(tree / 'manifest.json', 262144).decode('utf-8'))
        packages = manifest['packages']
        wros = [p for p in packages if p.get('name') == 'wros' and isinstance(p.get('version'), str)]
        if wros:  # bundles since rc11 also carry Debian dependencies; the version is WrOS's
            return clean_text(wros[0]['version'], 200) or None
        return ', '.join(clean_text(label, 200) for label in package_labels(packages)) or None
    except (ValueError, OSError, KeyError, TypeError):
        return None


def keep_installed(store):
    """The applied tree becomes installed/ and the one it replaced previous/; only one is kept.

    Renames only, each made durable before the next. A crash leaves the old pair, or previous/
    plus a completed staged/ that reconcile finishes keeping, plus at most a *.discard
    directory that clear_partials removes.
    """
    discard = store.dir / 'previous.discard'
    if os.path.lexists(discard):
        shutil.rmtree(discard, ignore_errors=True)
    if store.installed.is_dir() and not store.installed.is_symlink():
        if os.path.lexists(store.previous):
            os.rename(store.previous, discard)
            fsync_dir(store.dir)
        os.rename(store.installed, store.previous)
        fsync_dir(store.dir)
    elif os.path.lexists(store.installed):
        store.installed.unlink()
    os.rename(store.staged, store.installed)
    fsync_dir(store.dir)
    shutil.rmtree(discard, ignore_errors=True)


def keep_gone_back(store):
    """After going back: the staged copy of previous/ becomes installed/, and nothing is previous.

    The tree gone back from is discarded first, so a crash leaves installed/ missing at worst,
    which finish_keeping restores from staged/.
    """
    discard = store.dir / 'installed.discard'
    if os.path.lexists(discard):
        shutil.rmtree(discard, ignore_errors=True)
    if os.path.lexists(store.installed):
        os.rename(store.installed, discard)
        fsync_dir(store.dir)
    os.rename(store.staged, store.installed)
    fsync_dir(store.dir)
    for leftover in (store.previous, discard):
        shutil.rmtree(leftover, ignore_errors=True)
    fsync_dir(store.dir)


def start_probation(store, tx_id):
    """A new update is on probation until the writing app reports that it drew its first screen."""
    json_write(store.probation_path, {'version': 1, 'transaction_id': tx_id, 'failed_logins': 0,
                                      'started_boot': None})


def end_probation(store):
    if os.path.lexists(store.probation_path):
        store.probation_path.unlink()
        fsync_dir(store.dir)


def read_probation(store):
    """The probation record, or None; an unreadable one is dropped (never a reason to go back)."""
    if not os.path.lexists(store.probation_path):
        return None
    try:
        value = json.loads(read_regular_bytes(store.probation_path, 4096).decode('utf-8'))
        if (isinstance(value, dict) and value.get('version') == 1 and isinstance(value.get('failed_logins'), int)
                and (value.get('started_boot') is None or isinstance(value.get('started_boot'), str))):
            return value
    except (ValueError, OSError):
        pass
    end_probation(store)
    return None


def report_health(what, *, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER):
    """'started' when a writer's session begins, 'ready' when the writing app drew its first screen.

    Only meaningful during probation; otherwise nothing is recorded.
    """
    if what not in ('started', 'ready'):
        fail('usage: wros-update-healthy started|ready')
    store = Store(state_dir)
    try:
        with store.exclusive():
            probation = read_probation(store)
            if probation is None:
                return {'status': 'none', 'message': 'No new version is waiting to prove it starts.'}
            if what == 'ready':
                end_probation(store)
            else:
                json_write(store.probation_path, probation | {'started_boot': read_boot_id()})
            store.publish(Path(trigger_path))
            return {'status': what, 'message': 'This WrOS version starts the writing app.' if what == 'ready'
                    else 'Login recorded while this WrOS version proves it starts.'}
    except StateBusy:
        return {'status': 'busy', 'message': 'An update operation is running; nothing was recorded.'}


def finish_keeping(store, records, trigger_path):
    """After a crash inside keep_installed: a completed transaction's tree still in staged/."""
    if (os.path.lexists(trigger_path) or os.path.lexists(store.installed) or not store.staged.is_dir()
            or not records or records[-1]['state'] != 'completed'):
        return
    try:
        manifest = json.loads(read_regular_bytes(store.staged / 'manifest.json', 262144).decode('utf-8'))
    except (ValueError, OSError):
        return
    if isinstance(manifest, dict) and manifest.get('transaction_id') == records[-1]['transaction_id']:
        os.rename(store.staged, store.installed)
        fsync_dir(store.dir)


def unlink_trigger(trigger_path):
    trigger_path = Path(trigger_path)
    if trigger_path.is_symlink() or trigger_path.is_file():
        trigger_path.unlink()
    fsync_dir(trigger_path.parent)


def package_labels(entries):
    return [f'{p["name"]} {p["version"]}' for p in entries]


# -------------------------------------------------------- app-only updates

def cancel_staged(*, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER, now=None):
    """Cancel only while staged. Never touches a running apply or a foreign /system-update."""
    store = Store(state_dir)
    trigger_path = Path(trigger_path)
    when = clock(now)
    try:
        with store.exclusive():
            records = store.records()
            latest = records[-1] if records else None
            state = latest['state'] if latest else None
            ours = owned_trigger(trigger_path, store.staged)
            cleared = clear_partials(store)
            if state == 'applying':
                store.publish(trigger_path, records)
                return {'status': 'none', 'message': 'An update was already started and cannot be cancelled; '
                                                     'repair will resolve an interrupted one.'}
            if state == 'staged' and ours and store.staged.is_dir():
                unlink_trigger(trigger_path)
                store.append('cancelled', latest['transaction_id'], when, packages=latest.get('packages', []))
                remove_staged(store)
                store.publish(trigger_path)
                return {'status': 'cancelled', 'message': 'The staged update was cancelled; nothing was installed.'}
            retained = state in ('failed', 'interrupted')
            if store.staged.exists() and not retained and not ours:
                remove_staged(store)
                if state == 'staged':
                    store.append('cancelled', latest['transaction_id'], when, note='cleared incomplete staging')
                store.publish(trigger_path)
                return {'status': 'cancelled', 'message': 'Cleared an incomplete staged update.'}
            if cleared:
                store.publish(trigger_path)
                return {'status': 'cancelled', 'message': 'Cleared an incomplete staged update.'}
            return {'status': 'none', 'message': 'No staged update to cancel.'}
    except StateBusy:
        return {'status': 'none', 'message': 'Another update operation is running; nothing was cancelled.'}


# --------------------------------------------------------------------- media

def decode_mountinfo_path(token):
    return re.sub(r'\\([0-7]{3})', lambda m: chr(int(m.group(1), 8)), token)


def parse_mountinfo(mountinfo_text):
    mounts = {}
    for line in mountinfo_text.splitlines():
        if ' - ' not in line:
            continue
        left, _, right = line.partition(' - ')
        left_parts = left.split()
        right_parts = right.split()
        if len(left_parts) < 5 or len(right_parts) < 2:
            continue
        mountpoint = decode_mountinfo_path(left_parts[4])
        fstype = right_parts[0]
        source = decode_mountinfo_path(right_parts[1])
        mounts[mountpoint] = (fstype, source)
    return mounts


def find_update_media(*, runner=None, media_root=DEFAULT_MEDIA_ROOT, mountinfo_text=None,
                      label=MEDIA_LABEL):
    """Mount the block device with the requested label read-only under media_root/<n>."""
    run = runner or default_runner
    media_root = Path(media_root)
    listing = run(['/usr/bin/lsblk', '-rn', '-o', 'PATH,FSTYPE,LABEL,TYPE'])
    if listing.returncode != 0:
        fail('cannot list block devices')
    candidates = []
    for line in listing.stdout.splitlines():
        fields = line.split(' ')
        if len(fields) != 4:
            continue
        path, fstype, device_label, kind = fields
        if (device_label == label and fstype in MEDIA_FILESYSTEMS and kind in ('part', 'disk', 'rom', 'loop')
                and DEVICE_RE.fullmatch(path) is not None):
            candidates.append((path, fstype))
    if not candidates:
        return {'status': 'none'}
    if mountinfo_text is None:
        mountinfo_text = Path('/proc/self/mountinfo').read_text(encoding='utf-8', errors='replace')
    mounts = parse_mountinfo(mountinfo_text)
    for mountpoint, (_, source) in sorted(mounts.items()):
        if any(source == path for path, _ in candidates) and Path(mountpoint).parent == media_root:
            return {'status': 'mounted', 'path': mountpoint}
    path, fstype = sorted(candidates)[0]
    # The launchers run under umask 077, which turns a requested 0755 into 0700; the review
    # runs as the writer and must traverse to the bundle, so set the modes explicitly.
    created = [p for p in (*reversed(media_root.parents), media_root) if not p.exists()]
    media_root.mkdir(parents=True, exist_ok=True)
    for directory in dict.fromkeys((*created, media_root)):
        os.chmod(directory, 0o755)
    for index in range(16):
        target = media_root / str(index)
        if str(target) not in mounts and not target.exists():
            break
    else:
        fail('too many update media mounts')
    target.mkdir()
    os.chmod(target, 0o755)
    # vfat has no owners or modes of its own: without masks it takes the helper's umask.
    options = 'ro,nodev,nosuid,noexec' + {'ext4': ',noload', 'vfat': ',dmask=0022,fmask=0133'}.get(fstype, '')
    mounted = run(['/usr/bin/mount', '-t', fstype, '-o', options, '--', path, str(target)])
    if mounted.returncode != 0:
        target.rmdir()
        fail('could not mount the update media read-only')
    return {'status': 'mounted', 'path': str(target)}


# ----------------------------------------------------------- online updates

class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """The update URL is fixed; a redirect anywhere else is refused, not followed."""

    def redirect_request(self, *args, **kwargs):
        return None


def http_get(url, limit, opener=None, timeout=ONLINE_TIMEOUT, seen=None):
    """GET with a size cap. Network and HTTP failures raise OSError (URLError). `seen` receives
    the server's Date header, to tell a lapsed signature from a wrong local clock."""
    opener = opener or urllib.request.build_opener(_NoRedirect)
    with opener.open(url, timeout=timeout) as response:
        if getattr(response, 'status', 200) != 200:
            raise urllib.error.URLError(f'HTTP {response.status}')
        if seen is not None:
            seen['date'] = response.headers.get('Date')
        data = response.read(limit + 1)
    if len(data) > limit:
        fail('update server response exceeds the expected size')
    return data


CLOCK_FAILURES = ('Date is in the future', 'has expired (Valid-Until passed)')
# No correct clock reads earlier than this release. Before it, gpgv refuses the signing key
# as created in the future and TLS refuses certificates: the clock is at fault, not the files.
CLOCK_FLOOR = datetime(2026, 11, 1, tzinfo=timezone.utc)
SERVER_CLOCK_TOLERANCE = timedelta(hours=1)
CLOCK_TLS_CODES = (9, 10)  # X509_V_ERR_CERT_NOT_YET_VALID, X509_V_ERR_CERT_HAS_EXPIRED


def tls_clock_failure(exc):
    """A TLS certificate refused as not yet valid or expired: the local clock is wrong."""
    reason = getattr(exc, 'reason', exc)
    return isinstance(reason, ssl.SSLCertVerificationError) and getattr(reason, 'verify_code', None) in CLOCK_TLS_CODES


def server_agrees(seen, moment):
    """The update server's Date header is within an hour of this clock."""
    try:
        server = parsedate_to_datetime(seen.get('date') or '')
    except (TypeError, ValueError):
        return False
    return server.tzinfo is not None and abs(server - moment) <= SERVER_CLOCK_TOLERANCE


def reserved_role(environ, marker):
    """run-offline-boot and reconcile exist only for systemd PID 1 children; never via pkexec."""
    if (os.geteuid() != 0 or os.getppid() != 1 or 'PKEXEC_UID' in environ
            or environ.get(marker) != '1'):
        fail(UNAVAILABLE)
