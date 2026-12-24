"""WrOS NixOS update engine: authenticated binary-cache bundles, crash-consistent staging, generation switch and rollback.

Imports the unchanged OpenPGP trust, append-only journal, probation, media mount, and
public status mirror from os/scripts/wros-update-engine.py, while replacing APT/dpkg
package solving with verified Nix binary-cache import (`nix --extra-experimental-features
nix-command copy --from file://<cache> --no-check-sigs <toplevel>`), system profile
generation switching, boot-loader installation, explicit GC roots for running, previous,
and staged closures, and generation pruning + garbage collection once a new version is
marked healthy.
"""
from concurrent.futures import CancelledError, ThreadPoolExecutor, as_completed
from contextlib import ExitStack, contextmanager, suppress
from datetime import datetime, timedelta, timezone
import errno
import hashlib
import http.client
import fcntl
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import ssl
import stat
import struct
import subprocess
import sys
import syslog
import tempfile
from threading import Event, Lock
import time
import urllib.error
import urllib.parse
import urllib.request


def _load_debian_engine():
    here = Path(__file__).resolve().parent
    candidates = [
        here / 'debian_engine.py',
        here.parents[1] / 'os/scripts/wros-update-engine.py',
        Path('/usr/lib/wros-update/debian_engine.py'),
    ]
    for candidate in candidates:
        if candidate.is_file():
            loader = importlib.machinery.SourceFileLoader('wros_debian_update_engine', str(candidate))
            spec = importlib.util.spec_from_loader(loader.name, loader)
            module = importlib.util.module_from_spec(spec)
            loader.exec_module(module)
            return module
    raise RuntimeError('could not locate base WrOS update engine module')


_base = _load_debian_engine()

LIMIT = _base.LIMIT
ARCHIVE_LIMIT = 1536 * 1024 * 1024
DEFAULT_KEYRING = Path('/etc/wros/update-trust/wros-archive-keyring.gpg')
DEFAULT_SIGNERS = Path('/etc/wros/update-trust/update-signers')
PACKAGE_KEYRING = Path('/etc/wros/update-trust/wros-archive-keyring.gpg')
KEYRING_LIMIT = _base.KEYRING_LIMIT
RETAINED_KEYRING = _base.RETAINED_KEYRING
DEFAULT_STATE_DIR = _base.DEFAULT_STATE_DIR
DEFAULT_TRIGGER = _base.DEFAULT_TRIGGER
DEFAULT_MEDIA_ROOT = _base.DEFAULT_MEDIA_ROOT
MEDIA_LABEL = _base.MEDIA_LABEL
MEDIA_FILESYSTEMS = _base.MEDIA_FILESYSTEMS
DEBIAN_ONLINE_URL = _base.ONLINE_URL
ONLINE_URL = 'https://j5cfk7qm49-web.github.io/WrOS/nixos-updates/'
# Thin bundles (rc23, #169): upstream packages are listed in the signed manifest under their
# cache.nixos.org address and fetched from there, checked like every other file. The system
# configuration may name another base to fetch them from (a VM test's local copy); the manifest
# itself only ever names cache.nixos.org.
UPSTREAM_URL = 'https://cache.nixos.org/'
DEFAULT_UPSTREAM_FILE = Path('/etc/wros/update-upstream-url')
ONLINE_CACHE = _base.ONLINE_CACHE
FIRMWARE_CACHE = ONLINE_CACHE.with_name('firmware')
ONLINE_TIMEOUT = _base.ONLINE_TIMEOUT
ALLOWED_MEDIA_PREFIXES = _base.ALLOWED_MEDIA_PREFIXES
PINNED_ORIGIN = _base.PINNED_ORIGIN
PINNED_SUITES = ('wros-nixos-updates',)
ACCEPTED_ARCHITECTURES = ('x86_64-linux', 'amd64')
MAX_VALIDITY = timedelta(days=30)
MAX_STAGED_AGE = timedelta(days=30)
CLOCK_SKEW = timedelta(minutes=5)
BOOT_CLOCK_SKEW = timedelta(hours=1)
PROBATION_FAILED_LOGINS = 2
LAUNCHER_VERBS = ('stage', 'cancel', 'repair', 'media', 'fetch', 'apply', 'rollback', 'healthy', 'firmware')
TRUSTED_UID = _base.TRUSTED_UID
SAFE_PATH = '/usr/sbin:/usr/bin:/sbin:/bin'
MANIFEST_VERSION = 2
MIN_FREE_BYTES = 512 * 1024 * 1024
UNAVAILABLE = _base.UNAVAILABLE

DEFAULT_PROFILE = Path('/nix/var/nix/profiles/system')
DEFAULT_CURRENT_SYSTEM = Path('/run/current-system')
DEFAULT_BOOTED_SYSTEM = Path('/run/booted-system')
DEFAULT_BOOTED_GENERATIONS = Path('/var/lib/wros/booted-generations')
DEFAULT_FAILED_GENERATIONS = Path('/var/lib/wros-update/failed-generations')
DEFAULT_GCROOTS_DIR = Path('/nix/var/nix/gcroots/wros')
DEFAULT_VERSION_FILE = Path('/etc/wros/version')
FIRMWARE_TOOL = DEFAULT_CURRENT_SYSTEM / 'sw/bin/wros-firmware'
SYSTEMCTL = '/run/current-system/sw/bin/systemctl'
STICK_READER = '/usr/libexec/wros-stick-reader'
SYSTEMD_RUN = '/usr/bin/systemd-run'
STICK_READER_TIMEOUT = 180
STICK_READER_MISSING_EXIT = 3
FIRMWARE_SETS = Path('/nix/var/wros/firmware')
LIVE_MEDIA_LABEL = 'WROS_LIVE'
FIRMWARE_CONNECTION_ERRORS = (urllib.error.URLError, ConnectionError, TimeoutError, ssl.SSLError,
                              http.client.HTTPException)
CLOSURE_MANIFEST_NAME = 'closure-manifest.json'
STORE_PATH_RE = re.compile(r'^/nix/store/[0-9a-df-np-sv-z]{32}-[A-Za-z0-9._+?=-]+$')
CACHE_REL_RE = re.compile(
    r'^cache/(?:nix-cache-info|[0-9a-df-np-sv-z]{32}\.narinfo|nar/[0-9a-df-np-sv-z0-9A-Za-z._-]+\.nar(?:\.zst|\.xz)?)$'
)
RELEASE_ASSET_URL_RE = re.compile(
    r'^https://github\.com/j5cfk7qm49-web/WrOS/releases/download/v[0-9A-Za-z.+~-]+/[A-Za-z0-9._-]+$'
)
UPSTREAM_URL_RE = re.compile(
    r'^https://cache\.nixos\.org/(?:[0-9a-df-np-sv-z]{32}\.narinfo|nar/[0-9a-df-np-sv-z]{52}\.nar(?:\.xz|\.zst)?)$'
)


def upstream_base(path=DEFAULT_UPSTREAM_FILE):
    """Where to fetch cache.nixos.org's files from: cache.nixos.org itself, unless the (root-owned)
    system configuration names another http(s) base ending in '/'."""
    try:
        value = Path(path).read_text(encoding='utf-8').strip()
    except OSError:
        return UPSTREAM_URL
    if re.fullmatch(r'https?://[A-Za-z0-9.:\[\]-]+(?:/[A-Za-z0-9._~-]+)*/', value):
        return value
    fail(f'{path} must name an http(s) address ending in /')
HEX64_RE = _base.HEX64_RE
HEX32_RE = _base.HEX32_RE
PKEXEC_UID_RE = _base.PKEXEC_UID_RE

fail = _base.fail
StateBusy = _base.StateBusy
clock = _base.clock
clean_text = _base.clean_text
safe_env = _base.safe_env
fsync_dir = _base.fsync_dir
atomic_write = _base.atomic_write
json_bytes = _base.json_bytes
json_write = _base.json_write
regular_stream = _base.regular_stream
read_regular_bytes = _base.read_regular_bytes
sha256_file = _base.sha256_file
require_private_entry = _base.require_private_entry
require_trusted_file = _base.require_trusted_file
load_pinned_signers = _base.load_pinned_signers
keyring_primary_fingerprints = _base.keyring_primary_fingerprints
verify_signed_metadata = _base.verify_signed_metadata
parse_release_time = _base.parse_release_time
parse_release = _base.parse_release
parse_iso = _base.parse_iso
read_boot_id = _base.read_boot_id
class Store(_base.Store):
    """The Debian engine's state store; on NixOS "the version going back installs", as Settings
    and the recovery menu show it, is the previous system generation's when there is one."""

    def status_fields(self, status, latest):
        fields = {}
        try:
            target = previous_generation(DEFAULT_PROFILE)
        except (OSError, ValueError):
            target = None
        if target is not None:
            fields['previous_version'] = target[2]
        if (status['update_state'] == 'staged' and latest.get('transaction_id') == status['transaction_id']
                and latest.get('firmware_missing')):
            try:
                fields['firmware_missing'] = sorted(firmware_names(latest, 'firmware_missing'))
            except ValueError:
                pass
        if status['update_state'] == 'failed' and latest.get('transaction_id') == status['transaction_id']:
            if (isinstance(latest.get('cleaned_generations'), list)
                    and all(isinstance(n, int) for n in latest['cleaned_generations'])):
                fields['cleaned_generations'] = latest['cleaned_generations']
            if (isinstance(latest.get('cleanup_errors'), list)
                    and all(isinstance(e, str) for e in latest['cleanup_errors'])):
                fields['cleanup_errors'] = latest['cleanup_errors']
        return fields
summarize = _base.summarize
read_public_status = _base.read_public_status
clear_partials = _base.clear_partials
remove_staged = _base.remove_staged
keep_installed = _base.keep_installed
start_probation = _base.start_probation
end_probation = _base.end_probation
read_probation = _base.read_probation
finish_keeping = _base.finish_keeping
owned_trigger = _base.owned_trigger
unlink_trigger = _base.unlink_trigger
find_update_media = _base.find_update_media
parse_mountinfo = _base.parse_mountinfo
http_get = _base.http_get
tls_clock_failure = _base.tls_clock_failure
server_agrees = _base.server_agrees
CLOCK_FAILURES = _base.CLOCK_FAILURES
CLOCK_FLOOR = _base.CLOCK_FLOOR
def continue_boot_after_failure(run=None):
    """A failed or unverified offline update must not leave the machine stalled in
    system-update.target. Its trigger is already gone, so isolate graphical.target
    (which runs wros-update-reconcile before greetd). If that fails, fall back to
    rebooting into the current generation."""
    run = run or subprocess.run
    print('wros-update: continuing boot into graphical.target', file=sys.stderr, flush=True)
    try:
        result = run(
            [SYSTEMCTL, '--no-block', 'isolate', 'graphical.target'],
            stdin=subprocess.DEVNULL, capture_output=True, text=True,
            timeout=15, check=False, env=safe_env(),
        )
    except (OSError, subprocess.SubprocessError) as exc:
        reason = str(exc)
    else:
        if result.returncode == 0:
            return
        reason = _tail(result)
    print(
        f'wros-update: continuing boot into graphical.target failed ({reason}); '
        'falling back to reboot into the current version',
        file=sys.stderr, flush=True,
    )
    try:
        reboot = run(
            [SYSTEMCTL, '--no-block', 'reboot'],
            stdin=subprocess.DEVNULL, capture_output=True, text=True,
            timeout=15, check=False, env=safe_env(),
        )
    except (OSError, subprocess.SubprocessError) as exc:
        print(f'wros-update: fallback reboot failed ({exc})', file=sys.stderr, flush=True)
    else:
        if reboot.returncode != 0:
            print(f'wros-update: fallback reboot failed ({_tail(reboot)})',
                  file=sys.stderr, flush=True)
reserved_role = _base.reserved_role


def resolve_trust_anchor(path):
    """Resolve a store-backed /etc/wros/update-trust symlink to its immutable /nix/store regular file."""
    p = Path(path)
    try:
        if p.is_symlink():
            resolved = p.resolve(strict=True)
            if str(resolved).startswith('/nix/store/'):
                return resolved
    except OSError:
        pass
    return p


def _split_debian_version(version):
    if not isinstance(version, str) or not version or _base.VERSION_RE.fullmatch(version) is None:
        fail(f'invalid version string: {version!r}')
    epoch = 0
    rest = version
    if ':' in rest:
        epoch_str, rest = rest.split(':', 1)
        if not epoch_str.isdigit():
            fail(f'invalid version epoch: {version!r}')
        epoch = int(epoch_str)
    if '-' in rest:
        upstream, debian = rest.rsplit('-', 1)
    else:
        upstream, debian = rest, '0'
    return epoch, upstream, debian


def _char_order(ch):
    if ch == '~':
        return -1
    if ch == '':
        return 0
    if ch.isalpha():
        return ord(ch)
    return ord(ch) + 256


def _compare_part(left, right):
    i = 0
    j = 0
    n_left = len(left)
    n_right = len(right)
    while i < n_left or j < n_right:
        while (i < n_left and not left[i].isdigit()) or (j < n_right and not right[j].isdigit()):
            c_left = left[i] if (i < n_left and not left[i].isdigit()) else ''
            c_right = right[j] if (j < n_right and not right[j].isdigit()) else ''
            o_left = _char_order(c_left)
            o_right = _char_order(c_right)
            if o_left != o_right:
                return -1 if o_left < o_right else 1
            if c_left:
                i += 1
            if c_right:
                j += 1
        num_left = []
        while i < n_left and left[i].isdigit():
            num_left.append(left[i])
            i += 1
        num_right = []
        while j < n_right and right[j].isdigit():
            num_right.append(right[j])
            j += 1
        v_left = int(''.join(num_left) or '0')
        v_right = int(''.join(num_right) or '0')
        if v_left != v_right:
            return -1 if v_left < v_right else 1
    return 0


def compare_versions(left, relation, right):
    """Pure-Python Debian/WrOS tilde version ordering (0.1.0~rc13 < 0.1.0~rc14 < 0.1.0)."""
    e_left, u_left, d_left = _split_debian_version(left)
    e_right, u_right, d_right = _split_debian_version(right)
    if e_left != e_right:
        cmp_val = -1 if e_left < e_right else 1
    else:
        cmp_val = _compare_part(u_left, u_right)
        if cmp_val == 0:
            cmp_val = _compare_part(d_left, d_right)
    if relation == 'lt':
        return cmp_val < 0
    if relation == 'le':
        return cmp_val <= 0
    if relation == 'eq':
        return cmp_val == 0
    if relation == 'ge':
        return cmp_val >= 0
    if relation == 'gt':
        return cmp_val > 0
    fail(f'unsupported version relation: {relation}')


def current_installed_version(version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM):
    """None if nothing says, as on a system that isn't WrOS. A record that is there and says nothing
    stops what needs it: without a version, an older update would pass for a newer one."""
    unreadable = None
    for candidate in (Path(version_file), Path(current_system) / 'etc/wros/version'):
        try:
            if candidate.exists():
                text = candidate.read_text(encoding='utf-8').partition('\n')[0].strip()
                if text:
                    return text
                unreadable = candidate
        except UnicodeDecodeError:
            unreadable = candidate
        except OSError:
            pass
    if unreadable is not None:
        fail(f'the installed WrOS version can not be read from {unreadable}')
    return None


def current_toplevel(current_system=DEFAULT_CURRENT_SYSTEM):
    try:
        path = Path(current_system)
        if path.exists():
            return str(path.resolve(strict=True))
    except OSError:
        pass
    return None


REAL_STORE_DIR = Path('/nix/store')
_valid_store_paths_cache = None


def _valid_store_paths():
    """Every path registered in the Nix database, read once per process (one `nix path-info --all`
    call instead of one call per closure entry). None when Nix cannot be asked."""
    global _valid_store_paths_cache
    if _valid_store_paths_cache is None:
        try:
            res = subprocess.run(
                ['nix', '--extra-experimental-features', 'nix-command', 'path-info', '--all'],
                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=300, env=safe_env())
        except (OSError, subprocess.SubprocessError):
            return None
        if res.returncode != 0:
            return None
        _valid_store_paths_cache = frozenset(res.stdout.split())
    return _valid_store_paths_cache


def forget_valid_store_paths():
    global _valid_store_paths_cache
    _valid_store_paths_cache = None


def store_has_path(store_path, store_dir=REAL_STORE_DIR):
    """A path counts as present only when Nix has it registered, not merely when its directory
    exists: an unregistered directory (an interrupted import, or a store overlaid from elsewhere)
    is neither usable by nix-env nor a reason to skip importing it. Scratch store directories
    (the engine's unit tests) have no database, so there existence is all there is."""
    if not isinstance(store_path, str) or STORE_PATH_RE.fullmatch(store_path) is None:
        return False
    if not (Path(store_dir) / Path(store_path).name).exists():
        return False
    if Path(store_dir) != REAL_STORE_DIR:
        return True
    valid = _valid_store_paths()
    return valid is None or store_path in valid


def parse_closure_manifest(raw_bytes):
    try:
        manifest = json.loads(raw_bytes.decode('utf-8'))
    except ValueError:
        fail('closure-manifest.json is not valid UTF-8 JSON')
    if (not isinstance(manifest, dict)
            or manifest.get('schema') != 2
            or manifest.get('format') != 'wros-nixos-cache-v2'):
        fail('unsupported NixOS closure manifest schema or format (expected wros-nixos-cache-v2)')
    version = manifest.get('version')
    if not isinstance(version, str) or _base.VERSION_RE.fullmatch(version) is None:
        fail('invalid version in closure-manifest.json')
    system = manifest.get('system')
    if system not in ACCEPTED_ARCHITECTURES:
        fail(f'closure manifest system {system!r} is not supported on this x86_64 appliance')
    toplevel = manifest.get('toplevel')
    if not isinstance(toplevel, str) or STORE_PATH_RE.fullmatch(toplevel) is None:
        fail('closure manifest toplevel is not a valid /nix/store path')
    baseline = manifest.get('baseline')
    if baseline is not None and (not isinstance(baseline, str) or STORE_PATH_RE.fullmatch(baseline) is None):
        fail('invalid baseline store path in closure-manifest.json')
    cache_files = manifest.get('cache_files')
    if not isinstance(cache_files, list) or not cache_files or len(cache_files) > 32768:
        fail('closure manifest cache_files list is empty or exceeds bounds')
    seen_paths = set()

    def parse_cache_file(entry):
        if not isinstance(entry, dict):
            fail('invalid cache_files entry in closure manifest')
        rel = entry.get('path')
        sha256 = entry.get('sha256')
        size = entry.get('size')
        sp = entry.get('store_path')
        url = entry.get('url')
        if not isinstance(rel, str) or CACHE_REL_RE.fullmatch(rel) is None:
            fail(f'invalid cache file path in closure manifest: {rel!r}')
        if not isinstance(sha256, str) or HEX64_RE.fullmatch(sha256) is None:
            fail(f'invalid sha256 for {rel}')
        if not isinstance(size, int) or size <= 0 or size > ARCHIVE_LIMIT:
            fail(f'invalid size for {rel}')
        if sp is not None and (not isinstance(sp, str) or STORE_PATH_RE.fullmatch(sp) is None):
            fail(f'invalid store_path for {rel}: {sp!r}')
        if url is not None and (
                not isinstance(url, str)
                or (RELEASE_ASSET_URL_RE.fullmatch(url) is None
                    and UPSTREAM_URL_RE.fullmatch(url) is None)):
            fail(f'invalid download address for {rel}')
        if (url is not None and UPSTREAM_URL_RE.fullmatch(url) is not None
                and rel != 'cache/' + url.removeprefix(UPSTREAM_URL)):
            fail(f'{rel} must be staged where cache.nixos.org names it')
        if rel in seen_paths:
            fail(f'duplicate cache file in closure manifest: {rel}')
        seen_paths.add(rel)
        return {
            'path': rel,
            'sha256': sha256,
            'size': size,
            'store_path': sp,
            'url': url,
        }

    cleaned_files = [parse_cache_file(entry) for entry in cache_files]
    top_hash = Path(toplevel).name.split('-', 1)[0]
    if not {'cache/nix-cache-info', f'cache/{top_hash}.narinfo'} <= seen_paths:
        fail('closure manifest must include cache/nix-cache-info and the toplevel .narinfo')

    firmware = manifest.get('firmware', {})
    if not isinstance(firmware, dict) or len(firmware) > 64:
        fail('closure manifest firmware must be an object with at most 64 packages')
    cleaned_firmware = {}
    for name, package in firmware.items():
        if re.fullmatch(r'[a-z0-9-]{1,40}', name) is None:
            fail(f'invalid firmware package name in closure manifest: {name!r}')
        if not isinstance(package, dict):
            fail(f'invalid firmware package in closure manifest: {name}')
        store_path = package.get('store_path')
        if not isinstance(store_path, str) or STORE_PATH_RE.fullmatch(store_path) is None:
            fail(f'invalid store_path for firmware package {name}')
        files = package.get('files')
        if not isinstance(files, list) or len(files) > 32768:
            fail(f'invalid files list for firmware package {name}')
        cleaned_firmware[name] = {
            'store_path': store_path,
            'files': [parse_cache_file(entry) for entry in files],
        }
    return {
        'schema': 2,
        'format': 'wros-nixos-cache-v2',
        'version': version,
        'system': system,
        'toplevel': toplevel,
        'baseline': baseline,
        'app_only': bool(manifest.get('app_only', False)),
        # Some files come from cache.nixos.org instead of the bundle (rc23).
        'thin': bool(manifest.get('thin', False)),
        'cache_files': cleaned_files,
        'firmware': cleaned_firmware,
        'firmware_subdir': manifest.get('firmware_subdir') is True,
    }


def is_upstream(item):
    return bool(item.get('url')) and UPSTREAM_URL_RE.fullmatch(item['url']) is not None


NEEDS_INTERNET = ('This update needs the internet for packages it gets from cache.nixos.org: '
                  'install it online from Settings › Updates, or put the full bundle from the '
                  'release (wros-nixos-updates.tar) on the stick.')


def missing_baseline(closure, store_dir):
    baseline = closure.get('baseline')
    if baseline is None or store_has_path(baseline, store_dir=store_dir):
        return None
    name = Path(baseline).name
    match = re.fullmatch(
        r'nixos-system-.+-([0-9]+(?:\.[0-9]+)+[A-Za-z0-9.+-]*)', name.partition('-')[2])
    return match[1].replace('-rc', '~rc', 1) if match else name


def require_baseline(closure, store_dir):
    needs = missing_baseline(closure, store_dir)
    if needs is not None:
        fail(f'This update needs WrOS {needs} first')


def firmware_names(data, key):
    names = data.get(key) if isinstance(data, dict) else None
    if not isinstance(names, list) or not all(
            isinstance(name, str) and re.fullmatch(r'[a-z0-9_-]{1,40}', name) for name in names):
        fail(f'invalid firmware {key} list')
    return set(names)


def generation_firmware_packages(toplevel, sets_dir):
    generation = Path(toplevel).name
    sets = Path(sets_dir)
    parents = tuple(reversed(sets.parents)) if sets == FIRMWARE_SETS else ()
    try:
        for directory in (*parents, sets, sets / generation):
            directory.lstat()
            require_private_entry(directory, 'dir')
    except FileNotFoundError:
        return set()  # a running generation may not have a set yet
    metadata = sets / generation / 'packages.json'
    require_private_entry(metadata, 'file')
    return firmware_names(json.loads(read_regular_bytes(metadata, LIMIT)), 'packages')


def running_firmware_packages(current_system, sets_dir, run):
    current = Path(current_system)
    toplevel = current_toplevel(current)
    if toplevel is None or not (Path(toplevel) / 'wros-firmware.json').is_file():
        return set()  # older systems have no table or set
    names = generation_firmware_packages(toplevel, sets_dir)
    try:
        result = run([str(FIRMWARE_TOOL), 'detect', '--system', str(current)])
    except (OSError, subprocess.SubprocessError):
        return names
    if result.returncode == 0:
        names |= firmware_names(json.loads(result.stdout), 'packages')
    return names


def verify_cache_file(path, item):
    if path.is_symlink() or not path.is_file():
        fail(f'binary-cache entry must be a regular file: {item["path"]}')
    actual_sha, actual_size = sha256_file(path)
    if actual_sha != item['sha256'] or actual_size != item['size']:
        fail(f'binary-cache file {item["path"]} failed SHA-256 or size check against signed closure-manifest.json')


def _open_optional_dir(parent_fd, relative, stack, *, prefix=''):
    """Open a relative directory chain from parent_fd without following symlinks."""
    current = parent_fd
    seen = [prefix] if prefix else []
    parts = Path(relative).parts
    for index, part in enumerate(parts):
        seen.append(part)
        rel_str = '/'.join(seen)
        try:
            next_fd = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=current)
        except FileNotFoundError:
            if current != parent_fd:
                os.close(current)
            return None
        except OSError as exc:
            if current != parent_fd:
                os.close(current)
            if exc.errno in (errno.ENOTDIR, errno.ELOOP):
                fail(f'binary-cache directory must be a real directory: {rel_str}')
            raise
        if current != parent_fd:
            os.close(current)
        if index == len(parts) - 1:
            stack.callback(os.close, next_fd)
            return next_fd
        current = next_fd
    return None


def _verify_cache_file_at(dir_fd, name, item):
    """Open and verify a cache file relative to an already-open dir_fd. Returns False if absent."""
    try:
        # O_NONBLOCK: a FIFO with no writer would otherwise block here before the fstat check.
        # It changes nothing for a regular file.
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=dir_fd)
    except FileNotFoundError:
        return False
    except OSError as exc:
        if exc.errno in (errno.ELOOP, errno.EISDIR, errno.ENOTDIR):
            fail(f'binary-cache entry must be a regular file: {item["path"]}')
        raise
    with os.fdopen(fd, 'rb') as stream:
        info = os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode):
            fail(f'binary-cache entry must be a regular file: {item["path"]}')
        digest = hashlib.sha256()
        actual_size = 0
        while chunk := stream.read(65536):
            digest.update(chunk)
            actual_size += len(chunk)
    if digest.hexdigest() != item['sha256'] or actual_size != item['size']:
        fail(f'binary-cache file {item["path"]} failed SHA-256 or size check against signed closure-manifest.json')
    return True


def _walk_cache_fd(dir_fd, prefix):
    """Lazily yield bundle-relative file paths under an open directory fd, refusing symlinks."""
    with os.scandir(dir_fd) as entries:
        for entry in entries:
            rel = f'{prefix}/{entry.name}'
            if entry.is_symlink():
                fail(f'binary-cache entry must not be a symlink: {rel}')
            if entry.is_dir(follow_symlinks=False):
                try:
                    child_fd = os.open(entry.name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=dir_fd)
                except OSError as exc:
                    if exc.errno in (errno.ENOTDIR, errno.ELOOP):
                        fail(f'binary-cache directory must be a real directory: {rel}')
                    raise
                try:
                    yield from _walk_cache_fd(child_fd, rel)
                finally:
                    os.close(child_fd)
            else:
                yield rel


def verify_closure_archives(bundle_root, closure, *, store_dir=Path('/nix/store'), allow_skipped_present=False,
                            allow_upstream_missing=False, firmware_prefix='', before_walk=None):
    """Verify every binary-cache file (.narinfo, .nar.zst, nix-cache-info) against the signed manifest BEFORE import."""
    bundle_root = Path(bundle_root)
    try:
        root_fd = os.open(bundle_root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    except OSError:
        fail('update bundle directory must be a regular directory')
    with ExitStack() as stack:
        stack.callback(os.close, root_fd)
        require_baseline(closure, store_dir)
        cache_paths = ('cache', firmware_prefix + 'cache') if firmware_prefix else ('cache',)
        open_dirs = {}
        cache_fds = []
        for cache_path in cache_paths:
            cache_fd = _open_optional_dir(root_fd, cache_path, stack)
            if cache_fd is not None:
                open_dirs[cache_path] = cache_fd
                cache_fds.append((cache_path, cache_fd))
                # NAR files have one more parent. Open it through cache_fd before reading signed entries.
                nar_fd = _open_optional_dir(cache_fd, 'nar', stack, prefix=cache_path)
                if nar_fd is not None:
                    open_dirs[cache_path + '/nar'] = nar_fd
        expected_rels = set()
        for item in closure['cache_files']:
            rel = item['path']
            rel_path = Path(rel)
            parent_fd = open_dirs.get(rel_path.parent.as_posix())
            sp = item.get('store_path')
            present = parent_fd is not None and _verify_cache_file_at(parent_fd, rel_path.name, item)
            if not present:
                if allow_skipped_present and sp and sp != closure['toplevel'] and store_has_path(sp, store_dir=store_dir):
                    continue
                if is_upstream(item):
                    if allow_upstream_missing:
                        # The Pages channel of a thin bundle: the laptop fetches these itself.
                        continue
                    fail(NEEDS_INTERNET)
                fail(f'missing binary-cache file {rel}')
            expected_rels.add(rel)
        for package in closure['firmware'].values():
            for item in package['files']:
                rel = firmware_prefix + item['path']
                rel_path = Path(rel)
                parent_fd = open_dirs.get(rel_path.parent.as_posix())
                if parent_fd is not None and _verify_cache_file_at(parent_fd, rel_path.name, item):
                    expected_rels.add(rel)
        if before_walk is not None:
            before_walk()
        for cache_path, cache_fd in cache_fds:
            for rel in _walk_cache_fd(cache_fd, cache_path):
                if rel not in expected_rels:
                    fail(f'unindexed file refused in binary cache: {rel}')


def verify_open_nixos_bundle(bundle_dir, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                             now=None, last_applied=None, suites=PINNED_SUITES,
                             version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM,
                             store_dir=Path('/nix/store'), package_keyring=None,
                             allow_skipped_present=False, allow_upstream_missing=False):
    bundle_dir = Path(bundle_dir)
    if bundle_dir.is_symlink() or not bundle_dir.is_dir():
        fail('update bundle path must be a regular directory')
    keyring = resolve_trust_anchor(keyring)
    signers = resolve_trust_anchor(signers)
    meta = {}
    if (bundle_dir / 'InRelease').is_file():
        meta['InRelease'] = read_regular_bytes(bundle_dir / 'InRelease', 1024 * 1024)
    elif (bundle_dir / 'Release').is_file() and (bundle_dir / 'Release.gpg').is_file():
        meta['Release'] = read_regular_bytes(bundle_dir / 'Release', 1024 * 1024)
        meta['Release.gpg'] = read_regular_bytes(bundle_dir / 'Release.gpg', 65536)
    else:
        fail('update bundle requires signed InRelease or Release + Release.gpg')
    fingerprint, release_text = verify_signed_metadata(
        meta, keyring=keyring, signers=signers, package_keyring=package_keyring)
    release = parse_release(release_text, now=now, suites=suites)
    if last_applied is not None and release.get('date') <= last_applied:
        fail('update bundle is not newer than the last applied update (replay refused)')
    if CLOSURE_MANIFEST_NAME not in release['entries']:
        fail('signed Release metadata does not authenticate closure-manifest.json in this bundle')
    expected_sha, expected_size = release['entries'][CLOSURE_MANIFEST_NAME]
    manifest_path = bundle_dir / CLOSURE_MANIFEST_NAME
    if not manifest_path.is_file():
        fail('signed Release metadata does not authenticate closure-manifest.json in this bundle')
    manifest_raw = read_regular_bytes(manifest_path, LIMIT)
    if hashlib.sha256(manifest_raw).hexdigest() != expected_sha or len(manifest_raw) != expected_size:
        fail('closure-manifest.json SHA-256 or byte size does not match signed Release metadata')
    closure = parse_closure_manifest(manifest_raw)
    verify_closure_archives(
        bundle_dir, closure, store_dir=store_dir, allow_skipped_present=allow_skipped_present,
        allow_upstream_missing=allow_upstream_missing, firmware_prefix=firmware_prefix(closure))
    installed_ver = current_installed_version(version_file=version_file, current_system=current_system)
    action = 'install'
    if installed_ver is not None:
        if compare_versions(closure['version'], 'gt', installed_ver):
            action = 'upgrade'
        elif compare_versions(closure['version'], 'eq', installed_ver):
            fail(f'WrOS {installed_ver} is already installed')
        else:
            fail(f'downgrade from {installed_ver} to {closure["version"]} refused')
    review_id = _base.review_id_of(meta, manifest_raw)
    nar_entries = [f for f in closure['cache_files'] if f['path'].startswith('cache/nar/')]
    synthetic_pkg = {
        'name': 'wros',
        'version': closure['version'],
        'architecture': 'amd64',
        'filename': CLOSURE_MANIFEST_NAME,
        'size': sum(f['size'] for f in nar_entries),
        'sha256': expected_sha,
        'action': action,
        'toplevel': closure['toplevel'],
    }
    return {
        'meta': meta,
        'fingerprint': fingerprint,
        'release': release,
        'closure_raw': manifest_raw,
        'closure': closure,
        'installed_version': installed_ver,
        'action': action,
        'packages': [synthetic_pkg],
        'review_id': review_id,
    }


def verify_bundle(bundle_dir, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, dpkg_dir=None,
                  now=None, host_arch=None, last_applied=None, strict_path=False,
                  suites=PINNED_SUITES, package_keyring=None, version_file=DEFAULT_VERSION_FILE,
                  current_system=DEFAULT_CURRENT_SYSTEM, store_dir=Path('/nix/store'),
                  allow_skipped_present=False, allow_upstream_missing=False):
    raw = verify_open_nixos_bundle(
        bundle_dir, keyring=keyring, signers=signers, now=now, last_applied=last_applied,
        suites=suites, version_file=version_file, current_system=current_system,
        store_dir=store_dir, package_keyring=package_keyring,
        allow_skipped_present=allow_skipped_present,
        allow_upstream_missing=allow_upstream_missing)
    narinfo_count = sum(1 for f in raw['closure']['cache_files'] if f['path'].endswith('.narinfo'))
    return {
        'verified': True,
        'signer_fingerprint': raw['fingerprint'],
        'suite': raw['release']['suite'],
        'date': raw['release']['date'].isoformat(),
        'valid_until': raw['release']['valid_until'].isoformat(),
        'review_id': raw['review_id'],
        'package_count': max(narinfo_count, 1),
        'packages': raw['packages'],
        'toplevel': raw['closure']['toplevel'],
        'version': raw['closure']['version'],
    }


def review_bundle(bundle_dir, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                  state_dir=DEFAULT_STATE_DIR, now=None, suites=PINNED_SUITES,
                  version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM,
                  store_dir=Path('/nix/store'), **_unused):
    public = read_public_status(state_dir) or {}
    last_applied = None
    if public.get('last_applied_date'):
        last_applied = parse_iso(public['last_applied_date'], 'last applied')
    raw = verify_open_nixos_bundle(
        bundle_dir, keyring=keyring, signers=signers, now=now, last_applied=last_applied,
        suites=suites, version_file=version_file, current_system=current_system,
        store_dir=store_dir, allow_skipped_present=True)
    narinfo_count = sum(1 for f in raw['closure']['cache_files'] if f['path'].endswith('.narinfo'))
    return {
        'status': 'reviewed',
        'review_id': raw['review_id'],
        'signer': raw['fingerprint'],
        'suite': raw['release']['suite'],
        'date': raw['release']['date'].isoformat(),
        'valid_until': raw['release']['valid_until'].isoformat(),
        'packages': [{
            'name': 'wros',
            'from_version': raw['installed_version'],
            'to_version': raw['closure']['version'],
            'action': raw['action'],
        }],
        'toplevel': raw['closure']['toplevel'],
        'closure_paths': max(narinfo_count, 1),
        'removals': [],
        'backup_recommended': True,
    }


def closure_live_apply_check(closure, current_system=DEFAULT_CURRENT_SYSTEM):
    if not closure.get('app_only'):
        return False, 'system closure update requires offline reboot switch'
    curr = Path(current_system)
    target = Path(closure['toplevel'])
    if not curr.exists() or not target.exists():
        return False, 'running or target system closure is not mounted in /nix/store'
    for critical in ('kernel', 'initrd', 'systemd', 'etc/systemd/system'):
        c_path = curr / critical
        t_path = target / critical
        if c_path.exists() or t_path.exists():
            try:
                if c_path.resolve() != t_path.resolve():
                    return False, f'{critical} changed between closures'
            except OSError:
                return False, f'could not compare {critical}'
    return True, ''


def update_gc_roots(store, *, gcroots_dir=DEFAULT_GCROOTS_DIR, current_system=DEFAULT_CURRENT_SYSTEM):
    """Protect running, previous, and staged system closures from nix-collect-garbage."""
    gcroots = Path(gcroots_dir)
    gcroots.mkdir(parents=True, mode=0o755, exist_ok=True)
    roots = {
        'running': current_toplevel(current_system),
        'previous': _manifest_toplevel(store.previous / 'manifest.json'),
        'staged': _manifest_toplevel(store.staged / 'manifest.json'),
    }
    for name, target in roots.items():
        link = gcroots / name
        if link.is_symlink() or link.exists():
            link.unlink(missing_ok=True)
        if target and STORE_PATH_RE.fullmatch(target):
            os.symlink(target, link)
    fsync_dir(gcroots)
    return {k: v for k, v in roots.items() if v}


def _manifest_toplevel(manifest_path):
    try:
        if manifest_path.is_file() and not manifest_path.is_symlink():
            data = json.loads(read_regular_bytes(manifest_path, 262144).decode('utf-8'))
            top = data.get('toplevel')
            if isinstance(top, str) and STORE_PATH_RE.fullmatch(top):
                return top
    except (ValueError, OSError):
        pass
    return None


def require_free_space(target_dir, needed_bytes):
    """Check free space on the target filesystem before staging (U4)."""
    target_dir = Path(target_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    st = os.statvfs(target_dir)
    available = st.f_bavail * st.f_frsize
    required = needed_bytes + MIN_FREE_BYTES
    if available < required:
        avail_mib = available // (1024 * 1024)
        req_mib = required // (1024 * 1024)
        fail(f'not enough free disk space to stage update ({avail_mib} MiB available, {req_mib} MiB required)')


def write_nixos_tree(bundle_dir, raw, partial, tx_id, when, *,
                     current_system=DEFAULT_CURRENT_SYSTEM, store_dir=Path('/nix/store')):
    """Copy verified metadata and only the binary-cache files needed for missing store paths."""
    bundle_dir = Path(bundle_dir)
    closure = raw['closure']
    missing_files = []
    for item in closure['cache_files']:
        sp = item.get('store_path')
        if sp and sp != closure['toplevel'] and store_has_path(sp, store_dir=store_dir):
            continue
        missing_files.append(item)
    needed_bytes = sum(item['size'] for item in missing_files)
    require_free_space(partial.parent, needed_bytes)

    partial.mkdir(mode=0o700)
    (partial / 'cache/nar').mkdir(parents=True, mode=0o700)
    (partial / 'metadata').mkdir(mode=0o700)
    with _base.BundleDir(bundle_dir, strict=True) as source:
        for item in missing_files:
            dst = partial / item['path']
            dst.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
            copy_verified_cache_file(source, item, dst)
    metadata_hashes = {}
    for name, data in [*raw['meta'].items(), (CLOSURE_MANIFEST_NAME, raw['closure_raw'])]:
        atomic_write(partial / 'metadata' / name, data, mode=0o600)
        metadata_hashes[name] = hashlib.sha256(data).hexdigest()
    live, live_reason = closure_live_apply_check(closure, current_system=current_system)
    manifest = {
        'version': MANIFEST_VERSION,
        'format': 'wros-nixos-cache-v2',
        'transaction_id': tx_id,
        'review_id': raw['review_id'],
        'verified': True,
        'recorded_at_utc': when.isoformat(),
        'signer_fingerprint': raw['fingerprint'],
        'suite': raw['release']['suite'],
        'release_date': raw['release']['date'].isoformat(),
        'valid_until': raw['release']['valid_until'].isoformat(),
        'toplevel': closure['toplevel'],
        'previous_toplevel': current_toplevel(current_system),
        'wros_version': closure['version'],
        'closure_digest': metadata_hashes[CLOSURE_MANIFEST_NAME],
        'metadata': metadata_hashes,
        'package_count': 1,
        'packages': [{
            'name': 'wros',
            'version': closure['version'],
            'architecture': 'amd64',
            'filename': CLOSURE_MANIFEST_NAME,
            'size': needed_bytes,
            'sha256': metadata_hashes[CLOSURE_MANIFEST_NAME],
            'action': raw['action'],
        }],
        'live_apply': live,
        'live_apply_reason': live_reason,
    }
    json_write(partial / 'manifest.json', manifest)
    for directory in (partial / 'cache/nar', partial / 'cache', partial / 'metadata', partial):
        fsync_dir(directory)
    return manifest, live


def stage_update(bundle_dir, review_id, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                 state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER, now=None,
                 allowed_prefixes=ALLOWED_MEDIA_PREFIXES, suites=PINNED_SUITES,
                 version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM,
                 profile=DEFAULT_PROFILE, booted_system=DEFAULT_BOOTED_SYSTEM,
                 booted_file=DEFAULT_BOOTED_GENERATIONS,
                 store_dir=Path('/nix/store'), gcroots_dir=DEFAULT_GCROOTS_DIR, runner=None,
                 download_cache=ONLINE_CACHE, base_url=ONLINE_URL, opener=None, **_unused):
    if not isinstance(review_id, str) or HEX64_RE.fullmatch(review_id) is None:
        fail('invalid review id')
    _base.check_bundle_path(str(bundle_dir), allowed_prefixes)
    store = Store(state_dir)
    trigger_path = Path(trigger_path)
    when = clock(now)
    run = runner or _base.default_runner
    firmware_missing = []
    with (bundle_in_use(bundle_dir, download_cache), store.exclusive(),
          UpdateProgress(store.public_dir / 'stage-progress.json') as progress):
        if os.path.lexists(trigger_path):
            fail('another offline update is already pending; original preserved')
        clear_partials(store)
        records = store.records()
        if records and records[-1]['state'] == 'applying':
            fail('an interrupted update transaction must be reconciled before staging a new update')
        last_applied = store.last_applied()
        tx_id = secrets.token_hex(16)
        partial = store.dir / f'staged.{tx_id}.partial'
        before_gens, before_current = system_generations(profile)
        staged_toplevel = None
        firmware_touched = False
        late_cache = store.dir / 'late-firmware' / review_id
        if os.path.lexists(late_cache.parent):
            require_private_entry(late_cache.parent, 'dir')
        try:
            progress.working('verify')
            raw = verify_open_nixos_bundle(
                bundle_dir, keyring=keyring, signers=signers, now=when, last_applied=last_applied,
                suites=suites, version_file=version_file, current_system=current_system,
                store_dir=store_dir, allow_skipped_present=True)
            if raw['review_id'] != review_id:
                fail('update bundle changed since it was reviewed; review it again')
            manifest, live = write_nixos_tree(
                bundle_dir, raw, partial, tx_id, when, current_system=current_system, store_dir=store_dir)
            staged_toplevel = manifest['toplevel']
            if raw['closure']['firmware']:
                source = Path(bundle_dir)
                inrelease = raw['meta'].get('InRelease')
                online = inrelease is not None and source == (
                    Path(download_cache) / hashlib.sha256(inrelease).hexdigest()[:16])
                if online:
                    require_private_entry(source.parent, 'dir')
                    require_private_entry(source, 'dir')
                firmware_touched = True
                firmware_missing = prepare_update_firmware(
                    source, partial, raw['closure'], store_dir=store_dir, run=run,
                    base_url=base_url if online else None, opener=opener, late_cache=late_cache,
                    progress=progress)
                target = Path(store_dir) / Path(manifest['toplevel']).name
                require_early_firmware(firmware_missing, Path(current_system), target)
            if os.path.lexists(store.staged):
                remove_staged(store)
            os.rename(partial, store.staged)
            fsync_dir(store.dir)
        except BaseException as stage_exc:
            shutil.rmtree(partial, ignore_errors=True)
            cleanup = {'cleaned_generations': [], 'errors': []}
            try:
                cleanup = cleanup_failed_generation(
                    profile=profile, before_gens=before_gens, before_current=before_current,
                    failed_toplevel=staged_toplevel, tx_id=tx_id, store=store,
                    current_system=current_system,
                    booted_system=booted_system, booted_file=booted_file,
                    gcroots_dir=gcroots_dir, prune_firmware=firmware_touched, run=run,
                )
            except Exception as cleanup_exc:
                cleanup['errors'].append(str(cleanup_exc))
            try:
                extra = {}
                if cleanup.get('cleaned_generations'):
                    extra['cleaned_generations'] = cleanup['cleaned_generations']
                if cleanup.get('errors'):
                    extra['cleanup_errors'] = cleanup['errors']
                store.append('failed', tx_id, when, error=str(stage_exc), **extra)
                store.publish(trigger_path)
            except OSError:
                pass
            raise
        labels = [f'wros {manifest["wros_version"]}']
        try:
            store.append('staged', tx_id, when, packages=labels, review_id=raw['review_id'],
                         signer=raw['fingerprint'], suite=raw['release']['suite'],
                         date=raw['release']['date'].isoformat(), toplevel=manifest['toplevel'],
                         firmware_missing=firmware_missing)
            os.symlink(str(store.staged), trigger_path)
            fsync_dir(trigger_path.parent)
        except BaseException:
            if owned_trigger(trigger_path, store.staged):
                unlink_trigger(trigger_path)
            remove_staged(store)
            cleanup = {'cleaned_generations': [], 'errors': []}
            try:
                cleanup = cleanup_failed_generation(
                    profile=profile, before_gens=before_gens, before_current=before_current,
                    failed_toplevel=staged_toplevel, tx_id=tx_id, store=store,
                    current_system=current_system,
                    booted_system=booted_system, booted_file=booted_file,
                    gcroots_dir=gcroots_dir, prune_firmware=firmware_touched, run=run,
                )
            except Exception as cleanup_exc:
                cleanup['errors'].append(str(cleanup_exc))
            try:
                extra = {}
                if cleanup.get('cleaned_generations'):
                    extra['cleaned_generations'] = cleanup['cleaned_generations']
                if cleanup.get('errors'):
                    extra['cleanup_errors'] = cleanup['errors']
                store.append('cancelled', tx_id, when, note='staging did not complete', **extra)
            except OSError:
                pass
            store.publish(trigger_path)
            raise
        if late_cache.is_dir():
            shutil.rmtree(late_cache, ignore_errors=True)
        update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
        store.publish(trigger_path)
    return {
        'status': 'staged',
        'transaction_id': tx_id,
        'review_id': raw['review_id'],
        'packages': 1,
        'toplevel': manifest['toplevel'],
        'restart_required': not live,
        'firmware_missing': firmware_missing,
    }


def revalidate_staged_nixos(staged_dir, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                            now=None, last_applied=None, mode='apply', suites=PINNED_SUITES,
                            store_dir=Path('/nix/store')):
    staged = Path(staged_dir)
    require_private_entry(staged, 'dir')
    require_private_entry(staged / 'manifest.json', 'file')
    manifest = json.loads(read_regular_bytes(staged / 'manifest.json', 262144).decode('utf-8'))
    if (not isinstance(manifest, dict) or manifest.get('version') != MANIFEST_VERSION
            or manifest.get('format') != 'wros-nixos-cache-v2' or manifest.get('verified') is not True):
        fail('invalid staged NixOS update manifest')
    tx_id = manifest.get('transaction_id')
    if not isinstance(tx_id, str) or HEX32_RE.fullmatch(tx_id) is None:
        fail('invalid staged update transaction id')
    stage_time = parse_iso(manifest.get('recorded_at_utc'), 'staging')
    reference = clock(now)
    if mode == 'apply':
        if reference - stage_time > MAX_STAGED_AGE:
            fail('staged update is older than 30 days; stage a fresh bundle')
        if stage_time > reference + BOOT_CLOCK_SKEW:
            fail('system clock is earlier than the time the update was staged')
    metadata_hashes = manifest.get('metadata')
    if not isinstance(metadata_hashes, dict) or CLOSURE_MANIFEST_NAME not in metadata_hashes:
        fail('invalid staged update metadata record')
    signed_names = set(metadata_hashes) - {CLOSURE_MANIFEST_NAME}
    if signed_names not in ({'InRelease'}, {'Release', 'Release.gpg'}):
        fail('invalid staged update signature metadata record')
    metadata_dir = staged / 'metadata'
    require_private_entry(metadata_dir, 'dir')
    retained = {}
    for name, expected in metadata_hashes.items():
        require_private_entry(metadata_dir / name, 'file')
        data = read_regular_bytes(metadata_dir / name, LIMIT)
        if hashlib.sha256(data).hexdigest() != expected:
            fail(f'retained {name} no longer matches the staged digest')
        retained[name] = data
    meta = {name: retained[name] for name in signed_names}
    keyring = resolve_trust_anchor(keyring)
    signers = resolve_trust_anchor(signers)
    fingerprint, release_text = verify_signed_metadata(meta, keyring=keyring, signers=signers)
    if fingerprint != manifest.get('signer_fingerprint'):
        fail('retained signature signer differs from the staged signer')
    signed_at = stage_time
    if mode == 'apply' and manifest.get('rollback'):
        # A new rollback has its own age limit. Only the exact retained
        # release may use the date on which it originally passed validation.
        previous = staged.parent / 'previous'
        original = revalidate_staged_nixos(previous, keyring=keyring, signers=signers,
                                            now=reference, mode='rollback', suites=suites,
                                            store_dir=store_dir)['manifest']
        if (original['transaction_id'] != manifest.get('rollback_source')
                or any(original.get(key) != manifest.get(key) for key in
                       ('metadata', 'review_id', 'toplevel', 'wros_version', 'signer_fingerprint'))):
            fail('staged rollback no longer matches the previous update')
        signed_at = parse_iso(original['recorded_at_utc'], 'original staging')
    release = parse_release(release_text, now=signed_at, suites=suites)
    going_back = mode == 'rollback' or bool(manifest.get('rollback'))
    if mode == 'apply' and not going_back and last_applied is not None and release['date'] <= last_applied:
        fail('staged update is not newer than the last applied update (replay refused)')
    expected_sha, expected_size = release['entries'].get(CLOSURE_MANIFEST_NAME, (None, None))
    closure_raw = retained[CLOSURE_MANIFEST_NAME]
    if hashlib.sha256(closure_raw).hexdigest() != expected_sha or len(closure_raw) != expected_size:
        fail('retained closure-manifest.json does not match retained signed Release')
    closure = parse_closure_manifest(closure_raw)
    if manifest.get('toplevel') != closure['toplevel'] or manifest.get('wros_version') != closure['version']:
        fail('staged target does not match the signed closure')
    if not going_back and not store_has_path(closure['toplevel'], store_dir=store_dir):
        verify_closure_archives(staged, closure, store_dir=store_dir, allow_skipped_present=True)
    return {
        'manifest': manifest,
        'tx_id': tx_id,
        'closure': closure,
        'release': release,
        'fingerprint': fingerprint,
        'rollback': going_back,
    }


def import_verified_closure(staged_dir, closure, *, run=None, store_dir=Path('/nix/store'), progress=None):
    """Import already-verified binary-cache files into /nix/store through Nix (U2)."""
    run = run or _base.default_runner
    staged = Path(staged_dir)
    if store_has_path(closure['toplevel'], store_dir=store_dir):
        return
    # 1. Re-verify every binary-cache file hash right before invoking nix copy.
    verify_closure_archives(staged, closure, store_dir=store_dir, allow_skipped_present=True)
    cache_uri = f'file://{staged.resolve() / "cache"}'
    # 2. Import through Nix (works against the read-only /nix/store mount). Only the paths whose
    #    .narinfo was staged, and --no-recursive: staging (write_nixos_tree) and delta bundles both
    #    leave out the files of paths this machine already has, and a recursive copy walks the
    #    closure in the *source* cache, so it stopped at the first such path ("path … is not
    #    valid"). The paths left out are valid here, which is all an import of the rest needs.
    wanted = sorted({
        item['store_path'] for item in closure['cache_files']
        if item.get('store_path') and item['path'].endswith('.narinfo')
        and (staged / item['path']).is_file()
    } | {closure['toplevel']})
    if progress is not None:
        progress.working('unpack')
    res = run([
        'nix', '--extra-experimental-features', 'nix-command',
        'copy', '--from', cache_uri, '--no-check-sigs', '--no-recursive', *wanted,
    ])
    forget_valid_store_paths()
    if res.returncode != 0:
        fail(f'failed to import verified closure {closure["toplevel"]} from staged binary cache: '
             f'{_tail(res)}')
    res2 = run(['nix-store', '--verify-path', closure['toplevel']])
    if res2.returncode != 0:
        fail(f'nix-store --verify-path failed after importing {closure["toplevel"]}')


def copy_verified_cache_file(source, item, destination):
    sha, size = source.copy(item['path'], destination, limit=item['size'])
    if sha != item['sha256'] or size != item['size']:
        fail(f'staged binary-cache file hash mismatch after copy: {item["path"]}')


def import_update_firmware(source, staged, packages, *, store_dir, run,
                           base_url=None, opener=None, late_cache=None):
    packages = [package for package in packages if not store_has_path(package['store_path'], store_dir)]
    files = [item for package in packages for item in package['files']]
    if not packages:
        return
    require_free_space(staged, sum(item['size'] for item in files))
    with _base.BundleDir(source, strict=True) as bundle:
        for item in files:
            src = source / item['path']
            dst = staged / item['path']
            if base_url is None or os.path.lexists(src):
                copy_verified_cache_file(bundle, item, dst)
            else:
                download_late_firmware(late_cache, base_url, item, dst, opener)
    copy_verified_firmware(staged, {package['store_path'] for package in packages}, run)
    for directory in (staged / 'cache/nar', staged / 'cache'):
        fsync_dir(directory)


def copy_verified_firmware(staged, wanted, run):
    res = run([
        'nix', '--extra-experimental-features', 'nix-command',
        'copy', '--from', f'file://{staged.resolve() / "cache"}', '--no-check-sigs', '--no-recursive',
        *sorted(wanted),
    ])
    forget_valid_store_paths()
    if res.returncode != 0:
        fail(f'failed to import verified update firmware: {_tail(res)}')


def download_late_firmware(cache, base_url, item, dst, opener):
    # The update state lock covers this cache. Keep only the signed review being staged.
    for directory in (cache.parent, cache, cache / 'cache', cache / 'cache/nar'):
        _make_fetch_dir(directory)
    for old in cache.parent.iterdir():
        if old != cache and HEX64_RE.fullmatch(old.name):
            require_private_entry(old, 'dir')
            shutil.rmtree(old)
    path = cache / item['path']
    part = path.with_name(path.name + '.part')
    size, sha = item['size'], item['sha256']
    if _saved_download_size(path, size, sha) != size:
        remaining = size - _saved_download_size(part, size, sha, allow_short=True)
        require_free_space(cache, remaining + size)
        try:
            http_stream_to_file(base_url + item['path'], path, size, sha, opener=opener)
        except (OSError, ValueError) as error:
            fail(f'Could not download update firmware {path.name}: {error}')
    with _base.BundleDir(cache, strict=True) as source:
        copy_verified_cache_file(source, item, dst)


def prepare_update_firmware(source, staged, closure, *, store_dir, run, base_url, opener, late_cache,
                            progress=None):
    """Finish firmware while staging can reach the channel. Apply at boot stays offline."""
    import_verified_closure(staged, closure, run=run, store_dir=store_dir, progress=progress)
    if progress is not None:
        progress.working('firmware')
    firmware = closure['firmware']
    prefix = firmware_prefix(closure)
    source /= prefix
    if base_url is not None:
        base_url += prefix
    # An online download contains only the firmware fetch selected. A full offline bundle
    # carries every package, so let target detection choose from it below.
    if base_url is not None:
        ready = [package for package in firmware.values() if package['files'] and all(
            (source / item['path']).is_file() for item in package['files'])]
        import_update_firmware(source, staged, ready, store_dir=store_dir, run=run)

    attempted = set()
    while True:
        result = run([str(FIRMWARE_TOOL), 'ensure', closure['toplevel']])
        if result.returncode != 0:
            fail(f'could not prepare firmware for the updated system: {_tail(result)}')
        missing = firmware_names(json.loads(result.stdout), 'missing')
        # The machine table uses driver names. The manifest spells underscores with hyphens.
        listed = {name.replace('_', '-') for name in missing} & firmware.keys()
        if not listed:
            return sorted(missing)
        if listed & attempted or any(not firmware[name]['files'] for name in listed):
            fail(f'update firmware is still missing: {", ".join(sorted(listed))}')
        import_update_firmware(source, staged, [firmware[name] for name in sorted(listed)],
                               store_dir=store_dir, run=run, base_url=base_url, opener=opener,
                               late_cache=late_cache)
        attempted |= listed


def firmware_prefix(closure):
    return 'firmware/' if closure['firmware_subdir'] else ''


def require_early_firmware(missing, *systems):
    if not missing:
        return
    required = set()
    for system in systems:
        table = system / 'wros-firmware.json'
        if table.is_file():
            packages = json.loads(read_regular_bytes(table, LIMIT))['packages']
            required.update(name for name in missing if packages.get(name, {}).get('initrd') is True)
    if required:
        fail(f'This update is missing required early-boot firmware: {", ".join(sorted(required))}')


def switch_system_generation(toplevel, *, profile=DEFAULT_PROFILE, live=False, run=None,
                             generation=None):
    """Set the system profile generation and activate its boot entries (or switch live).
    With `generation`, go back to that existing generation the way NixOS itself rolls back
    (nix-env --switch-generation), rather than adding a new generation that repeats it."""
    run = run or _base.default_runner
    if generation is None:
        res = run(['nix-env', '-p', str(profile), '--set', str(toplevel)])
    else:
        res = run(['nix-env', '-p', str(profile), '--switch-generation', str(int(generation))])
    if res.returncode != 0:
        fail(f'failed to switch system profile to new generation: {_tail(res)}')
    verb = 'switch' if live else 'boot'
    res2 = run([str(Path(toplevel) / 'bin/switch-to-configuration'), verb])
    if res2.returncode != 0:
        fail(f'switch-to-configuration {verb} failed: {_tail(res2)}')


GENERATION_FORMAT = 'wros-nixos-generation-v1'
GENERATION_VERSION_RE = re.compile(r'[0-9][0-9A-Za-z.+~-]{0,63}')


def system_generations(profile=DEFAULT_PROFILE):
    """{number: toplevel} for the profile's generation links (<profile>-<n>-link), and the
    number of the current one (None when the profile is not a generation link)."""
    profile = Path(profile)
    pattern = re.compile(rf'{re.escape(profile.name)}-([0-9]+)-link')
    generations = {}
    try:
        entries = list(profile.parent.iterdir())
    except OSError:
        return {}, None
    for link in entries:
        found = pattern.fullmatch(link.name)
        if found and link.is_symlink():
            target = os.readlink(link)
            if STORE_PATH_RE.fullmatch(target):
                generations[int(found.group(1))] = target
    try:
        current = pattern.fullmatch(os.readlink(profile))
    except OSError:
        current = None
    return generations, (int(current.group(1)) if current else None)


def generation_version(toplevel, store_dir=REAL_STORE_DIR):
    """The WrOS version a system generation carries in its own /etc/wros/version."""
    # etc/wros/version is a symlink into the (immutable, root-owned) store, so it is followed.
    try:
        with open(Path(store_dir) / Path(toplevel).name / 'etc/wros/version', 'rb') as handle:
            version = handle.read(4096).decode('utf-8').strip()
    except (OSError, ValueError):
        return None
    return version if version and GENERATION_VERSION_RE.fullmatch(version) else None


def previous_generation(profile=DEFAULT_PROFILE, store_dir=REAL_STORE_DIR):
    """What going back installs on NixOS: the newest generation older than the current one that
    is a different system and still in the store, as (number, toplevel, version), else None.
    NixOS keeps it anyway (and GRUB lists it), so the first update can go back to the version
    the machine was installed with; no kept update tree is needed."""
    generations, current = system_generations(profile)
    if current is None or current not in generations:
        return None
    current_version = generation_version(generations[current], store_dir=store_dir)
    for number in sorted(generations, reverse=True):
        top = generations[number]
        if number >= current or top == generations[current]:
            continue
        if not store_has_path(top, store_dir=store_dir):
            continue
        version = generation_version(top, store_dir=store_dir)
        # Going back means an older version; a generation of the same version is not offered.
        if version is not None and (current_version is None
                                    or compare_versions(version, 'lt', current_version)):
            return number, top, version
    return None


def _tail(res, limit=400):
    """The end of a failed command's error output, for the failure record (it was discarded)."""
    text = (getattr(res, 'stderr', '') or getattr(res, 'stdout', '') or '').strip()
    return text[-limit:] if text else f'exit status {res.returncode}'


def _record_failed_generation(toplevel, failed_file=DEFAULT_FAILED_GENERATIONS, tx_id=None):
    """Record a failed generation basename (and optional tx_id) via pinned dir_fd.
    Returns (True, None) on success or (False, reason) on failure."""
    if not toplevel or STORE_PATH_RE.fullmatch(toplevel) is None:
        return False, 'invalid failed toplevel path'
    name = Path(toplevel).name
    entry_line = f'{name} {tx_id}' if (isinstance(tx_id, str) and HEX32_RE.fullmatch(tx_id)) else name
    target = Path(failed_file)
    try:
        target.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
        dir_fd = os.open(target.parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
    except OSError as exc:
        return False, f'could not open failed-generations directory: {exc}'
    try:
        dinfo = os.fstat(dir_fd)
        if not stat.S_ISDIR(dinfo.st_mode) or dinfo.st_uid != TRUSTED_UID or (dinfo.st_mode & 0o022):
            return False, f'untrusted failed-generations directory: {target.parent}'
        existing = []
        try:
            fd = os.open(
                target.name,
                os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
                dir_fd=dir_fd,
            )
        except FileNotFoundError:
            pass
        else:
            with os.fdopen(fd, 'rb') as stream:
                info = os.fstat(stream.fileno())
                if (not stat.S_ISREG(info.st_mode) or info.st_uid != TRUSTED_UID
                        or (info.st_mode & 0o022) or info.st_size > 65536):
                    return False, f'untrusted or oversized failed-generations file: {target}'
                raw = stream.read(65537)
                if len(raw) > 65536:
                    return False, f'oversized failed-generations file: {target}'
                for line in raw.decode('utf-8', errors='replace').splitlines():
                    entry = line.strip()
                    if entry and entry not in existing:
                        existing.append(entry)
        if not any(line.split()[0] == name for line in existing):
            existing.append(entry_line)
            payload = ('\n'.join(existing[-128:]) + '\n').encode('utf-8')
            tmp_name = f'.failed-gen-{secrets.token_hex(8)}'
            tmp_fd = os.open(
                tmp_name,
                os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC,
                0o644,
                dir_fd=dir_fd,
            )
            try:
                with os.fdopen(tmp_fd, 'wb') as out:
                    os.fchmod(out.fileno(), 0o644)
                    out.write(payload)
                    out.flush()
                    os.fsync(out.fileno())
                os.replace(tmp_name, target.name, src_dir_fd=dir_fd, dst_dir_fd=dir_fd)
                os.fsync(dir_fd)
            except BaseException:
                try:
                    os.unlink(tmp_name, dir_fd=dir_fd)
                except OSError:
                    pass
                raise
        return True, None
    except (OSError, ValueError) as exc:
        return False, f'could not record failed generation: {exc}'
    finally:
        os.close(dir_fd)


def is_booted_generation(toplevel, *, current_system=DEFAULT_CURRENT_SYSTEM,
                         booted_system=DEFAULT_BOOTED_SYSTEM,
                         booted_file=DEFAULT_BOOTED_GENERATIONS,
                         require_history=True):
    """True when `toplevel` is the running/booted system or recorded in booted-generations.
    Conservative by default (`require_history=True`): missing, unreadable, symlinked,
    non-regular, oversized, or malformed boot history protects the generation."""
    if not toplevel:
        return True
    target_name = Path(toplevel).name
    for live in (current_system, booted_system):
        live_top = current_toplevel(live)
        if live_top and (live_top == toplevel or Path(live_top).name == target_name):
            return True
    bf = Path(booted_file)
    try:
        fd = os.open(bf, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    except OSError:
        return require_history
    with os.fdopen(fd, 'rb') as stream:
        info = os.fstat(stream.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != TRUSTED_UID
                or (info.st_mode & 0o022) or info.st_size > 65536):
            return True
        raw = stream.read(65537)
        if len(raw) > 65536:
            return True
        for line in raw.decode('utf-8', errors='replace').splitlines():
            entry = line.strip()
            if not entry:
                continue
            if re.fullmatch(r'[0-9a-df-np-sv-z]{32}-[A-Za-z0-9._+?=-]+', entry) is None:
                return True
            if entry == target_name:
                return True
    return False


def _grub_references_system(grub_cfg, toplevel):
    if not toplevel:
        return True
    path = Path(grub_cfg)
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    except FileNotFoundError:
        return True
    except OSError:
        return False
    with os.fdopen(fd, 'rb') as stream:
        info = os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size > 4 * 1024 * 1024:
            return False
        return toplevel.encode('utf-8') in stream.read(4 * 1024 * 1024)


def cleanup_failed_generation(*, profile, before_gens, before_current, failed_toplevel,
                              tx_id=None, store=None,
                              current_system=DEFAULT_CURRENT_SYSTEM,
                              booted_system=DEFAULT_BOOTED_SYSTEM,
                              booted_file=DEFAULT_BOOTED_GENERATIONS,
                              failed_file=DEFAULT_FAILED_GENERATIONS,
                              gcroots_dir=DEFAULT_GCROOTS_DIR,
                              grub_cfg=Path('/boot/grub/grub.cfg'),
                              prune_firmware=False, run=None):
    """Remove only the single profile generation owned by this failed transaction,
    ensure GRUB still boots the prior generation, prune firmware sets, and drop only
    this transaction's staged manifest and GC root."""
    run = run or _base.default_runner
    errors = []
    verified_removed = []
    profile_restored = True
    grub_ok = True
    firmware_pruned = False

    def record_marker():
        ok, err = _record_failed_generation(failed_toplevel, failed_file=failed_file, tx_id=tx_id)
        if not ok and err:
            errors.append(err)

    if failed_toplevel and STORE_PATH_RE.fullmatch(failed_toplevel):
        after_gens, after_current = system_generations(profile)
        added = [
            num for num, top in sorted(after_gens.items())
            if num not in before_gens and top == failed_toplevel
        ]
        # Ambiguous concurrent creation (>1 new link to same toplevel): preserve both and report.
        if len(added) > 1:
            errors.append(f'ambiguous concurrent profile generations {added}; preserving links')
            record_marker()
            removable = []
        else:
            removable = [
                num for num in added
                if num != before_current
                and not is_booted_generation(
                    after_gens[num], current_system=current_system,
                    booted_system=booted_system, booted_file=booted_file,
                    require_history=True,
                )
            ]
            if added and not removable:
                errors.append(f'preserved generation(s) {added} because boot history is missing, invalid, or marks it booted')
        if removable:
            if after_current in removable:
                if before_current is not None and before_current in after_gens:
                    sw = run(['nix-env', '-p', str(profile), '--switch-generation', str(before_current)])
                    _, cur_after_sw = system_generations(profile)
                    if sw.returncode != 0 or cur_after_sw != before_current:
                        profile_restored = False
                        errors.append(f'could not restore profile to generation {before_current}: {_tail(sw)}')
                else:
                    profile_restored = False
                    errors.append('no prior profile generation available to restore')
            if profile_restored:
                prior_top = before_gens.get(before_current) if before_current is not None else None
                if prior_top and not _grub_references_system(grub_cfg, prior_top):
                    repair = run([str(Path(prior_top) / 'bin/switch-to-configuration'), 'boot'])
                    if repair.returncode != 0 or not _grub_references_system(grub_cfg, prior_top):
                        grub_ok = False
                        errors.append(f'could not restore GRUB menu for generation {before_current}: {_tail(repair)}')
                if grub_ok:
                    live_gens, live_cur = system_generations(profile)
                    to_delete = [
                        num for num in removable
                        if num in live_gens and num != live_cur
                        and live_gens[num] == failed_toplevel
                        and not is_booted_generation(
                            live_gens[num], current_system=current_system,
                            booted_system=booted_system, booted_file=booted_file,
                            require_history=True,
                        )
                    ]
                    if to_delete:
                        dl = run(['nix-env', '-p', str(profile), '--delete-generations', *(str(n) for n in to_delete)])
                        post_gens, _ = system_generations(profile)
                        verified_removed = [num for num in to_delete if num not in post_gens]
                        remaining = [num for num in to_delete if num in post_gens]
                        if dl.returncode != 0 or remaining:
                            errors.append(f'could not remove failed generation(s) {remaining or to_delete}: {_tail(dl)}')
                            record_marker()
                else:
                    record_marker()
            else:
                record_marker()

    if grub_ok and (verified_removed or prune_firmware):
        pr = run([str(FIRMWARE_TOOL), 'prune', '--profile', str(profile)])
        if pr.returncode == 0:
            firmware_pruned = True
        else:
            errors.append(f'could not prune firmware sets: {_tail(pr)}')

    # Keep staged manifest and staged GC root consistent and tied to this transaction.
    if failed_toplevel and not errors:
        owns_staged = True
        if store is not None and tx_id is not None and store.staged.is_dir():
            try:
                m = json.loads(read_regular_bytes(store.staged / 'manifest.json', 262144).decode('utf-8'))
                owns_staged = (m.get('transaction_id') == tx_id and m.get('toplevel') == failed_toplevel)
            except (OSError, ValueError):
                owns_staged = False
        if owns_staged:
            if store is not None and store.staged.is_dir():
                remove_staged(store)
            staged_root = Path(gcroots_dir) / 'staged'
            try:
                if staged_root.is_symlink() and os.readlink(staged_root) == failed_toplevel:
                    staged_root.unlink(missing_ok=True)
            except OSError as exc:
                errors.append(f'could not unlink staged GC root: {exc}')

    if verified_removed:
        print(
            f'wros-update: removed failed generation(s) {verified_removed}'
            + (' and pruned firmware sets' if firmware_pruned else ''),
            file=sys.stderr, flush=True,
        )
    if errors:
        print(f'wros-update: cleanup warnings: {"; ".join(errors)}', file=sys.stderr, flush=True)

    return {
        'cleaned_generations': verified_removed,
        'profile_restored': profile_restored,
        'grub_ok': grub_ok,
        'firmware_pruned': firmware_pruned,
        'errors': errors,
    }


def restore_rollback_profile(profile, before_gens, before_current, manifest, grub_cfg, run):
    """Restore only the selection made by this rollback. Never remove a generation."""
    generations, current = system_generations(profile)
    prior = before_gens.get(before_current)
    if not prior or generations.get(before_current) != prior:
        fail('cannot verify the prior profile generation after failed rollback')
    if current != before_current:
        if (generations.get(current) != manifest['toplevel']
                or current != manifest.get('generation', current)
                or ('generation' not in manifest and current in before_gens)):
            fail('profile changed independently during rollback')
        result = run(['nix-env', '-p', str(profile), '--switch-generation', str(before_current)])
        generations, current = system_generations(profile)
        if result.returncode or current != before_current or generations.get(current) != prior:
            fail('could not restore the prior profile after failed rollback')
    repair = run([str(Path(prior) / 'bin/switch-to-configuration'), 'boot'])
    generations, current = system_generations(profile)
    if (repair.returncode or current != before_current or generations.get(current) != prior
            or not Path(grub_cfg).is_file() or not _grub_references_system(grub_cfg, prior)):
        fail('could not verify the prior boot menu after failed rollback')


def apply_staged_transaction(*, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
                             keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                             store_dir=Path('/nix/store'), profile=DEFAULT_PROFILE,
                             current_system=DEFAULT_CURRENT_SYSTEM,
                             booted_system=DEFAULT_BOOTED_SYSTEM,
                             booted_file=DEFAULT_BOOTED_GENERATIONS,
                             gcroots_dir=DEFAULT_GCROOTS_DIR,
                             grub_cfg=Path('/boot/grub/grub.cfg'),
                             runner=None, now=None, live=False, **_unused):
    store = Store(state_dir)
    trigger_path = Path(trigger_path)
    run = runner or _base.default_runner
    when = clock(now)
    with store.exclusive(), UpdateProgress(store.public_dir / 'apply-progress.json', console=not live) as progress:
        if not store.staged.is_dir() or not owned_trigger(trigger_path, store.staged):
            fail('no verified staged update owns the update trigger')
        last_applied = store.last_applied()
        try:
            if staged_format(store.staged) == GENERATION_FORMAT:
                details = revalidate_generation_rollback(store.staged, profile=profile, store_dir=store_dir)
            else:
                progress.working('verify')
                details = revalidate_staged_nixos(
                    store.staged, keyring=keyring, signers=signers, now=when,
                    last_applied=last_applied, mode='apply', store_dir=store_dir)
        except ValueError as exc:
            unlink_trigger(trigger_path)
            tx_id = secrets.token_hex(16)
            store.append('failed', tx_id, when, error=str(exc))
            store.publish(trigger_path)
            raise
        manifest = details['manifest']
        tx_id = manifest['transaction_id']
        if live and not manifest.get('live_apply'):
            fail('staged update requires a system restart')
        labels = [f'wros {manifest["wros_version"]}']
        store.append('applying', tx_id, when, packages=labels, toplevel=manifest['toplevel'], live=live,
                     rollback=bool(manifest.get('rollback')), automatic=bool(manifest.get('automatic')))
        unlink_trigger(trigger_path)
        before_gens, before_current = system_generations(profile)
        try:
            if not details['rollback']:
                # A firmware-aware stage already imported the closure and prepared its set.
                # Older bundles still import here. The boot hook uses the selected generation's set.
                import_verified_closure(store.staged, details['closure'], run=run, store_dir=store_dir,
                                        progress=progress)
                progress.working('boot')
            switch_system_generation(manifest['toplevel'], profile=profile, live=live, run=run,
                                     generation=manifest.get('generation'))
        except (ValueError, OSError, subprocess.SubprocessError) as exc:
            cleanup = {'cleaned_generations': [], 'errors': []}
            if details['rollback']:
                try:
                    restore_rollback_profile(profile, before_gens, before_current, manifest, grub_cfg, run)
                except (OSError, ValueError, subprocess.SubprocessError) as recovery_error:
                    cleanup['errors'].append(str(recovery_error))
            else:
                try:
                    cleanup = cleanup_failed_generation(
                        profile=profile, before_gens=before_gens, before_current=before_current,
                        failed_toplevel=manifest['toplevel'], tx_id=tx_id, store=store,
                        current_system=current_system,
                        booted_system=booted_system, booted_file=booted_file,
                        gcroots_dir=gcroots_dir, prune_firmware=True, run=run,
                    )
                except Exception as cleanup_exc:
                    cleanup['errors'].append(str(cleanup_exc))
            extra = {}
            if cleanup.get('cleaned_generations'):
                extra['cleaned_generations'] = cleanup['cleaned_generations']
            if cleanup.get('errors'):
                extra['cleanup_errors'] = cleanup['errors']
            error = str(exc)
            if details['rollback'] and cleanup['errors']:
                error += f". Boot recovery failed: {cleanup['errors'][0]}"
            store.append('failed', tx_id, when, packages=labels, error=error, **extra)
            store.publish(trigger_path)
            if error != str(exc):
                raise ValueError(error) from exc
            raise
        # Once the closure is in /nix/store, remove staged/cache/ so installed/ and previous/
        # never retain duplicate NAR copies on the 32 GB eMMC (U4).
        shutil.rmtree(store.staged / 'cache', ignore_errors=True)
        if details['rollback']:
            keep_gone_back(store)
            end_probation(store)
        else:
            keep_installed(store)
            store.record_applied(details['release']['date'], tx_id, manifest['review_id'])
            if not live:
                start_probation(store, tx_id)
        store.append('completed', tx_id, when, packages=labels, toplevel=manifest['toplevel'],
                     rollback=bool(manifest.get('rollback')), automatic=bool(manifest.get('automatic')))
        update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
        store.publish(trigger_path)
        return {
            'status': 'completed',
            'transaction_id': tx_id,
            'toplevel': manifest['toplevel'],
            'version': manifest['wros_version'],
        }


ORIGINAL_MANIFEST = 'original-manifest.json'


def restore_original(tree):
    """A version gone back to is the one that was kept, so it keeps the name and the date it was
    verified under. With those of the one transaction, it could be gone back to only once. The
    copy lies beside the manifest from staging on, so a stop anywhere is made good later."""
    path = tree / ORIGINAL_MANIFEST
    try:
        if os.path.lexists(path):
            atomic_write(tree / 'manifest.json', read_regular_bytes(path, 262144), 0o600, 0o700)
            path.unlink()
            fsync_dir(tree)
    except (OSError, ValueError) as error:
        # The version itself is in place, so this stops nothing. The next start tries again.
        print(f'Could not put back the record of the kept version from {path}: {error}', file=sys.stderr)


def keep_gone_back(store):
    _base.keep_gone_back(store)
    restore_original(store.installed)


def staged_format(staged_dir):
    try:
        manifest = json.loads(read_regular_bytes(Path(staged_dir) / 'manifest.json', 262144).decode('utf-8'))
    except (ValueError, OSError):
        return None
    return manifest.get('format') if isinstance(manifest, dict) else None


def revalidate_generation_rollback(staged_dir, *, profile=DEFAULT_PROFILE, store_dir=REAL_STORE_DIR):
    """A staged go-back to an existing system generation. Nothing was downloaded, so there is no
    signature to re-check: the target must still be that generation of the root-owned system
    profile, and still in the store."""
    staged = Path(staged_dir)
    require_private_entry(staged, 'dir')
    require_private_entry(staged / 'manifest.json', 'file')
    manifest = json.loads(read_regular_bytes(staged / 'manifest.json', 262144).decode('utf-8'))
    if (not isinstance(manifest, dict) or manifest.get('version') != MANIFEST_VERSION
            or manifest.get('format') != GENERATION_FORMAT or manifest.get('rollback') is not True):
        fail('invalid staged go-back manifest')
    tx_id = manifest.get('transaction_id')
    if not isinstance(tx_id, str) or HEX32_RE.fullmatch(tx_id) is None:
        fail('invalid staged update transaction id')
    number = manifest.get('generation')
    generations, _ = system_generations(profile)
    if not isinstance(number, int) or generations.get(number) != manifest.get('toplevel'):
        fail('the generation to go back to is no longer in the system profile')
    if not store_has_path(manifest['toplevel'], store_dir=store_dir):
        fail('previous generation closure is not present in /nix/store')
    return {'manifest': manifest, 'tx_id': tx_id, 'closure': {'toplevel': manifest['toplevel']},
            'release': None, 'fingerprint': None, 'rollback': True}


def execute_offline_boot_transaction(**kwargs):
    return apply_staged_transaction(live=False, **kwargs)


def apply_staged_now(**kwargs):
    return apply_staged_transaction(live=True, **kwargs)


def prune_old_generations_and_gc(store, *, profile=DEFAULT_PROFILE, gcroots_dir=DEFAULT_GCROOTS_DIR,
                                 current_system=DEFAULT_CURRENT_SYSTEM, trigger_path=DEFAULT_TRIGGER, run=None,
                                 retry_only=False):
    """Delete older system generations and collect unreferenced store paths once healthy (U4)."""
    run = run or _base.default_runner
    with store.exclusive():
        if os.path.lexists(trigger_path):
            return  # the staged firmware set is not in the profile until apply
        pending = store.dir / 'firmware-prune.json'
        if retry_only:
            if not pending.exists() or os.path.lexists(store.probation_path) or store.staged.exists():
                return
            saved = json.loads(read_regular_bytes(pending, 4096))
            generations, number = system_generations(profile)
            top = current_toplevel(current_system)
            if (not top or generations.get(number) != top or saved != {'generation': number, 'toplevel': top}):
                return
            if run([str(FIRMWARE_TOOL), 'prune', '--profile', str(profile)]).returncode == 0:
                pending.unlink()
                fsync_dir(store.dir)
            return
        update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
        # Keep the current generation and at most 1 previous generation in the system profile.
        deleted = run(['nix-env', '-p', str(profile), '--delete-generations', '+2'])
        if deleted.returncode == 0:
            generations, number = system_generations(profile)
            top = current_toplevel(current_system)
            record = {'generation': number, 'toplevel': top}
            noted = not top or generations.get(number) != top
            if not noted:
                # A full disk must not stop the cleanup that makes room on it.
                with suppress(OSError):
                    json_write(pending, record)
                    noted = True
            if run([str(FIRMWARE_TOOL), 'prune', '--profile', str(profile)]).returncode == 0:
                noted = True
                with suppress(OSError):
                    pending.unlink(missing_ok=True)
                    fsync_dir(store.dir)
            run(['nix-collect-garbage'])
            if not noted:
                json_write(pending, record)
        else:
            run(['nix-collect-garbage'])


# How many seconds the cleanup after an update waits for another request to finish. The app gives all of
# it READY_TIMEOUT_SECS (crates/wros-sys/src/linux/invocation.rs).
CLEANUP_WAIT = 30


def report_health(what, *, download_cache=ONLINE_CACHE, version_file=DEFAULT_VERSION_FILE,
                  state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
                  profile=DEFAULT_PROFILE, gcroots_dir=DEFAULT_GCROOTS_DIR,
                  current_system=DEFAULT_CURRENT_SYSTEM, runner=None):
    res = _base.report_health(what, state_dir=state_dir, trigger_path=trigger_path)
    if what == 'ready' and res.get('status') in ('ready', 'none'):
        for left in reversed(range(CLEANUP_WAIT)):
            try:
                prune_old_generations_and_gc(
                    Store(state_dir), profile=profile, gcroots_dir=gcroots_dir,
                    current_system=current_system, trigger_path=trigger_path, run=runner,
                    retry_only=res['status'] == 'none')
            except StateBusy as error:
                # Another request took the state just after probation ended. Skipped now, the old
                # versions would stay until the next update.
                if left:
                    time.sleep(1)
                    continue
                print(f'Could not remove old versions; the next update does: {error}', file=sys.stderr)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                # A failed firmware prune must not change the healthy boot result.
                print(f'Could not remove old versions; WrOS tries again later: {error}', file=sys.stderr)
            break
        if res['status'] == 'none':
            # The app only asks while the public status says a version is still proving itself. That
            # can be left from a time when the status couldn't be written.
            store = Store(state_dir)
            with suppress(OSError, StateBusy), store.exclusive():
                store.publish(Path(trigger_path))
        if res['status'] == 'ready':
            clear_or_report(cache=download_cache, version_file=version_file, current_system=current_system)
    return res


def clear_or_report(**where):
    """A download that can't be cleared must not change a healthy result. The next start tries again."""
    try:
        clear_installed_downloads(**where)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'Could not clear the finished update download: {error}', file=sys.stderr)


def stage_rollback(*, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, state_dir=DEFAULT_STATE_DIR,
                   trigger_path=DEFAULT_TRIGGER, now=None, version_file=DEFAULT_VERSION_FILE,
                   current_system=DEFAULT_CURRENT_SYSTEM, store_dir=Path('/nix/store'),
                   gcroots_dir=DEFAULT_GCROOTS_DIR, profile=DEFAULT_PROFILE, **_unused):
    store = Store(state_dir)
    with store.exclusive():
        return stage_rollback_locked(
            store, keyring=keyring, signers=signers, trigger_path=Path(trigger_path),
            when=clock(now), version_file=version_file, current_system=current_system,
            store_dir=store_dir, gcroots_dir=gcroots_dir, automatic=False, profile=profile)


def stage_rollback_locked(store, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                          trigger_path=DEFAULT_TRIGGER, when=None,
                          version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM,
                          store_dir=Path('/nix/store'), gcroots_dir=DEFAULT_GCROOTS_DIR,
                          automatic=False, profile=DEFAULT_PROFILE, probation_id=None):
    when = clock(when)
    if os.path.lexists(trigger_path):
        fail('another offline update is already pending; original preserved')
    clear_partials(store)
    records = store.records()
    if records and records[-1]['state'] == 'applying':
        fail('an interrupted update transaction must be reconciled before going back')
    # NixOS keeps the previous system generation (and GRUB lists it): going back is going to it.
    # The signed tree kept from an earlier update (rc13's mechanism) is only the fallback for a
    # profile without generations.
    target = previous_generation(profile, store_dir=store_dir)
    if target is not None:
        return stage_generation_rollback(
            store, target, trigger_path=Path(trigger_path), when=when, version_file=version_file,
            current_system=current_system, gcroots_dir=gcroots_dir, automatic=automatic, probation_id=probation_id)
    if not store.previous.is_dir() or store.previous.is_symlink():
        fail('there is no previous version to go back to')
    restore_original(store.previous)
    try:
        current = json.loads(read_regular_bytes(store.installed / 'manifest.json', 262144).decode('utf-8'))
        installed_target = current['wros_version']
    except (ValueError, OSError, KeyError, TypeError):
        fail('the installed update is not recorded, so going back is unavailable')
    have_ver = current_installed_version(version_file=version_file, current_system=current_system)
    if have_ver is not None and not compare_versions(have_ver, 'eq', installed_target):
        fail('the running system does not match the recorded installed update; going back is unavailable')
    details = revalidate_staged_nixos(
        store.previous, keyring=keyring, signers=signers, now=when, mode='rollback', store_dir=store_dir)
    prev_manifest = details['manifest']
    prev_ver = prev_manifest['wros_version']
    if not compare_versions(prev_ver, 'lt', installed_target):
        fail('the previous version is not older than the installed one')
    prev_top = prev_manifest['toplevel']
    if not store_has_path(prev_top, store_dir=store_dir):
        fail('previous generation closure is not present in /nix/store')
    tx_id = secrets.token_hex(16)
    partial = store.dir / f'staged.{tx_id}.partial'
    try:
        shutil.copytree(store.previous, partial, symlinks=True)
        manifest = prev_manifest | {
            'rollback_source': prev_manifest['transaction_id'],
            'transaction_id': tx_id,
            'recorded_at_utc': when.isoformat(),
            'rollback': True,
            'automatic': automatic,
            'rollback_from': [f'wros {installed_target}'],
            'live_apply': False,
        }
        if not os.path.lexists(partial / ORIGINAL_MANIFEST):  # one that couldn't be put back is the original
            atomic_write(partial / ORIGINAL_MANIFEST, read_regular_bytes(store.previous / 'manifest.json', 262144),
                         0o600, 0o700)
        json_write(partial / 'manifest.json', manifest)
        if os.path.lexists(store.staged):
            remove_staged(store)
        os.rename(partial, store.staged)
        fsync_dir(store.dir)
    except BaseException:
        shutil.rmtree(partial, ignore_errors=True)
        raise
    labels = [f'wros {prev_ver}']
    store.append('staged', tx_id, when, packages=labels, review_id=manifest['review_id'],
                 rollback=True, automatic=automatic, probation_id=probation_id, signer=details['fingerprint'],
                 suite=details['release']['suite'], date=details['release']['date'].isoformat(),
                 toplevel=prev_top)
    os.symlink(str(store.staged), trigger_path)
    fsync_dir(Path(trigger_path).parent)
    update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
    store.publish(trigger_path)
    return {
        'status': 'staged',
        'transaction_id': tx_id,
        'review_id': manifest['review_id'],
        'packages': 1,
        'toplevel': prev_top,
        'restart_required': True,
        'rollback': True,
    }


def stage_generation_rollback(store, target, *, trigger_path, when, version_file, current_system,
                              gcroots_dir, automatic, probation_id=None):
    """Stage going back to an existing system generation; applied in the same offline boot as an
    update (so cancel, probation and the recovery menu work unchanged), by
    nix-env --switch-generation."""
    number, prev_top, prev_ver = target
    have_ver = current_installed_version(version_file=version_file, current_system=current_system)
    if have_ver is not None and not compare_versions(prev_ver, 'lt', have_ver):
        fail('the previous version is not older than the installed one')
    tx_id = secrets.token_hex(16)
    review_id = hashlib.sha256(f'generation {number} {prev_top}'.encode('utf-8')).hexdigest()
    partial = store.dir / f'staged.{tx_id}.partial'
    try:
        partial.mkdir(mode=0o700)
        json_write(partial / 'manifest.json', {
            'version': MANIFEST_VERSION,
            'format': GENERATION_FORMAT,
            'verified': True,
            'transaction_id': tx_id,
            'review_id': review_id,
            'recorded_at_utc': when.isoformat(),
            'toplevel': prev_top,
            'generation': number,
            'wros_version': prev_ver,
            'packages': [{'name': 'wros', 'version': prev_ver}],
            'rollback': True,
            'automatic': automatic,
            'rollback_from': [f'wros {have_ver}'] if have_ver else [],
            'live_apply': False,
        })
        if os.path.lexists(store.staged):
            remove_staged(store)
        os.rename(partial, store.staged)
        fsync_dir(store.dir)
    except BaseException:
        shutil.rmtree(partial, ignore_errors=True)
        raise
    store.append('staged', tx_id, when, packages=[f'wros {prev_ver}'], review_id=review_id,
                 rollback=True, automatic=automatic, probation_id=probation_id, toplevel=prev_top, generation=number)
    os.symlink(str(store.staged), trigger_path)
    fsync_dir(Path(trigger_path).parent)
    update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
    store.publish(trigger_path)
    return {
        'status': 'staged',
        'transaction_id': tx_id,
        'review_id': review_id,
        'packages': 1,
        'toplevel': prev_top,
        'restart_required': True,
        'rollback': True,
    }


def cancel_staged(*, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
                  gcroots_dir=DEFAULT_GCROOTS_DIR, current_system=DEFAULT_CURRENT_SYSTEM, now=None):
    res = _base.cancel_staged(state_dir=state_dir, trigger_path=trigger_path, now=now)
    try:
        update_gc_roots(Store(state_dir), gcroots_dir=gcroots_dir, current_system=current_system)
    except OSError:
        pass
    return res


def repair_updates(*, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
                   keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                   profile=DEFAULT_PROFILE, current_system=DEFAULT_CURRENT_SYSTEM,
                   gcroots_dir=DEFAULT_GCROOTS_DIR, runner=None, now=None, **_unused):
    store = Store(state_dir)
    run = runner or _base.default_runner
    when = clock(now)
    try:
        with store.exclusive():
            clear_partials(store)
            unlink_trigger(trigger_path)
            # Rewrite the boot entries for the profile's current generation. Not /run/current-system:
            # in the recovery menu that is the recovery specialisation, and setting the profile to
            # it made every later normal boot start the recovery configuration. And no new
            # generation: re-activating the current one is NixOS's own repair, and a duplicate
            # generation looked like something to go back to.
            generations, current = system_generations(profile)
            profile_top = generations.get(current) if current is not None else None
            target_top = _manifest_toplevel(store.installed / 'manifest.json') or profile_top
            # The store's database and paths, then the contents of what will boot. Only that closure
            # is hashed: the whole store is slow on the laptop's eMMC, and a path an older
            # generation kept (one an installer's chroot once wrote bytecode into) must not stop
            # repairing the system that boots.
            res = run(['nix-store', '--verify'])
            if res.returncode == 0:
                closure = []
                if target_top:
                    query = run(['nix-store', '--query', '--requisites', target_top])
                    closure = (query.stdout or '').split() if query.returncode == 0 else []
                    closure = closure or [target_top]
                res = (run(['nix-store', '--verify-path', *closure]) if closure
                       else run(['nix-store', '--verify', '--check-contents']))
            if res.returncode != 0:
                fail('Nix store integrity check failed; re-stage a signed update bundle to restore missing paths'
                     f' ({_tail(res)})')
            if target_top and target_top == profile_top:
                res = run([str(Path(target_top) / 'bin/switch-to-configuration'), 'boot'])
                if res.returncode != 0:
                    fail(f'switch-to-configuration boot failed: {_tail(res)}')
            elif target_top:
                switch_system_generation(target_top, profile=profile, live=False, run=run)
            records = store.records()
            tx_id = records[-1]['transaction_id'] if records else secrets.token_hex(16)
            store.append('recovered', tx_id, when, note='verified nix store and boot profile')
            update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
            store.publish(trigger_path)
            return {'status': 'recovered', 'message': 'Nix store and system boot generation were verified and repaired.'}
    except StateBusy:
        return {'status': 'failed', 'message': 'An update operation is running; try again when it finishes.'}
    except ValueError as exc:
        return {'status': 'failed', 'message': str(exc)}


def recover_boot_probation(store, latest, *, profile, current_system, booted_system,
                           keyring, signers, store_dir, when):
    target = latest.get('toplevel')
    if (latest.get('rollback') or latest.get('live') or not target
            or os.path.lexists(store.probation_path)
            or current_toplevel(booted_system) != target or current_toplevel(current_system) != target):
        return
    generations, current = system_generations(profile)
    if generations.get(current) != target:
        return
    # A crash may leave the verified transaction on either side of keep_installed.
    candidates = [tree for tree in (store.staged, store.installed)
                  if _manifest_toplevel(tree / 'manifest.json') == target]
    if len(candidates) != 1:
        return
    try:
        details = revalidate_staged_nixos(candidates[0], keyring=keyring, signers=signers,
                                          now=when, mode='recovery', store_dir=store_dir)
    except (ValueError, KeyError, TypeError):
        return
    if (details['rollback'] or details['tx_id'] != latest['transaction_id']
            or details['closure']['toplevel'] != target):
        return
    floor = store.last_applied()
    if floor and floor > details['release']['date']:
        return
    start_probation(store, latest['transaction_id'])


def reconcile(*, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
              keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
              version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM,
              store_dir=Path('/nix/store'), gcroots_dir=DEFAULT_GCROOTS_DIR,
              profile=DEFAULT_PROFILE, runner=None, now=None, booted_system=DEFAULT_BOOTED_SYSTEM,
              download_cache=None, **_unused):
    store = Store(state_dir)
    if not os.path.lexists(store.dir):
        return {'status': 'idle', 'message': 'No update state.'}
    when = clock(now)
    try:
        with store.exclusive():
            clear_partials(store)
            records = store.records()
            finish_keeping(store, records, Path(trigger_path))
            for tree in (store.installed, store.previous):
                restore_original(tree)
            latest = records[-1] if records else None
            if latest is not None and latest['state'] == 'applying':
                recover_boot_probation(store, latest, profile=profile, current_system=current_system,
                                       booted_system=booted_system, keyring=keyring, signers=signers,
                                       store_dir=store_dir, when=when)
                store.append('interrupted', latest['transaction_id'], when,
                             error='update switch was interrupted before completion')
            probation = read_probation(store)
            if probation is not None:
                started = probation.get('started_boot')
                if started is not None and started != read_boot_id():
                    probation = probation | {'failed_logins': probation['failed_logins'] + 1, 'started_boot': None}
                can_go_back = (previous_generation(profile, store_dir=store_dir) is not None
                               or store.previous.is_dir())
                if probation['failed_logins'] >= PROBATION_FAILED_LOGINS and can_go_back:
                    # A full disk or a crash between journal commit and symlink
                    # creation must leave enough evidence to resume exactly once.
                    json_write(store.probation_path, probation)
                    trigger = Path(trigger_path)
                    parent_id = probation.get('transaction_id')
                    if (latest and latest['state'] == 'staged' and latest.get('automatic')
                            and latest.get('rollback') and parent_id and latest.get('probation_id') == parent_id):
                        if staged_format(store.staged) == GENERATION_FORMAT:
                            checked = revalidate_generation_rollback(store.staged, profile=profile,
                                                                     store_dir=store_dir)
                            target = previous_generation(profile, store_dir=store_dir)
                            if not target or target[:2] != (checked['manifest']['generation'], latest['toplevel']):
                                fail('the automatic rollback generation changed')
                        else:
                            checked = revalidate_staged_nixos(store.staged, keyring=keyring, signers=signers,
                                                              now=when, store_dir=store_dir)
                        manifest = checked['manifest']
                        if (not manifest.get('automatic') or not checked['rollback']
                                or checked['tx_id'] != latest['transaction_id']
                                or manifest.get('toplevel') != latest.get('toplevel')):
                            fail('automatic rollback does not match the recorded transaction')
                        if not os.path.lexists(trigger):
                            os.symlink(str(store.staged), trigger)
                        if not owned_trigger(trigger, store.staged):
                            fail('another offline update is already pending; original preserved')
                        fsync_dir(trigger.parent)
                        update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
                        store.publish(trigger)
                    else:
                        stage_rollback_locked(
                            store, keyring=keyring, signers=signers, trigger_path=trigger,
                            when=when, version_file=version_file, current_system=current_system,
                            store_dir=store_dir, gcroots_dir=gcroots_dir, automatic=True, profile=profile,
                            probation_id=parent_id)
                    end_probation(store)
                    store.publish(trigger)  # staging published while probation was still on
                    return {'status': 'going-back',
                            'message': 'The new version did not start twice; going back to the previous one.'}
                json_write(store.probation_path, probation)
            update_gc_roots(store, gcroots_dir=gcroots_dir, current_system=current_system)
            store.publish(trigger_path)
    except StateBusy:
        return {'status': 'busy', 'message': 'An update operation owns the state; nothing to reconcile.'}
    # The app stops reporting once a version is confirmed, so a firmware prune that failed then
    # gets its next try here, at the start of every session.
    try:
        prune_old_generations_and_gc(store, profile=profile, gcroots_dir=gcroots_dir,
                                     current_system=current_system, trigger_path=trigger_path,
                                     run=runner, retry_only=True)
    except (OSError, ValueError, subprocess.SubprocessError, StateBusy):
        pass  # it stays recorded for the next start
    # The same goes for its download, once the version has proved itself.
    if probation is None and not going_back_by_itself(store):
        clear_or_report(cache=download_cache or ONLINE_CACHE, version_file=version_file,
                        current_system=current_system)
    return {'status': 'idle', 'message': 'Update state is consistent.'}


def inspect_recovery(mountinfo_text=None, state_dir=DEFAULT_STATE_DIR,
                     trigger_path=DEFAULT_TRIGGER, **_unused):
    if mountinfo_text is None:
        mountinfo_text = Path('/proc/self/mountinfo').read_text(encoding='utf-8', errors='replace')
    mounts = parse_mountinfo(mountinfo_text)
    root_fs, root_dev = mounts.get('/', ('unknown', 'unknown'))
    separate_home = '/home' in mounts
    state_dir = Path(state_dir)
    trigger_path = Path(trigger_path)
    public = read_public_status(state_dir) or {}
    update_state = public.get('update_state', 'idle')
    staged_update = update_state == 'staged' and owned_trigger(trigger_path, state_dir / 'staged')
    staged_packages = [p for p in public.get('packages', []) if isinstance(p, str)] if staged_update else []
    if not staged_update and update_state == 'staged':
        update_state = 'idle'
    prev = public.get('previous_version') if isinstance(public.get('previous_version'), str) else None
    strategy = (
        'Each update installs a complete new WrOS beside the one you have and keeps that one in the '
        'start menu, so you can go back. Make an encrypted project backup before major changes.'
    )
    return {
        'root_filesystem': root_fs,
        'root_device': root_dev,
        'separate_home': separate_home,
        'rollback_capable': prev is not None,
        'rollback_strategy': strategy,
        'interrupted_dpkg': False,
        'unconfigured_packages': [],
        'staged_update': staged_update,
        'staged_packages': staged_packages,
        'firmware_missing': public.get('firmware_missing', []) if staged_update else [],
        'update_state': update_state,
        'previous_version': prev,
        'probation': public.get('probation') is True,
        'went_back': public.get('went_back') is True,
        'went_back_automatically': public.get('went_back_automatically') is True,
        'status': f'Root filesystem: {root_fs} (each update keeps the version before it).',
    }


def read_online_manifest(base_url, now, keyring, signers, package_keyring, opener, seen=None):
    inrelease = http_get(base_url + 'InRelease', 1024 * 1024, opener, seen=seen)
    _, release_text = verify_signed_metadata({'InRelease': inrelease}, keyring=keyring,
                                             signers=signers, package_keyring=package_keyring)
    release = parse_release(release_text, now=now, suites=PINNED_SUITES)
    expected_sha, expected_size = release['entries'][CLOSURE_MANIFEST_NAME]
    manifest_raw = http_get(base_url + CLOSURE_MANIFEST_NAME, LIMIT, opener)
    if hashlib.sha256(manifest_raw).hexdigest() != expected_sha or len(manifest_raw) != expected_size:
        fail('closure-manifest.json SHA-256 or byte size does not match signed Release metadata')
    return inrelease, manifest_raw, parse_closure_manifest(manifest_raw)


def check_online(*, base_url=ONLINE_URL, now=None, keyring=DEFAULT_KEYRING,
                 signers=DEFAULT_SIGNERS, version_file=DEFAULT_VERSION_FILE,
                 current_system=DEFAULT_CURRENT_SYSTEM, store_dir=REAL_STORE_DIR,
                 package_keyring=None, opener=None, **_unused):
    moment = clock(now)
    reads = moment.astimezone().strftime('%Y-%m-%d %H:%M')
    installed = current_installed_version(version_file=version_file, current_system=current_system)
    result = {'status': 'invalid', 'version': None, 'installed': installed, 'clock': reads}
    seen = {}
    keyring = resolve_trust_anchor(keyring)
    signers = resolve_trust_anchor(signers)
    try:
        _, _, closure = read_online_manifest(base_url, now, keyring, signers, package_keyring, opener, seen)
    except (OSError, TimeoutError) as exc:
        if getattr(exc, 'code', None) == 404 and str(getattr(exc, 'url', '')).endswith('/InRelease'):
            return result | {'status': 'unpublished'}
        wrong = tls_clock_failure(exc) or moment < CLOCK_FLOOR
        return result | {'status': 'clock' if wrong else 'unreachable'}
    except (ValueError, KeyError) as exc:
        text = str(exc)
        if moment < CLOCK_FLOOR:
            status = 'clock'
        elif 'has expired (Valid-Until passed)' in text and server_agrees(seen, moment):
            status = 'expired'
        elif any(failure in text for failure in CLOCK_FAILURES):
            status = 'clock'
        else:
            status = 'invalid'
        return result | {'status': status}
    newer = installed is None or compare_versions(closure['version'], 'gt', installed)
    if newer and (needs := missing_baseline(closure, store_dir)) is not None:
        return result | {'status': 'needs-earlier-update', 'version': closure['version'], 'needs': needs}
    return result | {'status': 'available' if newer else 'current', 'version': closure['version']}


FETCH_PROGRESS_NAME = 'progress.json'
FETCH_WORKERS = 4
FETCH_TRIES = 4
RETRY_PAUSE = 5  # seconds, doubled after each failed try
FETCH_KEPT = 'Downloaded files are kept so the next try can continue.'
FETCH_LOCK_NAME = '.fetch-private.lock'  # an older WrOS's .fetch.lock could be opened by anyone


class IncompleteDownload(ValueError):
    """The response ended before the complete file could be verified."""


class UpdateProgress:
    """Publish activity for Settings, and report offline apply steps to the boot console."""

    def __init__(self, path, version='', total=0, *, console=False):
        self.path = path
        self.version, self.total, self.done = version, total, 0
        self.written = 0.0
        self.lock = Lock()
        self.console = console

    def __enter__(self):
        self.clear(self.path)
        return self

    def __exit__(self, *_exc):
        self.clear(self.path)

    def write(self, step, force=False):
        now = time.monotonic()
        if not force and now - self.written < 0.5:
            return
        self.written = now
        record = {'step': step, 'version': self.version, 'done': self.done, 'total': self.total}
        tmp = self.path.with_name('.' + self.path.name + '.tmp')
        try:
            with os.fdopen(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW,
                                   0o600), 'w', encoding='utf-8') as handle:
                json.dump(record, handle)
            os.chmod(tmp, 0o644)
            os.replace(tmp, self.path)
        except OSError:
            pass

    def add(self, size):
        with self.lock:
            self.done += size
            self.write('download')

    def working(self, step):
        self.write(step, force=True)
        if self.console:
            message = {
                'verify': 'Checking the WrOS update...',
                'unpack': 'Unpacking the update into the system store...',
                'boot': 'Setting up the boot entry...',
            }[step]
            with suppress(OSError):
                print(message, file=sys.stderr, flush=True)
            if plymouth := os.environ.get('WROS_UPDATE_PLYMOUTH'):
                with suppress(OSError, subprocess.SubprocessError):
                    subprocess.run([plymouth, 'display-message', '--text=' + message],
                                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, timeout=2, env=safe_env())

    @staticmethod
    def clear(path):
        try:
            path.unlink()
        except OSError:
            pass


class DownloadConnections:
    """One worker's HTTP/1.1 connections, isolated by scheme and authority."""

    def __init__(self, stopped):
        self.stopped = stopped
        self.connections = {}
        self.active_socket = None

    @contextmanager
    def open(self, request, timeout):
        request = request if isinstance(request, urllib.request.Request) else urllib.request.Request(request)
        url = urllib.parse.urlsplit(request.full_url)
        origin = (url.scheme, url.netloc)
        connection = self.connections.get(origin)
        if connection is None:
            connect = {'http': http.client.HTTPConnection, 'https': http.client.HTTPSConnection}[url.scheme]
            connection = self.connections[origin] = connect(url.netloc, timeout=timeout)
        try:
            if connection.sock is None:
                try:
                    connection.connect()
                except socket.gaierror as error:
                    if error.errno != socket.EAI_AGAIN:
                        raise
                    raise urllib.error.URLError(error) from error
            self.active_socket = connection.sock
            if self.stopped.is_set():
                raise CancelledError()
            agent = f'Python-urllib/{sys.version_info.major}.{sys.version_info.minor}'
            headers = {'User-Agent': agent, **dict(request.header_items())}
            connection.request('GET', request.selector or '/', headers=headers)
            with connection.getresponse() as response:
                if not 200 <= response.status < 300:
                    raise urllib.error.HTTPError(request.full_url, response.status, response.reason,
                                                 response.headers, None)
                yield response
                if not response.isclosed() or response.length not in (0, None):
                    connection.close()
        except BaseException:
            connection.close()
            raise
        finally:
            self.active_socket = None

    def interrupt(self):
        # Keep the socket even if HTTP hands ownership of a closing connection to the response.
        if (active := self.active_socket) is not None:
            with suppress(OSError):
                active.shutdown(socket.SHUT_RDWR)

    def close(self):
        for connection in self.connections.values():
            connection.close()


def _download_matches(path, expected_sha256):
    with regular_stream(path) as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest() == expected_sha256


def _saved_download_size(path, size, sha256, *, allow_short=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return 0
    if (stat.S_ISREG(info.st_mode) and info.st_uid == TRUSTED_UID
            and not info.st_mode & 0o022 and info.st_nlink == 1):
        if ((allow_short and info.st_size < size)
                or (info.st_size == size and _download_matches(path, sha256))):
            return info.st_size
    path.unlink()
    return 0


def _stream_download(url, part, offset, size, opener, timeout, report, stopped, timing):
    request = urllib.request.Request(url, headers={'Range': f'bytes={offset}-'}) if offset else url
    with opener.open(request, timeout=timeout) as response:
        status = getattr(response, 'status', 200)
        timing['http_status'] = status
        if status == 200:
            offset = 0  # The response already carries the whole file.
        elif not (offset and status == 206 and re.fullmatch(
                rf'bytes {offset}-[0-9]+/(?:[0-9]+|\*)', response.headers.get('Content-Range', ''))):
            if offset:
                part.unlink(missing_ok=True)
            raise urllib.error.URLError(f'HTTP {status}')
        flags = os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW | (os.O_APPEND if offset else os.O_TRUNC)
        with os.fdopen(os.open(part, flags, 0o666), 'wb') as out_f:
            read = getattr(response, 'read1', response.read)
            while not stopped.is_set() and (chunk := read(65536)):
                if timing['first_byte_s'] is None:
                    timing['first_byte_s'] = round(time.monotonic() - timing['started'], 3)
                timing['received_bytes'] += len(chunk)
                offset += len(chunk)
                if offset > size or offset > ARCHIVE_LIMIT:
                    return offset
                out_f.write(chunk)
                report(offset)
            if stopped.is_set():
                raise CancelledError()
            out_f.flush()
            os.fsync(out_f.fileno())
    return offset


def http_stream_to_file(url, dest_path, expected_size, expected_sha256, opener=None, timeout=120,
                        on_chunk=None, stopped=None, log_attempt=None):
    """Keep short downloads and publish only a complete, verified file."""
    opener = opener or urllib.request.build_opener(_base._NoRedirect)
    stopped = stopped if stopped is not None else Event()
    dest_path = Path(dest_path)
    dest_path.parent.mkdir(parents=True, mode=0o755, exist_ok=True)
    part = dest_path.with_name(dest_path.name + '.part')
    offset = _saved_download_size(part, expected_size, expected_sha256, allow_short=True)
    reported = offset

    def report(size):
        nonlocal reported
        if size > reported:
            if on_chunk is not None:
                on_chunk(size - reported)
            reported = size

    pause = RETRY_PAUSE
    for attempt in range(1, FETCH_TRIES + 1):
        if stopped.is_set():
            raise CancelledError()
        if offset == expected_size:
            os.replace(part, dest_path)
            return
        timing = {'attempt': attempt, 'offset': offset, 'received_bytes': 0, 'http_status': None,
                  'first_byte_s': None, 'started': time.monotonic(), 'outcome': 'error'}
        try:
            total = _stream_download(url, part, offset, expected_size, opener, timeout, report,
                                     stopped, timing)
        except urllib.error.HTTPError as error:
            timing['http_status'] = error.code
            error.close()
            if error.code == 404:
                raise
            if offset:
                part.unlink(missing_ok=True)
            elif not 500 <= error.code < 600:
                raise
            if attempt == FETCH_TRIES:
                error.msg = f'{error.msg}. {FETCH_KEPT}'
                raise
        except (urllib.error.URLError, ConnectionError, TimeoutError, ssl.SSLError,
                http.client.HTTPException) as error:
            if attempt == FETCH_TRIES:
                reason = str(getattr(error, 'reason', error)) or type(error).__name__
                raise urllib.error.URLError(f'{reason}. {FETCH_KEPT}') from error
        else:
            if total == expected_size and _download_matches(part, expected_sha256):
                os.replace(part, dest_path)
                timing['outcome'] = 'verified'
                return
            timing['outcome'] = ('short' if total < expected_size else
                                 'oversize' if total > expected_size else 'hash-mismatch')
            if total >= expected_size:
                part.unlink()
            if attempt == FETCH_TRIES:
                if total < expected_size:
                    raise IncompleteDownload(f'download of {dest_path.name} was cut short. {FETCH_KEPT}')
                problem = ('exceeds expected size' if total > expected_size or total > ARCHIVE_LIMIT
                           else 'failed SHA-256 or size check')
                fail(f'downloaded file {dest_path.name} {problem}. {FETCH_KEPT}')
        finally:
            if log_attempt is not None:
                if stopped.is_set() and timing['outcome'] != 'verified':
                    timing['outcome'] = 'cancelled'
                timing['elapsed_s'] = round(time.monotonic() - timing.pop('started'), 3)
                log_attempt(timing)
        if stopped.wait(pause):
            raise CancelledError()
        pause *= 2
        offset = _saved_download_size(part, expected_size, expected_sha256, allow_short=True)


def _make_fetch_dir(path, *, parents=False):
    try:
        path.mkdir(parents=parents, mode=0o755)
    except FileExistsError:
        info = path.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != TRUSTED_UID or info.st_mode & 0o022:
            fail(f'update download directory must be a root-owned directory: {path.name}')


def _fetch_file(item, partial, base_url, mirror, opener, progress, stopped):
    upstream = is_upstream(item)
    if upstream:
        url = mirror + item['url'].removeprefix(UPSTREAM_URL)
    else:
        url = item.get('url') or (base_url + item['path'])
    host = urllib.parse.urlsplit(url).hostname

    def log_attempt(timing):
        record = {'version': progress.version, 'path': item['path'], 'host': host,
                  'expected_bytes': item['size'], **timing}
        with suppress(OSError):
            syslog.syslog(syslog.LOG_INFO, 'wros-update-download ' + json.dumps(record))

    try:
        http_stream_to_file(
            url, partial / item['path'], item['size'], item['sha256'],
            opener=opener, timeout=120, on_chunk=progress.add, stopped=stopped, log_attempt=log_attempt)
    except urllib.error.HTTPError as error:
        if not upstream:
            raise
        package = Path(item['store_path'] or item['path']).name
        if error.code == 404:
            fail(f'cache.nixos.org no longer has {package}, which this update '
                 'needs. Nothing was staged. Install the full bundle from the '
                 'release on a stick.')
        kept = f' {FETCH_KEPT}' if error.msg.endswith(FETCH_KEPT) else ''
        fail(f"Couldn't download {package} from cache.nixos.org (HTTP "
             f'{error.code}). Nothing was staged; try again later.{kept}')
    except OSError as error:
        if not upstream:
            raise
        package = Path(item['store_path'] or item['path']).name
        fail(f"Couldn't reach cache.nixos.org for {package}. Nothing was staged. "
             f"{getattr(error, 'reason', error)}")


def _fetch_files(files, partial, base_url, mirror, opener, progress):
    if not files:
        return
    stopped = Event()
    dispatch = Lock()
    pending = iter(files)
    connections = [DownloadConnections(stopped) for _ in range(min(FETCH_WORKERS, len(files)))]

    def stop():
        stopped.set()
        for connection in connections:
            connection.interrupt()

    def worker(connection):
        try:
            while True:
                with dispatch:
                    item = None if stopped.is_set() else next(pending, None)
                if item is None:
                    return
                _fetch_file(item, partial, base_url, mirror, opener or connection, progress, stopped)
        except CancelledError:
            return
        except Exception:
            with dispatch:
                if not stopped.is_set():
                    stop()
                    raise
        finally:
            connection.close()

    with ThreadPoolExecutor(max_workers=len(connections)) as pool:
        workers = [pool.submit(worker, connection) for connection in connections]
        try:
            for worker_result in as_completed(workers):
                worker_result.result()
        finally:
            stop()


def open_fetch_lock(cache):
    """Held while downloads are fetched, cleared or staged from. None if something else has it.
    Anyone who can open the file could hold the lock, so nobody else can."""
    lock = os.open(cache / FETCH_LOCK_NAME, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        os.close(lock)
        return None
    return lock


def finished_downloads(cache):
    """Complete online downloads, as fetch_online names them. Never a link, and never anything
    else that happens to be in the folder. The caller holds the fetch lock."""
    for entry in sorted(cache.iterdir()):
        if re.fullmatch('[0-9a-f]{16}', entry.name):
            info = entry.lstat()
            if stat.S_ISDIR(info.st_mode) and info.st_uid == TRUSTED_UID and not info.st_mode & 0o022:
                yield entry


BUNDLE_WAIT = 10  # seconds; clearing downloads takes far less


@contextmanager
def bundle_in_use(bundle, cache=ONLINE_CACHE):
    """Staging reads its bundle for minutes. Nothing is fetched into the cache or cleared from it
    meanwhile. A bundle from anywhere else needs no lock."""
    cache = Path(cache)
    if Path(bundle).parent != cache or not cache.is_dir() or cache.is_symlink():
        yield
        return
    for attempt in range(BUNDLE_WAIT * 10):
        lock = open_fetch_lock(cache)
        if lock is not None:
            break
        time.sleep(0.1)
    else:
        fail('another WrOS update is being downloaded right now; try again when that has finished')
    try:
        yield
    finally:
        os.close(lock)


def clear_installed_downloads(*, cache=ONLINE_CACHE, version_file=DEFAULT_VERSION_FILE,
                              current_system=DEFAULT_CURRENT_SYSTEM):
    """The running version has proved itself: its own download, and any older one, is finished
    with. Going back uses the generation kept in the system profile, never these files. A newer
    download is an update still to be installed, so it stays."""
    cache = Path(cache)
    if not cache.is_dir() or cache.is_symlink():
        return
    try:
        installed = current_installed_version(version_file=version_file, current_system=current_system)
        if installed is not None:
            compare_versions(installed, 'eq', installed)  # one that makes no sense is newer than nothing
    except ValueError as error:
        print(f'Could not clear old update downloads: {error}', file=sys.stderr)
        return
    if installed is None:
        return
    _make_fetch_dir(cache)
    lock = open_fetch_lock(cache)
    if lock is None:
        return  # a download is running; the next update clears them
    try:
        remove_installed_downloads(cache, installed)
    finally:
        os.close(lock)


def newer_download(entry, version):
    """Is this finished download of a later version? One that can't be read never is."""
    try:
        manifest = json.loads(read_regular_bytes(entry / CLOSURE_MANIFEST_NAME, LIMIT))
        return compare_versions(manifest['version'], 'gt', version)
    except (OSError, ValueError, KeyError, TypeError):
        return False


def remove_download(entry):
    """Clearing up must not stop an update. What can't be removed is tried again next time."""
    try:
        shutil.rmtree(entry)
    except OSError as error:
        print(f'Could not remove an old update download: {error}', file=sys.stderr)


def going_back_by_itself(store):
    """Has the installed version failed to start, with the one before it waiting for a restart? Its
    probation is over then, but it has not proved itself."""
    try:
        staged = json.loads(read_regular_bytes(store.staged / 'manifest.json', 262144))
        return staged.get('automatic') is True and staged.get('rollback') is True
    except (OSError, ValueError, AttributeError):
        return False


def version_on_probation(store, running):
    """The version that hasn't proved itself, if any. The writer can have started the one before it."""
    if not os.path.lexists(store.probation_path) and not going_back_by_itself(store):
        return None
    try:
        return json.loads(read_regular_bytes(store.installed / 'manifest.json', 262144))['wros_version']
    except (OSError, ValueError, KeyError, TypeError):
        return running


def download_version(entry):
    try:
        return json.loads(read_regular_bytes(entry / CLOSURE_MANIFEST_NAME, LIMIT))['version']
    except (OSError, ValueError, KeyError, TypeError):
        return None


def remove_installed_downloads(cache, installed, keep=None, proving=None):
    """Remove the finished downloads that are no newer than this version, other than `keep` and the
    one of the version that is still `proving` itself."""
    for entry in finished_downloads(cache):
        if (entry != keep and not newer_download(entry, installed)
                and not (proving and download_version(entry) == proving)):
            remove_download(entry)


def make_room(cache, needed, version, target, proving=None):
    """An earlier download can still be installed without a network, so it stays until the new one
    is ready, unless there isn't room for both. Then it goes, or no update could ever arrive. One
    newer than what the channel offers goes last, the one of a version still `proving` itself never
    does, and nothing goes unless it makes enough room."""
    try:
        return require_free_space(cache, needed)
    except ValueError as error:
        short = error
    others = [entry for entry in finished_downloads(cache)
              if entry != target and not (proving and download_version(entry) == proving)]
    older = [entry for entry in others if not newer_download(entry, version)]
    for chosen in (older, others):
        chosen = [entry for entry in chosen if entry.exists()]  # the first round can have cleared some
        space = os.statvfs(cache)
        held = sum(item.lstat().st_blocks * 512 for entry in chosen for item in entry.rglob('*'))
        if space.f_bavail * space.f_frsize + held < needed + MIN_FREE_BYTES:
            continue
        for entry in chosen:
            remove_download(entry)
        try:
            return require_free_space(cache, needed)
        except ValueError as error:
            short = error
    raise short


def fetch_online(*, base_url=ONLINE_URL, cache=ONLINE_CACHE, now=None,
                 keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                 version_file=DEFAULT_VERSION_FILE, current_system=DEFAULT_CURRENT_SYSTEM,
                 store_dir=Path("/nix/store"), package_keyring=None, opener=None,
                 upstream_file=DEFAULT_UPSTREAM_FILE, firmware_sets_dir=FIRMWARE_SETS,
                 runner=None, state_dir=DEFAULT_STATE_DIR, **_unused):
    previous = os.umask(0o022)
    keyring = resolve_trust_anchor(keyring)
    signers = resolve_trust_anchor(signers)
    cache = Path(cache)
    lock = None
    try:
        # One fetch at a time: every attempt for a release shares one partial folder (#179).
        _make_fetch_dir(cache, parents=True)
        lock = open_fetch_lock(cache)
        if lock is None:
            fail('Another WrOS update is already being downloaded or installed.')
        UpdateProgress.clear(cache / FETCH_PROGRESS_NAME)  # a killed fetch may have left one
        inrelease, manifest_raw, closure = read_online_manifest(
            base_url, now, keyring, signers, package_keyring, opener)
        installed = current_installed_version(version_file=version_file, current_system=current_system)
        if installed is not None and not compare_versions(closure['version'], 'gt', installed):
            fail(f'WrOS is already up to date ({installed})')
        require_baseline(closure, store_dir)
        target = cache / hashlib.sha256(inrelease).hexdigest()[:16]
        partial = cache / ('.partial-' + target.name)
        for old in cache.glob('.partial-*'):
            if old != partial and stat.S_ISDIR(old.lstat().st_mode):
                remove_download(old)
        # Until the installed version has proved itself, its own download stays: after going back, it
        # can be tried again without a network.
        proving = version_on_probation(Store(state_dir), installed)
        if installed is not None and not proving:
            remove_installed_downloads(cache, installed)

        prefix = firmware_prefix(closure)
        directories = [partial, partial / 'cache', partial / 'cache/nar']
        if prefix:
            directories.extend(partial / (prefix + name) for name in ('', 'cache', 'cache/nar'))
        for directory in directories:
            _make_fetch_dir(directory)

        total = done = 0
        to_download = []
        files = list(closure['cache_files'])
        if closure['firmware']:
            names = running_firmware_packages(current_system, firmware_sets_dir, runner or _base.default_runner)
            wanted = {name.replace('_', '-') for name in names}
            for name, package in closure['firmware'].items():
                if name in wanted and not store_has_path(package['store_path'], store_dir):
                    files.extend(item | {'path': prefix + item['path']} for item in package['files'])
                    continue
                for item in package['files']:
                    path = partial / (prefix + item['path'])
                    path.unlink(missing_ok=True)
                    path.with_name(path.name + '.part').unlink(missing_ok=True)
        for item in files:
            path = partial / item['path']
            part = path.with_name(path.name + '.part')
            sp = item['store_path']
            if sp and sp != closure['toplevel'] and store_has_path(sp, store_dir=store_dir):
                path.unlink(missing_ok=True)
                part.unlink(missing_ok=True)
                continue
            size, sha256 = item['size'], item['sha256']
            total += size
            if _saved_download_size(path, size, sha256) == size:
                done += size
                part.unlink(missing_ok=True)
            else:
                done += _saved_download_size(part, size, sha256, allow_short=True)
                to_download.append(item)

        make_room(cache, total - done, closure['version'], target, proving)
        progress = UpdateProgress(cache / FETCH_PROGRESS_NAME, closure['version'], total)
        progress.done = done
        progress.write('download', force=True)
        atomic_write(partial / 'InRelease', inrelease, mode=0o644)
        atomic_write(partial / CLOSURE_MANIFEST_NAME, manifest_raw, mode=0o644)
        mirror = upstream_base(upstream_file)
        _fetch_files(to_download, partial, base_url, mirror, opener, progress)
        progress.write('download', force=True)
        progress.working('verify')
        verify_bundle(partial, keyring=keyring, signers=signers, now=now,
                      version_file=version_file, current_system=current_system,
                      store_dir=store_dir, package_keyring=package_keyring,
                      allow_skipped_present=True)
        if target.exists():
            shutil.rmtree(target)
        os.replace(partial, target)
        # Staging copies what it needs, so an update already waiting for its restart does not read
        # from here.
        remove_installed_downloads(cache, closure['version'], keep=target, proving=proving)
        return {'status': 'fetched', 'path': str(target), 'version': closure['version']}
    finally:
        if lock is not None:
            UpdateProgress.clear(cache / FETCH_PROGRESS_NAME)
            os.close(lock)  # closing drops the flock
        os.umask(previous)


def pending_device_firmware(cache, toplevel):
    # Work through trusted parents before looking at any cached state.
    parents = (Path('/var'), Path('/var/cache')) if cache == FIRMWARE_CACHE else ()
    for directory in (*parents, cache.parent, cache):
        if not os.path.lexists(directory):
            return set()
        require_private_entry(directory, 'dir')
    path = cache / 'pending.json'
    if not os.path.lexists(path):
        return set()
    require_private_entry(path, 'file')
    pending = json.loads(read_regular_bytes(path, LIMIT))
    return firmware_names(pending, 'packages') if pending['toplevel'] == toplevel else set()


def download_device_firmware(cache, inrelease, closure, packages, *, base_url, opener, run):
    info = next(item for item in closure['cache_files'] if item['path'] == 'cache/nix-cache-info')
    files = [info, *(item for package in packages for item in package['files'])]
    if any(item['url'] is not None for item in files):
        fail('device firmware cache files must be hosted on the WrOS update channel')
    partial = cache / ('.partial-' + hashlib.sha256(inrelease).hexdigest()[:16])
    for directory in (cache.parent, cache, partial, partial / 'cache', partial / 'cache/nar'):
        _make_fetch_dir(directory)
    for old in cache.glob('.partial-*'):
        if old != partial:
            require_private_entry(old, 'dir')
            shutil.rmtree(old)
    downloads = []
    needed_bytes = 0
    for item in files:
        path = partial / item['path']
        part = path.with_name(path.name + '.part')
        for cached in (path, part):
            if os.path.lexists(cached):
                require_private_entry(cached, 'file')
        size, sha256 = item['size'], item['sha256']
        if _saved_download_size(path, size, sha256) != size:
            needed_bytes += size - _saved_download_size(part, size, sha256, allow_short=True)
            downloads.append(item)
    require_free_space(cache, needed_bytes)
    for item in downloads:
        prefix = '' if item is info else firmware_prefix(closure)
        http_stream_to_file(base_url + prefix + item['path'], partial / item['path'], item['size'], item['sha256'],
                            opener=opener)
    for item in files:
        verify_cache_file(partial / item['path'], item)
    copy_verified_firmware(partial, {package['store_path'] for package in packages}, run)
    shutil.rmtree(partial)


def _resolve_stick_reader():
    configured = Path(STICK_READER)
    if configured.is_file():
        return str(configured)
    sibling = Path(__file__).resolve().parent / 'wros-stick-reader'
    if sibling.is_file():
        return str(sibling)
    return str(configured)


def find_firmware_stick_device(run, *, label=LIVE_MEDIA_LABEL):
    """Locate a removable USB block device carrying the WrOS live label without mounting it."""
    listing = run(['lsblk', '-rn', '-o', 'PATH,FSTYPE,LABEL,TYPE,RM,TRAN,PKNAME,NAME'])
    if listing.returncode != 0:
        fail('cannot list block devices')
    rows = []
    by_name = {}
    for line in listing.stdout.splitlines():
        fields = line.split(' ')
        if len(fields) != 8:
            continue
        path, fstype, device_label, kind, rm, tran, pkname, name = fields
        row = {
            'path': path, 'fstype': fstype, 'label': device_label, 'type': kind,
            'rm': rm, 'tran': tran, 'pkname': pkname, 'name': name,
        }
        rows.append(row)
        if name:
            by_name[name] = row

    supported = []
    unsupported = []
    for row in rows:
        path = row['path']
        fstype = row['fstype']
        kind = row['type']
        if (row['label'] != label or kind not in ('part', 'disk', 'rom')
                or _base.DEVICE_RE.fullmatch(path) is None or '..' in Path(path).parts):
            continue
        parent = row if kind != 'part' else by_name.get(row['pkname'])
        if parent is None:
            continue
        is_removable = row['rm'] == '1' or parent['rm'] == '1'
        is_usb = parent['tran'] == 'usb'
        if not (is_removable and is_usb):
            continue
        if fstype in MEDIA_FILESYSTEMS:
            supported.append((path, fstype))
        elif fstype:
            unsupported.append((path, fstype))

    if supported:
        return sorted(supported)[0]
    if unsupported:
        bad_fs = sorted(unsupported)[0][1]
        fail(f'unsupported filesystem on the WrOS USB stick: {bad_fs} '
             f'(supported: {", ".join(MEDIA_FILESYSTEMS)})')
    return None


def open_stick_device(path):
    """Open a removable block device read-only without following symlinks."""
    path_str = str(path)
    if _base.DEVICE_RE.fullmatch(path_str) is None or '..' in Path(path_str).parts:
        fail(f'invalid WrOS USB stick device path: {path_str}')
    try:
        fd = os.open(path_str, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
    except OSError as exc:
        fail(f'could not open the WrOS USB stick device {path_str}: {exc.strerror or exc}')
    try:
        info = os.fstat(fd)
        if not stat.S_ISBLK(info.st_mode):
            fail(f'WrOS USB stick path is not a block device: {path_str}')
    except BaseException:
        os.close(fd)
        raise
    return fd


def stick_reader_command(device_path, fstype, specs, *, max_squashfs_bytes=ARCHIVE_LIMIT):
    """Build the sandboxed systemd-run invocation for the unprivileged stick reader."""
    total_stream = sum(size + 8 for _, _, size in specs)
    fsize_limit = max(max_squashfs_bytes, total_stream)
    cmd = [
        SYSTEMD_RUN,
        '--pipe',
        '--wait',
        '--quiet',
        '--collect',
        '-p', 'DynamicUser=yes',
        '-p', 'CacheDirectory=wros-stick-reader',
        '-p', 'PrivateTmp=yes',
        '-p', 'PrivateNetwork=yes',
        '-p', 'PrivateDevices=yes',
    ]
    if _base.DEVICE_RE.fullmatch(str(device_path)) is not None:
        # mtools, bsdtar and debugfs reopen the stick through /proc/self/fd/0, which checks the
        # device node's permissions (root:disk 0660), so the reader joins `disk`. The closed
        # device policy limits that to opening this one stick, read-only.
        cmd.extend(['-p', 'DevicePolicy=closed', '-p', f'DeviceAllow={device_path} r',
                    '-p', 'SupplementaryGroups=disk'])
    cmd.extend([
        '-p', 'ProtectSystem=strict',
        '-p', 'ProtectHome=yes',
        '-p', 'ProtectKernelTunables=yes',
        '-p', 'ProtectKernelModules=yes',
        '-p', 'ProtectControlGroups=yes',
        '-p', 'NoNewPrivileges=yes',
        '-p', 'CapabilityBoundingSet=',
        '-p', 'AmbientCapabilities=',
        '-p', 'RestrictAddressFamilies=AF_UNIX',
        '-p', 'RestrictNamespaces=yes',
        '-p', 'RestrictSUIDSGID=yes',
        '-p', 'LockPersonality=yes',
        '-p', 'MemoryDenyWriteExecute=yes',
        '-p', 'MemoryMax=256M',
        '-p', 'TasksMax=16',
        '-p', f'RuntimeMaxSec={STICK_READER_TIMEOUT}',
        '-p', 'LimitCORE=0',
        '-p', f'LimitFSIZE={fsize_limit}',
        '--',
        _resolve_stick_reader(),
        '--fstype', fstype,
        '--max-squashfs-bytes', str(max_squashfs_bytes),
    ])
    for name, basename, size in specs:
        cmd.extend(['--spec', f'{name}={basename}:{size}'])
    return cmd


def _read_exact(stream, count):
    chunks = []
    remaining = count
    while remaining > 0:
        chunk = stream.read(remaining)
        if not chunk:
            return None
        chunks.append(chunk)
        remaining -= len(chunk)
    return b''.join(chunks)


def _append_verified_nar_export(export_stream, nar_bundle, entry):
    path_bytes = entry['store_path'].encode('ascii')
    pkg_base = Path(entry['store_path']).name
    size, digest = entry['nar_size'], entry['nar_sha256']
    mismatch = f'firmware on the WrOS USB stick failed SHA-256 or size check: {pkg_base}'
    header = _read_exact(nar_bundle, 8)
    if header is None or struct.unpack('<Q', header)[0] != size:
        fail(mismatch)
    # Nix's export format is an item marker, the NAR, then its NIXE header and store metadata.
    # The firmware packages are self-contained. There are no references, deriver or legacy
    # signature to import. The running system's table supplies the store path and NAR hash.
    export_stream.write(struct.pack('<Q', 1))
    hasher = hashlib.sha256()
    remaining = size
    while remaining > 0:
        chunk = nar_bundle.read(min(65536, remaining))
        if not chunk:
            fail(mismatch)
        hasher.update(chunk)
        export_stream.write(chunk)
        remaining -= len(chunk)
    if hasher.hexdigest() != digest:
        fail(mismatch)
    export_stream.write(struct.pack('<QQ', 0x4558494E, len(path_bytes)))  # NIXE and padded path
    export_stream.write(path_bytes + b'\0' * (-len(path_bytes) % 8))
    export_stream.write(struct.pack('<QQQ', 0, 0, 0))  # empty references, deriver, legacy sig


def import_stick_firmware(entries, *, media_root=DEFAULT_MEDIA_ROOT, sets_dir, run,
                          open_device=None):
    del media_root  # Mountless reader never touches or creates mount points under media_root.
    found = find_firmware_stick_device(run, label=LIVE_MEDIA_LABEL)
    if found is None:
        return {'status': 'media-needed', 'packages': sorted(entries)}
    device_path, fstype = found

    wanted = []
    specs = []
    for name, entry in sorted(entries.items()):
        path, size, digest = entry.get('store_path'), entry.get('nar_size'), entry.get('nar_sha256')
        if (not isinstance(path, str) or not STORE_PATH_RE.fullmatch(path)
                or type(size) is not int or not 0 < size <= ARCHIVE_LIMIT
                or not isinstance(digest, str) or not HEX64_RE.fullmatch(digest)):
            fail(f'invalid running system firmware table entry: {name}')
        pkg_base = Path(path).name
        wanted.append((name, pkg_base, entry))
        specs.append((name, pkg_base, size))

    sets_dir = Path(sets_dir)
    if sets_dir == FIRMWARE_SETS:
        for parent in reversed(sets_dir.parent.parents):
            require_private_entry(parent, 'dir')
    for directory in ((sets_dir.parent, sets_dir) if sets_dir == FIRMWARE_SETS else (sets_dir,)):
        try:
            directory.mkdir(mode=0o755)
        except FileExistsError:
            require_private_entry(directory, 'dir')
        else:
            directory.chmod(0o755)
    total_nar = sum(entry['nar_size'] for _, _, entry in wanted)
    require_free_space(sets_dir, 3 * total_nar + 4096 * len(wanted))

    # Root opens the removable block device read-only (O_NOFOLLOW) and passes only that fd
    # into the unprivileged sandboxed reader. Root never mounts or traverses the stick.
    # Looked up at call time, so a test can replace open_stick_device on the module.
    stick_fd = (open_device or open_stick_device)(device_path)
    with tempfile.TemporaryFile(dir=sets_dir, buffering=0) as nar_bundle:
        try:
            cmd = stick_reader_command(device_path, fstype, specs, max_squashfs_bytes=ARCHIVE_LIMIT)
            result = run(cmd, stdin=stick_fd, stdout=nar_bundle)
        finally:
            os.close(stick_fd)
        if result.returncode == STICK_READER_MISSING_EXIT:
            for line in (result.stderr or '').splitlines():
                if line.startswith('MISSING:'):
                    # Only names root asked for: the reader parses a hostile stick.
                    missing = [pkg for pkg in line[len('MISSING:'):].split(',') if pkg in entries]
                    if missing:
                        return {'status': 'not-on-stick', 'packages': sorted(missing)}
            return {'status': 'not-on-stick', 'packages': sorted(entries)}
        if result.returncode != 0:
            fail(f'could not read firmware from the WrOS USB stick: {_tail(result)}')

        require_free_space(sets_dir, 2 * total_nar + 4096 * len(wanted))
        nar_bundle.seek(0)
        # A bounded anonymous file holds the exact bytes verified, so import neither rereads the
        # removable medium nor leaves a staging file behind if this process is interrupted.
        with tempfile.TemporaryFile(dir=sets_dir, buffering=0) as export_stream:
            for _, _, entry in wanted:
                _append_verified_nar_export(export_stream, nar_bundle, entry)
            if nar_bundle.read(1):
                fail('firmware on the WrOS USB stick failed SHA-256 or size check: trailing data')
            export_stream.write(struct.pack('<Q', 0))  # end of export stream
            export_stream.seek(0)
            require_free_space(sets_dir, total_nar)
            imported = run(['nix-store', '--import'], stdin=export_stream)
            forget_valid_store_paths()
            if imported.returncode != 0:
                fail(f'could not import verified firmware from the WrOS USB stick: {_tail(imported)}')
    return None


def add_device_firmware(*, base_url=ONLINE_URL, cache=FIRMWARE_CACHE, now=None,
                        keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, package_keyring=None,
                        current_system=DEFAULT_CURRENT_SYSTEM, firmware_sets_dir=FIRMWARE_SETS,
                        state_dir=DEFAULT_STATE_DIR, store_dir=REAL_STORE_DIR, profile=DEFAULT_PROFILE,
                        opener=None, runner=None, media_root=DEFAULT_MEDIA_ROOT, trigger_path=DEFAULT_TRIGGER):
    run = runner or _base.default_runner
    cache = Path(cache)
    toplevel = current_toplevel(current_system)
    if toplevel is None or (store_dir == REAL_STORE_DIR and STORE_PATH_RE.fullmatch(toplevel) is None):
        fail('could not find the running WrOS system')
    result = run([str(FIRMWARE_TOOL), 'detect', '--system', str(current_system)])
    if result.returncode != 0:
        fail(f'could not detect firmware for this laptop: {_tail(result)}')
    detected = firmware_names(json.loads(result.stdout), 'packages')
    table_path = Path(toplevel) / 'wros-firmware.json'
    require_private_entry(table_path, 'file')
    table = json.loads(read_regular_bytes(table_path, LIMIT))['packages']

    def pending_work():
        installed = generation_firmware_packages(toplevel, firmware_sets_dir)
        pending = pending_device_firmware(cache, toplevel)
        paths = {name: table[name]['store_path'] for name in detected | installed | pending}
        absent = {name for name, path in paths.items() if not store_has_path(path, store_dir)}
        needed = ((detected | pending) - installed) | absent
        return needed, pending, paths, absent

    nothing = {'status': 'nothing-needed', 'packages': []}
    needed, pending, _, _ = pending_work()
    if not (needed or pending):
        return nothing
    # Serialize mutations with staging, apply and generation pruning.
    with Store(state_dir).exclusive():
        if toplevel != current_toplevel(current_system):
            fail('The running WrOS system changed. Try again.')
        needed, pending, paths, absent = pending_work()
        if not (needed or pending):
            return nothing
        if os.path.lexists(trigger_path):
            fail('Finish or cancel the staged update before adding device firmware.')
        download = []
        offline = False
        if absent:
            try:
                inrelease, _, closure = read_online_manifest(
                    base_url, now, resolve_trust_anchor(keyring), resolve_trust_anchor(signers),
                    package_keyring, opener)
            except FIRMWARE_CONNECTION_ERRORS:
                offline = True
            else:
                channel = {name: closure['firmware'].get(name.replace('_', '-')) for name in absent}
                different = sorted(name for name, package in channel.items()
                                   if package is not None and package['store_path'] != paths[name])
                if different:
                    return {'status': 'update-first', 'packages': different}
                # Seed firmware may be listed with no extra files because it ships in the system.
                unavailable = sorted(name for name, package in channel.items()
                                     if package is None or not package['files'])
                if unavailable:
                    return {'status': 'not-in-channel', 'packages': unavailable}
                download = [channel[name] for name in sorted(absent)]

        # GRUB makes the system passed to `boot` its default entry.
        if toplevel != current_toplevel(profile):
            fail('Restart into the default WrOS version, then try again.')
        if download:
            try:
                download_device_firmware(cache, inrelease, closure, download,
                                         base_url=base_url, opener=opener, run=run)
            except (*FIRMWARE_CONNECTION_ERRORS, IncompleteDownload):
                offline = True
        if offline and absent:
            outcome = import_stick_firmware({name: table[name] for name in absent},
                                            media_root=media_root, sets_dir=firmware_sets_dir, run=run)
            if outcome is not None:
                return outcome

        names = sorted(needed | pending)
        for directory in (cache.parent, cache):
            _make_fetch_dir(directory)
        marker = cache / 'pending.json'
        # Keep enough state to retry if the set is published but GRUB fails (e.g. a full ESP).
        json_write(marker, {'toplevel': toplevel, 'packages': names})
        result = run([str(FIRMWARE_TOOL), 'ensure', str(current_system), '--add', *names])
        if result.returncode != 0:
            fail(f'could not add firmware to the running system: {_tail(result)}')
        added = firmware_names(json.loads(result.stdout), 'packages')
        if missing := set(names) - added:
            fail(f'could not add firmware to the running system: {", ".join(sorted(missing))}')
        result = run([str(Path(current_system) / 'bin/switch-to-configuration'), 'boot'])
        if result.returncode != 0:
            fail(f'could not refresh boot firmware: {_tail(result)}')
        marker.unlink()
        fsync_dir(cache)
        return {'status': 'added', 'packages': names}


def launcher_main(verb, argv, pkexec_uid, *, euid=None, runner=None, **paths):
    if verb not in LAUNCHER_VERBS:
        fail(UNAVAILABLE)
    if (os.geteuid() if euid is None else euid) != 0:
        fail('this update helper must run as root through polkit')
    if pkexec_uid is None or PKEXEC_UID_RE.fullmatch(pkexec_uid) is None:
        fail('this update helper must be started through polkit')
    os.umask(0o077)
    argv = list(argv)
    if verb == 'stage':
        if len(argv) != 2:
            fail('usage: wros-update-stage <bundle-directory> <review-id>')
        _base.check_bundle_path(argv[0], paths.pop('allowed_prefixes', ALLOWED_MEDIA_PREFIXES))
        if HEX64_RE.fullmatch(argv[1]) is None:
            fail('invalid review id')
        return stage_update(argv[0], argv[1], allowed_prefixes=None, runner=runner, **paths)
    if verb == 'cancel':
        if argv:
            fail('usage: wros-update-cancel')
        return cancel_staged(**paths)
    if verb == 'repair':
        if argv:
            fail('usage: wros-update-repair')
        return repair_updates(runner=runner, **paths)
    if verb == 'apply':
        if argv:
            fail('usage: wros-update-apply')
        return apply_staged_now(runner=runner, **paths)
    if verb == 'rollback':
        if argv:
            fail('usage: wros-update-rollback')
        return stage_rollback(**paths)
    if verb == 'healthy':
        if argv not in (['started'], ['ready']):
            fail('usage: wros-update-healthy started|ready')
        return report_health(argv[0], runner=runner, **{
            k: v for k, v in paths.items()
            if k in ('state_dir', 'trigger_path', 'profile', 'gcroots_dir', 'current_system', 'version_file',
                     'download_cache')
        })
    if verb == 'fetch':
        if argv:
            fail('usage: wros-update-fetch')
        return fetch_online(runner=runner, **paths)
    if verb == 'firmware':
        if argv:
            fail('usage: wros-update-firmware')
        return add_device_firmware(runner=runner, **paths)
    if argv != ['mount']:
        fail('usage: wros-update-media mount')
    return find_update_media(runner=runner, **{k: v for k, v in paths.items() if k in ('media_root', 'mountinfo_text')})


def main(argv=None, environ=None):
    argv = sys.argv[1:] if argv is None else argv
    environ = os.environ if environ is None else environ
    if argv == ['recovery-status']:
        result = inspect_recovery()
    elif argv == ['check-online']:
        result = check_online()
    elif len(argv) == 2 and argv[0] == 'review':
        result = review_bundle(argv[1])
    elif len(argv) == 2 and argv[0] == 'verify-bundle':
        verified = verify_bundle(Path(argv[1]))
        result = {
            'status': 'verified',
            'message': (
                f"Signature, signer pin and closure contents verified for {verified['package_count']} store path(s). "
                'Use Review to see what would change before staging.'
            ),
        }
    elif argv == ['run-offline-boot']:
        reserved_role(environ, 'WROS_SYSTEMD_OFFLINE_UPDATE')
        ours = owned_trigger(DEFAULT_TRIGGER, DEFAULT_STATE_DIR / 'staged')
        try:
            result = execute_offline_boot_transaction()
        except ValueError as exc:
            if ours:
                # Say why first: continuing the boot isolates graphical.target, which stops this
                # unit, so the caller's error report would never be written.
                print(f'wros-update: offline update failed: {exc}', file=sys.stderr, flush=True)
                continue_boot_after_failure()
            raise
        if ours and result.get('status') == 'completed':
            subprocess.run([SYSTEMCTL, '--no-block', 'reboot'],
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, timeout=15, check=True, env=safe_env())
    elif argv == ['reconcile']:
        reserved_role(environ, 'WROS_SYSTEMD_RECONCILE')
        result = reconcile()
        if result.get('status') == 'going-back':
            subprocess.run([SYSTEMCTL, '--no-block', 'reboot'],
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, timeout=15, check=False, env=safe_env())
    elif argv == ['rescue-repair']:
        if os.geteuid() != 0 or 'PKEXEC_UID' in environ or environ.get('WROS_RESCUE') != '1':
            fail(UNAVAILABLE)
        result = repair_updates()
    else:
        fail(UNAVAILABLE)
    print(json.dumps(result, sort_keys=True))
    return 1 if argv == ['rescue-repair'] and result.get('status') == 'failed' else 0
