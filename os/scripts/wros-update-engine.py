"""WrOS update engine: authenticated offline bundles, crash-consistent staging, apply and repair.

The Debian engine: no laptop runs it. The parts it shares with the NixOS engine are in
nixos/scripts/wros_update_common.py.

Imported (never executed directly) by the thin entry points in /usr/libexec:
wros-update (unprivileged verbs), wros-update-stage / -cancel / -repair / -media
(pkexec launchers) and the two systemd roles.  Trust comes only from the WrOS
archive keyring plus a pinned primary-key fingerprint list; the Debian archive
keyring is never consulted.  APT stays the solver and transaction engine; this
module authenticates what APT is allowed to install and keeps an append-only
journal so a crash at any point leaves a state that reconcile/repair can name.

Test seams are explicit keyword arguments (paths, runner, clock); the launchers
and verbs never expose them.
"""
from contextlib import ExitStack, contextmanager
from datetime import timedelta
import fcntl
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile


def _load_common():
    """The trust, journal and probation code lives beside the NixOS engine, which owns it."""
    path = Path(__file__).resolve().parents[2] / 'nixos/scripts/wros_update_common.py'
    loader = importlib.machinery.SourceFileLoader('wros_update_common', str(path))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(module)
    return module


_common = _load_common()

LIMIT = _common.LIMIT
DEFAULT_KEYRING = _common.DEFAULT_KEYRING
DEFAULT_SIGNERS = _common.DEFAULT_SIGNERS
PACKAGE_KEYRING = _common.PACKAGE_KEYRING
RETAINED_KEYRING = _common.RETAINED_KEYRING
DEFAULT_STATE_DIR = _common.DEFAULT_STATE_DIR
DEFAULT_TRIGGER = _common.DEFAULT_TRIGGER
DEFAULT_DPKG_DIR = _common.DEFAULT_DPKG_DIR
ONLINE_URL = _common.ONLINE_URL
ONLINE_CACHE = _common.ONLINE_CACHE
ALLOWED_MEDIA_PREFIXES = _common.ALLOWED_MEDIA_PREFIXES
PINNED_SUITES = _common.PINNED_SUITES
MAX_PACKAGES = _common.MAX_PACKAGES
UNAVAILABLE = _common.UNAVAILABLE
VERSION_RE = _common.VERSION_RE
HEX64_RE = _common.HEX64_RE
HEX32_RE = _common.HEX32_RE
PKEXEC_UID_RE = _common.PKEXEC_UID_RE
fail = _common.fail
StateBusy = _common.StateBusy
clock = _common.clock
clean_text = _common.clean_text
safe_env = _common.safe_env
fsync_dir = _common.fsync_dir
atomic_write = _common.atomic_write
json_write = _common.json_write
read_regular_bytes = _common.read_regular_bytes
sha256_file = _common.sha256_file
require_private_entry = _common.require_private_entry
BundleDir = _common.BundleDir
compare_dpkg_versions = _common.compare_dpkg_versions
parse_dependency_field = _common.parse_dependency_field
load_pinned_signers = _common.load_pinned_signers
supplemental_keyring = _common.supplemental_keyring
verify_signed_metadata = _common.verify_signed_metadata
parse_release = _common.parse_release
load_installed_dpkg_database = _common.load_installed_dpkg_database
check_bundle_path = _common.check_bundle_path
review_id_of = _common.review_id_of
default_runner = _common.default_runner
owned_trigger = _common.owned_trigger
parse_iso = _common.parse_iso
read_boot_id = _common.read_boot_id
unresolved_failure = _common.unresolved_failure
Store = _common.Store
read_public_status = _common.read_public_status
clear_partials = _common.clear_partials
remove_staged = _common.remove_staged
keep_installed = _common.keep_installed
keep_gone_back = _common.keep_gone_back
start_probation = _common.start_probation
end_probation = _common.end_probation
read_probation = _common.read_probation
report_health = _common.report_health
finish_keeping = _common.finish_keeping
unlink_trigger = _common.unlink_trigger
package_labels = _common.package_labels
cancel_staged = _common.cancel_staged
parse_mountinfo = _common.parse_mountinfo
find_update_media = _common.find_update_media
http_get = _common.http_get
CLOCK_FAILURES = _common.CLOCK_FAILURES
CLOCK_FLOOR = _common.CLOCK_FLOOR
tls_clock_failure = _common.tls_clock_failure
server_agrees = _common.server_agrees
reserved_role = _common.reserved_role

ACCEPTED_ARCHITECTURES = ('amd64', 'all')
MAX_STAGED_AGE = timedelta(days=30)
BOOT_CLOCK_SKEW = timedelta(hours=1)
MANIFEST_VERSION = 2

PACKAGE_NAME_RE = re.compile(r'^[a-z0-9][a-z0-9+.-]{0,127}$')
ARCH_RE = re.compile(r'^[a-z0-9-]{2,32}$')
SAFE_REL_RE = re.compile(r'^[A-Za-z0-9._+~-]+(?:/[A-Za-z0-9._+~-]+)*\.deb$')
REL_TO_DPKG = {'<<': 'lt', '<=': 'le', '=': 'eq', '>=': 'ge', '>>': 'gt'}


# ---------------------------------------------------------------- file helpers

def host_architecture():
    process = subprocess.Popen(['/usr/bin/dpkg', '--print-architecture'], stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=safe_env())
    output, _ = process.communicate(timeout=10)
    arch = output.decode('ascii', 'replace').strip()
    if process.returncode != 0 or ARCH_RE.fullmatch(arch) is None:
        fail('cannot determine the host dpkg architecture')
    return arch


# ------------------------------------------------------------ signed metadata

def retain_rollback_keyring(store, signers, installed_version):
    if installed_version is None:
        return
    path = store.dir / RETAINED_KEYRING
    pins = load_pinned_signers(signers)
    retained = supplemental_keyring(path, pins, retained=True)
    if retained and compare_dpkg_versions(retained[0], 'gt', installed_version):
        return  # already going back from a newer release
    data = supplemental_keyring(PACKAGE_KEYRING, pins)
    if data is not None:
        atomic_write(path, installed_version.encode('ascii') + b'\n' + data, mode=0o644)


def parse_packages_index(packages_text):
    if '\0' in packages_text or '\r' in packages_text:
        fail('invalid Packages index encoding')
    packages = []
    seen_names = set()
    seen_files = set()
    for raw_stanza in packages_text.strip().split('\n\n'):
        if not raw_stanza.strip():
            continue
        fields = {}
        for line in raw_stanza.splitlines():
            if line.startswith((' ', '\t')) or ':' not in line:
                continue
            key, _, value = line.partition(':')
            fields[key.strip()] = value.strip()
        name = fields.get('Package', '')
        version = fields.get('Version', '')
        arch = fields.get('Architecture', '')
        filename = fields.get('Filename', '')
        size_str = fields.get('Size', '')
        sha256 = fields.get('SHA256', '')
        if PACKAGE_NAME_RE.fullmatch(name) is None:
            fail(f'invalid Debian package name in Packages: {name!r}')
        if VERSION_RE.fullmatch(version) is None:
            fail(f'invalid Debian package version in Packages: {version!r}')
        if ARCH_RE.fullmatch(arch) is None:
            fail(f'invalid Debian package architecture in Packages: {arch!r}')
        if SAFE_REL_RE.fullmatch(filename) is None or '..' in Path(filename).parts:
            fail(f'unsafe Debian archive path in Packages: {filename!r}')
        if not size_str.isdigit() or int(size_str) <= 0:
            fail(f'invalid Debian archive size in Packages: {size_str!r}')
        if HEX64_RE.fullmatch(sha256) is None:
            fail(f'invalid Debian archive SHA256 in Packages: {sha256!r}')
        if name in seen_names or filename in seen_files:
            fail(f'duplicate package or archive in Packages: {name}')
        seen_names.add(name)
        seen_files.add(filename)
        depends = (
            parse_dependency_field(fields.get('Pre-Depends', ''))
            + parse_dependency_field(fields.get('Depends', ''))
        )
        conflicts = (
            parse_dependency_field(fields.get('Breaks', ''))
            + parse_dependency_field(fields.get('Conflicts', ''))
        )
        provides = []
        for clause in parse_dependency_field(fields.get('Provides', '')):
            for prov_name, prov_rel, prov_ver in clause:
                if prov_rel and prov_rel != '=':
                    fail(f'invalid versioned Provides in Packages: {prov_name}')
                provides.append((prov_name, prov_ver))
        packages.append({
            'name': name,
            'version': version,
            'architecture': arch,
            'filename': filename,
            'size': int(size_str),
            'sha256': sha256,
            'depends': depends,
            'conflicts': conflicts,
            'provides': provides,
        })
    if not packages:
        fail('signed Packages index contains no installable packages')
    if len(packages) > MAX_PACKAGES:
        fail('update bundle exceeds 256 package limit')
    return packages


def check_architectures(packages, host_arch=None):
    accepted = {'all', host_arch or host_architecture()}
    for pkg in packages:
        if pkg['architecture'] not in accepted:
            fail(f'package architecture {pkg["architecture"]} is not accepted on this host: {pkg["name"]}')


# ---------------------------------------------------------------- dpkg policy

# Packages WrOS itself builds (grimoire is the writing app's own package name outside WrOS).
# Every other bundled package is a Debian dependency.
WROS_PACKAGES = frozenset({'wros', 'grimoire'})


def keeps_newer(pkg, installed):
    """A bundled Debian dependency older than the installed one: the installed, newer version stays.

    Debian's security and point updates move these packages on after a bundle is built (#117).
    WrOS's own packages are never kept back; an older one is a downgrade."""
    have = installed.get(pkg['name'])
    return (pkg['name'] not in WROS_PACKAGES and have is not None
            and compare_dpkg_versions(pkg['version'], 'lt', have['version']))


def to_install(packages, actions):
    """The bundled packages APT installs: all but those kept at a newer installed version."""
    return [p for p in packages if actions.get(p['name']) != 'keep']


def evaluate_bundle_against_installed(packages, installed, allow_downgrade=False):
    """Enforce anti-downgrade, held-package protection, and dependency/conflict checks.

    A Debian dependency already installed at a newer version is kept ('keep') and never handed to
    APT. allow_downgrade is only for going back to the retained previous version, and then only
    WrOS's own packages go back: Debian dependencies stay at their installed versions."""
    merged_versions = {name: [info['version']] for name, info in installed.items()}
    for info in installed.values():
        for prov_name, prov_ver in info['provides']:
            merged_versions.setdefault(prov_name, []).append(prov_ver)

    actions = {}
    for pkg in packages:
        name = pkg['name']
        ver = pkg['version']
        if keeps_newer(pkg, installed):
            actions[name] = 'keep'
            continue
        if name in installed:
            inst_ver = installed[name]['version']
            if installed[name]['held'] and not compare_dpkg_versions(ver, 'eq', inst_ver):
                fail(f'refusing to modify held package in update bundle: {name}')
            if compare_dpkg_versions(ver, 'lt', inst_ver):
                if not allow_downgrade:
                    fail(f'refusing package downgrade in update bundle: {name} {ver} < installed {inst_ver}')
                actions[name] = 'downgrade'
            else:
                actions[name] = 'reinstall' if compare_dpkg_versions(ver, 'eq', inst_ver) else 'upgrade'
        else:
            actions[name] = 'install'
        merged_versions[name] = [ver]
        for prov_name, prov_ver in pkg.get('provides', ()):
            merged_versions.setdefault(prov_name, []).append(prov_ver)

    def matches_constraint(candidate_name, rel, target_ver):
        versions = merged_versions.get(candidate_name, [])
        if not versions:
            return False
        if rel is None:
            return True
        dpkg_op = REL_TO_DPKG[rel]
        return any(
            v is not None and compare_dpkg_versions(v, dpkg_op, target_ver)
            for v in versions
        )

    for pkg in to_install(packages, actions):
        for clause in pkg.get('depends', ()):
            if not any(matches_constraint(dep_name, rel, ver) for dep_name, rel, ver in clause):
                formatted = ' | '.join(
                    f'{d} ({r} {v})' if r else d for d, r, v in clause
                )
                fail(f'unsatisfied dependency for {pkg["name"]} {pkg["version"]}: {formatted}')
        for clause in pkg.get('conflicts', ()):
            for conf_name, rel, ver in clause:
                if conf_name != pkg['name'] and matches_constraint(conf_name, rel, ver):
                    formatted = f'{conf_name} ({rel} {ver})' if rel else conf_name
                    fail(f'package conflict for {pkg["name"]} {pkg["version"]}: {formatted}')
    return actions


# --------------------------------------------------------------- bundle verify

def read_signed_metadata(bundle):
    if bundle.exists('InRelease'):
        return {'InRelease': bundle.read('InRelease', 1024 * 1024)}
    if bundle.exists('Release') and bundle.exists('Release.gpg'):
        return {'Release': bundle.read('Release', 1024 * 1024),
                'Release.gpg': bundle.read('Release.gpg', 65536)}
    fail('update bundle requires signed InRelease or Release + Release.gpg')


def select_packages_entry(release_entries):
    for candidate in ('Packages', 'main/binary-amd64/Packages'):
        if candidate in release_entries:
            return candidate
    fail('signed Release metadata does not authenticate a Packages index in this bundle')


def verify_open_bundle(bundle, *, keyring, signers, dpkg_dir, now, host_arch, last_applied, suites,
                       package_keyring=None):
    meta = read_signed_metadata(bundle)
    fingerprint, release_text = verify_signed_metadata(meta, keyring=keyring, signers=signers,
                                                       package_keyring=package_keyring)
    release = parse_release(release_text, now=now, suites=suites)
    if last_applied is not None and release.get('date') <= last_applied:
        fail('update bundle is not newer than the last applied update (replay refused)')
    packages_rel = select_packages_entry(release['entries'])
    if not bundle.exists(packages_rel):
        fail('signed Release metadata does not authenticate a Packages index in this bundle')
    expected_pkg_sha, expected_pkg_size = release['entries'][packages_rel]
    packages_raw = bundle.read(packages_rel, LIMIT)
    if hashlib.sha256(packages_raw).hexdigest() != expected_pkg_sha or len(packages_raw) != expected_pkg_size:
        fail('Packages index SHA-256 or byte size does not match signed Release metadata')
    packages = parse_packages_index(packages_raw.decode('utf-8', errors='strict'))
    check_architectures(packages, host_arch)
    expected_files = set()
    for pkg in packages:
        actual_sha, actual_size = bundle.hash(pkg['filename'])
        if actual_sha != pkg['sha256'] or actual_size != pkg['size']:
            fail(f'archive {pkg["filename"]} failed SHA-256 or size check against signed Packages')
        expected_files.add(pkg['filename'])
    for extra in bundle.list_archives():
        if extra not in expected_files:
            fail(f'unindexed .deb archive refused in update bundle: {Path(extra).name}')
    actions = {}
    installed = {}
    if dpkg_dir is not None:
        installed = load_installed_dpkg_database(dpkg_dir=dpkg_dir)
        actions = evaluate_bundle_against_installed(packages, installed)
    return {
        'meta': meta,
        'fingerprint': fingerprint,
        'release': release,
        'packages_rel': packages_rel,
        'packages_raw': packages_raw,
        'packages': packages,
        'actions': actions,
        'installed': installed,
        'review_id': review_id_of(meta, packages_raw),
    }


def public_view(raw):
    cleaned_packages = [
        {
            'name': p['name'],
            'version': p['version'],
            'architecture': p['architecture'],
            'filename': p['filename'],
            'size': p['size'],
            'sha256': p['sha256'],
        }
        | ({'action': raw['actions'][p['name']]} if p['name'] in raw['actions'] else {})
        for p in raw['packages']
    ]
    return {
        'verified': True,
        'signer_fingerprint': raw['fingerprint'],
        'suite': raw['release']['suite'],
        'date': raw['release']['date'].isoformat(),
        'valid_until': raw['release']['valid_until'].isoformat(),
        'review_id': raw['review_id'],
        'package_count': len(cleaned_packages),
        'packages': cleaned_packages,
    }


def verify_bundle(bundle_dir, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, dpkg_dir=None, now=None,
                  host_arch=None, last_applied=None, strict_path=False, suites=PINNED_SUITES, package_keyring=None):
    with BundleDir(bundle_dir, strict=strict_path) as bundle:
        raw = verify_open_bundle(bundle, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir, now=now,
                                 host_arch=host_arch, last_applied=last_applied, suites=suites,
                                 package_keyring=package_keyring)
    return public_view(raw)


# ----------------------------------------------------------------- dpkg locks

def posix_dpkg_lock_active(lock_path):
    """Query POSIX record lock state (F_GETLK) used by dpkg/apt without mutating it."""
    lock_path = Path(lock_path)
    if not lock_path.is_file() or lock_path.is_symlink():
        return False, None
    fd = os.open(lock_path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
    try:
        query_flock = struct.pack('hhqqI', fcntl.F_WRLCK, os.SEEK_SET, 0, 0, 0)
        reply = fcntl.fcntl(fd, fcntl.F_GETLK, query_flock)
        l_type, _, _, _, l_pid = struct.unpack('hhqqI', reply)
        if l_type != fcntl.F_UNLCK:
            return True, int(l_pid)
        return False, None
    finally:
        os.close(fd)


@contextmanager
def acquire_posix_dpkg_locks(dpkg_dir=DEFAULT_DPKG_DIR):
    """Acquire exclusive POSIX F_SETLK write locks on lock-frontend and lock in order.

    Callers must leave this context before launching apt or dpkg: those take the
    same record locks themselves and a lock held here would make them fail.
    """
    dpkg_dir = Path(dpkg_dir)
    dpkg_dir.mkdir(parents=True, exist_ok=True)
    fds = []
    try:
        for lock_name in ('lock-frontend', 'lock'):
            lock_path = dpkg_dir / lock_name
            if lock_path.is_symlink():
                fail(f'unsafe symlinked dpkg lock file: {lock_name}')
            fd = os.open(lock_path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC, 0o640)
            fds.append(fd)
            lock_struct = struct.pack('hhqqI', fcntl.F_WRLCK, os.SEEK_SET, 0, 0, 0)
            try:
                fcntl.fcntl(fd, fcntl.F_SETLK, lock_struct)
            except OSError:
                fail(f'dpkg POSIX lock {lock_name} is held by another package manager process')
        yield
    finally:
        unlock_struct = struct.pack('hhqqI', fcntl.F_UNLCK, os.SEEK_SET, 0, 0, 0)
        for fd in reversed(fds):
            try:
                fcntl.fcntl(fd, fcntl.F_SETLK, unlock_struct)
            except OSError:
                pass
            os.close(fd)


def ensure_dpkg_unlocked(dpkg_dir):
    for lock_name in ('lock-frontend', 'lock'):
        locked, holder = posix_dpkg_lock_active(Path(dpkg_dir) / lock_name)
        if locked:
            fail(f'dpkg POSIX lock {lock_name} is held by PID {holder}')


# ----------------------------------------------------------------- APT solver

def apt_command(deb_paths, dpkg_dir, work_dir, simulate=False, allow_downgrades=False):
    """APT's own solver and transaction engine, offline: no sources, no downloads, no removals.

    Offline comes from an empty source list: the only archives APT can fetch are the staged
    .deb files named by absolute path, which it copies from disk. --no-download is not used
    because APT 3.0 then refuses such paths outright ("Pathname to install is not absolute"),
    which failed every real apply while the simulation still passed.

    Scratch (list state, archive dir with its lock/partial) lives in work_dir, outside the
    staged tree, so applying never mutates authenticated staged bytes.
    """
    work_dir = Path(work_dir)
    empty_lists = work_dir / 'empty-lists'
    archives = work_dir / 'archives'
    work_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    empty_lists.mkdir(mode=0o700, exist_ok=True)
    archives.mkdir(mode=0o700, exist_ok=True)
    return ['/usr/bin/apt-get', *(['--simulate'] if simulate else []),
            *(['--allow-downgrades'] if allow_downgrades else []),
            '--no-remove', '--yes',
            '-o', 'Dir::Etc::sourcelist=/dev/null', '-o', 'Dir::Etc::sourceparts=-',
            '-o', 'Dir::State::lists=' + str(empty_lists),
            '-o', 'Dir::State::status=' + str(Path(dpkg_dir) / 'status'),
            '-o', 'Dir::Cache::archives=' + str(archives),
            '-o', 'Dpkg::Options::=--force-confdef', '-o', 'Dpkg::Options::=--force-confold',
            'install', *map(str, deb_paths)]


def plan_with_apt(deb_paths, packages, dpkg_dir, work_dir, require_complete=True, allow_downgrades=False):
    """Use maintained APT's real solver; no host sources, downloads or removals."""
    result = subprocess.run(apt_command(deb_paths, dpkg_dir, work_dir, simulate=True,
                                        allow_downgrades=allow_downgrades),
                            stdin=subprocess.DEVNULL, capture_output=True, text=True,
                            timeout=60, env=safe_env())
    if result.returncode != 0 or len(result.stdout) > 2 * 1024 * 1024:
        fail('APT could not resolve this exact offline bundle; no update applied')
    expected = {pkg['name']: pkg['version'] for pkg in packages}
    proposed = {}
    for line in result.stdout.splitlines():
        if line.startswith('Remv '):
            fail('APT proposes package removals; update refused')
        if line.startswith('Inst '):
            match = re.match(r'Inst ([a-z0-9+.:~-]+)(?: \[[^\]]+\])? \((\S+)', line)
            if match is None:
                fail('unrecognized APT plan; update refused')
            name, version = match.groups()
            name = name.split(':', 1)[0]
            if expected.get(name) != version:
                fail('APT proposes packages outside the authenticated bundle')
            proposed[name] = version
    if require_complete:
        installed = load_installed_dpkg_database(dpkg_dir)
        require_present = [name for name, version in expected.items()
                           if installed.get(name, {}).get('version') != version]
        if any(name not in proposed for name in require_present):
            fail('APT did not propose the complete authenticated bundle')
    return proposed


# --------------------------------------------------------- stage / cancel

PROBATION_FAILED_LOGINS = 2


def check_probation(store, *, keyring, signers, dpkg_dir, trigger_path, when, host_arch):
    """At every boot: a login during an earlier boot that never got ready counts as a failed start.

    After two, go back to the previous version automatically (the caller reboots into it). Boots
    that end at the login screen never count, so powering off there cannot undo a good update.
    """
    probation = read_probation(store)
    if probation is None:
        return None
    started = probation.get('started_boot')
    if started is not None and started != read_boot_id():
        probation = probation | {'failed_logins': probation['failed_logins'] + 1, 'started_boot': None}
    if probation['failed_logins'] < PROBATION_FAILED_LOGINS:
        json_write(store.probation_path, probation)
        return None
    end_probation(store)
    if not store.previous.is_dir():
        return None
    try:
        return stage_rollback_locked(store, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                     trigger_path=trigger_path, when=when, host_arch=host_arch, automatic=True)
    except ValueError:
        return None


# -------------------------------------------------------- app-only updates

DPKG_DEB = '/usr/bin/dpkg-deb'
# Files an update may add, change or remove and still install while WrOS runs: the
# writing app, the unprivileged helpers it runs itself, its docs and the version file.
LIVE_APPLY_FILES = ('usr/bin/grimoire', 'usr/libexec/wros-backup', 'usr/libexec/wros-sync',
                    'etc/wros/release')
LIVE_APPLY_PREFIXES = ('usr/share/doc/',)
# Control fields that must not change: relationships and the package's shape.
LIVE_APPLY_FIELDS = ('Architecture', 'Pre-Depends', 'Depends', 'Recommends', 'Breaks', 'Conflicts',
                     'Provides', 'Replaces', 'Essential', 'Multi-Arch')
CONTROL_MEMBERS = {'control', 'md5sums', 'conffiles'}


def control_fields_from(text):
    fields, key = {}, None
    for line in text.splitlines():
        if line.startswith((' ', '\t')) and key:
            fields[key] += '\n' + line
        elif ':' in line:
            key, _, value = line.partition(':')
            key = key.strip()
            fields[key] = value.strip()
    return fields


def installed_fields(dpkg_dir, name):
    status_file = Path(dpkg_dir) / 'status'
    text = read_regular_bytes(status_file, LIMIT).decode('utf-8', errors='replace')
    for stanza in text.split('\n\n'):
        fields = control_fields_from(stanza)
        if fields.get('Package') == name and fields.get('Status') in ('install ok installed', 'hold ok installed'):
            return fields
    return None


def deb_control_members(deb_path):
    """The control archive's files of an already verified .deb, by name."""
    result = subprocess.run([DPKG_DEB, '--ctrl-tarfile', str(deb_path)], stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=60, env=safe_env())
    if result.returncode != 0 or len(result.stdout) > LIMIT:
        fail('cannot read the staged package control data')
    members = {}
    with tarfile.open(fileobj=io.BytesIO(result.stdout)) as archive:
        for member in archive.getmembers():
            name = member.name[2:] if member.name.startswith('./') else member.name
            if member.isdir() and name in ('', '.'):
                continue
            if not member.isfile() or '/' in name:
                members[name or member.name] = None
                continue
            members[name] = archive.extractfile(member).read()
    return members


def md5_entries(text):
    entries = {}
    for line in text.splitlines():
        digest, _, path = line.partition('  ')
        if not path or re.fullmatch(r'[0-9a-f]{32}', digest) is None:
            raise ValueError('malformed md5sums line')
        entries[path.lstrip('/')] = digest
    return entries


def live_path(path):
    return path in LIVE_APPLY_FILES or path.startswith(LIVE_APPLY_PREFIXES)


def live_apply_check(packages, deb_paths, dpkg_dir):
    """(True, '') when this update may install now and restart only the writing app.

    Conservative by construction: anything not proven app-only waits for the
    offline restart, which is always safe.
    """
    if len(packages) != 1 or len(deb_paths) != 1:
        return False, 'it changes more than the wros package'
    package = packages[0]
    if package.get('name') != 'wros' or package.get('action') not in ('upgrade', 'downgrade'):
        return False, 'it is not an upgrade of the installed wros package'
    try:
        installed = installed_fields(dpkg_dir, 'wros')
        if installed is None:
            return False, 'the installed wros package is not recorded'
        info = Path(dpkg_dir) / 'info'
        old_files = md5_entries(read_regular_bytes(info / 'wros.md5sums', LIMIT).decode('utf-8'))
        conffiles_path = info / 'wros.conffiles'
        old_conffiles = (read_regular_bytes(conffiles_path, LIMIT).decode('utf-8')
                         if os.path.lexists(conffiles_path) else '')
        members = deb_control_members(deb_paths[0])
        if set(members) - CONTROL_MEMBERS - {'postinst'} or any(members[n] is None for n in members):
            return False, 'it carries maintainer scripts or other control data'
        if 'postinst' in members:
            # From rc5 every wros package carries the generated postinst. Byte for byte the one
            # dpkg already ran here, it changes nothing new; any other script waits.
            installed_script = info / 'wros.postinst'
            if (not os.path.lexists(installed_script)
                    or read_regular_bytes(installed_script, LIMIT) != members['postinst']):
                return False, 'its maintainer script changes'
        new = control_fields_from(members['control'].decode('utf-8'))
        new_files = md5_entries(members.get('md5sums', b'').decode('utf-8'))
        new_conffiles = members.get('conffiles', b'').decode('utf-8')
    except (OSError, ValueError, UnicodeDecodeError, tarfile.TarError):
        return False, 'its files could not be compared with the installed package'
    for field in LIVE_APPLY_FIELDS:
        if new.get(field, '') != installed.get(field, ''):
            return False, f'its {field} field changes'
    if set(old_conffiles.split()) != set(new_conffiles.split()):
        return False, 'its configuration files change'
    if not old_files or not new_files:
        return False, 'its files could not be compared with the installed package'
    changed = sorted(path for path in old_files.keys() | new_files.keys()
                     if old_files.get(path) != new_files.get(path))
    outside = [path for path in changed if not live_path(path)]
    if outside:
        return False, f'it changes /{outside[0]}'
    return True, ''


def stage_update(bundle_dir, review_id, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS,
                 dpkg_dir=DEFAULT_DPKG_DIR, state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
                 now=None, host_arch=None, allowed_prefixes=ALLOWED_MEDIA_PREFIXES, suites=PINNED_SUITES):
    """Re-verify everything under the dpkg locks, then stage with a journal-before-trigger protocol.

    Crash points: before the rename nothing visible exists (partial dirs are junk);
    after the rename but before the journal record there is no trigger; the trigger is
    created last, so a reboot can only ever apply a fully journaled, fully staged tree.
    """
    if not isinstance(review_id, str) or HEX64_RE.fullmatch(review_id) is None:
        fail('invalid review id')
    check_bundle_path(str(bundle_dir), allowed_prefixes)
    store = Store(state_dir)
    trigger_path = Path(trigger_path)
    when = clock(now)
    with store.exclusive():
        if os.path.lexists(trigger_path):
            fail('another offline update is already pending; original preserved')
        clear_partials(store)
        interrupted, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
        if interrupted:
            detail = f' ({", ".join(unconfigured)})' if unconfigured else ''
            fail(f'interrupted dpkg state{detail} must be repaired before staging updates')
        records = store.records()
        if records and records[-1]['state'] == 'applying':
            fail('an interrupted update transaction must be reconciled before staging a new update')
        last_applied = store.last_applied()
        tx_id = secrets.token_hex(16)
        partial = store.dir / f'staged.{tx_id}.partial'
        try:
            with BundleDir(bundle_dir, strict=True) as bundle, acquire_posix_dpkg_locks(dpkg_dir):
                raw = verify_open_bundle(bundle, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir, now=when,
                                         host_arch=host_arch, last_applied=last_applied, suites=suites)
                if raw['review_id'] != review_id:
                    fail('update bundle changed since it was reviewed; review it again')
                staged_entries, live = write_tree(bundle, raw, partial, tx_id, when, dpkg_dir)
            # APT's solver runs without our POSIX locks held (it takes its own).
            installing = [e for e in staged_entries if e['action'] != 'keep']
            plan_with_apt([partial / 'packages' / e['staged_filename'] for e in installing],
                          installing, dpkg_dir, store.work)
            if os.path.lexists(store.staged):
                remove_staged(store)  # orphan or retained archives of a resolved failure
            os.rename(partial, store.staged)
            fsync_dir(store.dir)
        except BaseException:
            shutil.rmtree(partial, ignore_errors=True)
            raise
        labels = package_labels(staged_entries)
        try:
            store.append('staged', tx_id, when, packages=labels, review_id=raw['review_id'],
                         signer=raw['fingerprint'], suite=raw['release']['suite'],
                         date=raw['release']['date'].isoformat())
            try:
                os.symlink(str(store.staged), trigger_path)
            except FileExistsError:
                fail('another offline update is already pending; original preserved')
            fsync_dir(trigger_path.parent)
        except BaseException:
            remove_staged(store)
            try:
                store.append('cancelled', tx_id, when, note='staging did not complete')
            except OSError:
                pass
            store.publish(trigger_path)
            raise
        store.publish(trigger_path)
    return {'status': 'staged', 'transaction_id': tx_id, 'review_id': raw['review_id'],
            'packages': len(staged_entries), 'restart_required': not live}


def write_tree(bundle, raw, partial, tx_id, when, dpkg_dir):
    """Copy a verified open bundle into the private kept layout: packages/, metadata/, manifest.json."""
    partial.mkdir(mode=0o700)
    (partial / 'packages').mkdir(mode=0o700)
    (partial / 'metadata').mkdir(mode=0o700)
    entries = []
    for pkg in raw['packages']:
        staged_name = f'{pkg["name"]}_{pkg["sha256"]}.deb'
        if SAFE_REL_RE.fullmatch(staged_name) is None:
            fail(f'unsafe staged archive filename: {staged_name}')
        digest, size = bundle.copy(pkg['filename'], partial / 'packages' / staged_name)
        if digest != pkg['sha256'] or size != pkg['size']:
            fail('staged archive hash mismatch after copy')
        entries.append({
            'name': pkg['name'], 'version': pkg['version'], 'architecture': pkg['architecture'],
            'filename': pkg['filename'], 'size': pkg['size'], 'sha256': pkg['sha256'],
            'staged_filename': staged_name, 'action': raw['actions'][pkg['name']],
        })
    installing = [e for e in entries if e['action'] != 'keep']
    live, live_reason = live_apply_check(
        installing, [partial / 'packages' / e['staged_filename'] for e in installing], dpkg_dir)
    metadata_hashes = {}
    for name, data in [*raw['meta'].items(), ('Packages', raw['packages_raw'])]:
        descriptor = os.open(partial / 'metadata' / name,
                             os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
        with os.fdopen(descriptor, 'wb') as target:
            target.write(data)
            target.flush()
            os.fsync(target.fileno())
        metadata_hashes[name] = hashlib.sha256(data).hexdigest()
    manifest = {
        'version': MANIFEST_VERSION,
        'transaction_id': tx_id,
        'review_id': raw['review_id'],
        'verified': True,
        'recorded_at_utc': when.isoformat(),
        'signer_fingerprint': raw['fingerprint'],
        'suite': raw['release']['suite'],
        'release_date': raw['release']['date'].isoformat(),
        'valid_until': raw['release']['valid_until'].isoformat(),
        'packages_rel': raw['packages_rel'],
        'packages_digest': metadata_hashes['Packages'],
        'metadata': metadata_hashes,
        'package_count': len(entries),
        'packages': entries,
        'live_apply': live,
        'live_apply_reason': live_reason,
    }
    json_write(partial / 'manifest.json', manifest)
    for directory in (partial / 'packages', partial / 'metadata', partial):
        fsync_dir(directory)
    return entries, live


def adopt_cached_install(store, *, cache, keyring, signers, dpkg_dir, host_arch, when, suites=PINNED_SUITES):
    """Keep the installed update when the engine that installed it kept nothing (rc4 and earlier).

    That engine deleted its staged tree, but an online update leaves its verified download in the
    cache. The cached bundle is adopted as installed/ only when it is exactly the update
    replay.json records as applied (same review id) and its packages are what dpkg has installed.
    It is verified as of its own release date: it was valid when it was installed.
    """
    if os.path.lexists(store.installed) or not os.path.lexists(store.replay_path) or not Path(cache).is_dir():
        return False
    try:
        replay = json.loads(read_regular_bytes(store.replay_path, 4096).decode('utf-8'))
        applied_id, tx_id = replay['review_id'], replay['transaction_id']
        applied_date = parse_iso(replay['date'], 'last applied')
    except (ValueError, KeyError, TypeError, OSError):
        return False
    if HEX64_RE.fullmatch(str(applied_id)) is None or HEX32_RE.fullmatch(str(tx_id)) is None:
        return False
    for candidate in sorted(Path(cache).iterdir()):
        if candidate.is_symlink() or not candidate.is_dir() or re.fullmatch('[0-9a-f]{16}', candidate.name) is None:
            continue
        partial = store.dir / f'staged.{tx_id}.partial'
        try:
            with BundleDir(candidate, strict=True) as bundle, acquire_posix_dpkg_locks(dpkg_dir):
                raw = verify_open_bundle(bundle, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                         now=applied_date + timedelta(minutes=1), host_arch=host_arch,
                                         last_applied=None, suites=suites)
                if raw['review_id'] != applied_id:
                    continue
                if any(raw['installed'].get(p['name'], {}).get('version') != p['version'] for p in raw['packages']):
                    continue
                write_tree(bundle, raw, partial, tx_id, when, dpkg_dir)
            os.rename(partial, store.installed)
            fsync_dir(store.dir)
            return True
        except (ValueError, OSError):
            shutil.rmtree(partial, ignore_errors=True)
    return False


def stage_rollback(*, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, dpkg_dir=DEFAULT_DPKG_DIR,
                   state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER, now=None, host_arch=None,
                   suites=PINNED_SUITES):
    """Stage going back to previous/: the update this computer verified and installed before.

    Only from exactly the version kept in installed/, only to lower versions, and only after
    re-proving the retained bytes against the current keyring and pin. The copy is staged
    with the same journal-before-trigger protocol as an update; replay.json never moves back.
    """
    store = Store(state_dir)
    with store.exclusive():
        return stage_rollback_locked(store, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                     trigger_path=Path(trigger_path), when=clock(now), host_arch=host_arch,
                                     suites=suites)


def stage_rollback_locked(store, *, keyring, signers, dpkg_dir, trigger_path, when, host_arch,
                          suites=PINNED_SUITES, automatic=False):
    """stage_rollback with the state lock already held (reconcile holds it for an automatic go-back)."""
    if os.path.lexists(trigger_path):
        fail('another offline update is already pending; original preserved')
    clear_partials(store)
    interrupted, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
    if interrupted:
        detail = f' ({", ".join(unconfigured)})' if unconfigured else ''
        fail(f'interrupted dpkg state{detail} must be repaired before going back')
    records = store.records()
    if records and records[-1]['state'] == 'applying':
        fail('an interrupted update transaction must be reconciled before going back')
    if not store.previous.is_dir() or store.previous.is_symlink():
        fail('there is no previous version to go back to')
    try:
        current = json.loads(read_regular_bytes(store.installed / 'manifest.json', 262144).decode('utf-8'))
        current_versions = {p['name']: p['version'] for p in current['packages'] if p.get('action') != 'keep'}
    except (ValueError, OSError, KeyError, TypeError):
        fail('the installed update is not recorded, so going back is unavailable')
    tx_id = secrets.token_hex(16)
    partial = store.dir / f'staged.{tx_id}.partial'
    try:
        with acquire_posix_dpkg_locks(dpkg_dir):
            details = revalidate_staged(store.previous, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                        now=when, host_arch=host_arch, last_applied=None, mode='rollback',
                                        suites=suites)
            installed = load_installed_dpkg_database(dpkg_dir=dpkg_dir)
            # WrOS must still be exactly the update kept as installed. Debian may since have moved
            # its dependencies on, never back (#117).
            for name, version in current_versions.items():
                have = installed.get(name, {}).get('version')
                wanted = 'eq' if name in WROS_PACKAGES else 'ge'
                if have is None or not compare_dpkg_versions(have, wanted, version):
                    fail('the installed packages are not the update kept as installed; going back is unavailable')
            if details['actions'].get('wros') != 'downgrade':
                fail('the previous version is not older than the installed one')
            shutil.copytree(store.previous, partial, symlinks=True)
            records = [p | {'action': details['actions'][p['name']]} for p in details['packages']]
            entries = [p for p in records if p['action'] != 'keep']
            deb_paths = [partial / 'packages' / p['staged_filename'] for p in entries]
            live, live_reason = live_apply_check(entries, deb_paths, dpkg_dir)
            manifest = details['manifest'] | {
                'transaction_id': tx_id, 'recorded_at_utc': when.isoformat(), 'rollback': True,
                'automatic': automatic, 'rollback_from': package_labels(current['packages']),
                'live_apply': live, 'live_apply_reason': live_reason,
                'packages': [dict(record, action=details['actions'][record['name']])
                             for record in details['manifest']['packages']]}
            json_write(partial / 'manifest.json', manifest)
            for directory in (partial / 'packages', partial / 'metadata', partial):
                fsync_dir(directory)
        plan_with_apt(deb_paths, entries, dpkg_dir, store.work, allow_downgrades=True)
        if os.path.lexists(store.staged):
            remove_staged(store)
        os.rename(partial, store.staged)
        fsync_dir(store.dir)
    except BaseException:
        shutil.rmtree(partial, ignore_errors=True)
        raise
    labels = package_labels(entries)
    try:
        store.append('staged', tx_id, when, packages=labels, review_id=manifest['review_id'], rollback=True,
                     automatic=automatic, signer=details['fingerprint'], suite=details['release']['suite'],
                     date=details['release']['date'].isoformat())
        try:
            os.symlink(str(store.staged), trigger_path)
        except FileExistsError:
            fail('another offline update is already pending; original preserved')
        fsync_dir(trigger_path.parent)
    except BaseException:
        remove_staged(store)
        try:
            store.append('cancelled', tx_id, when, note='staging did not complete')
        except OSError:
            pass
        store.publish(trigger_path)
        raise
    store.publish(trigger_path)
    return {'status': 'staged', 'transaction_id': tx_id, 'review_id': manifest['review_id'],
            'packages': len(entries), 'restart_required': not live, 'rollback': True}


# ------------------------------------------------------- boot-time revalidation

def revalidate_staged(staged_dir, *, keyring, signers, dpkg_dir, now, host_arch, last_applied,
                      mode='apply', suites=PINNED_SUITES):
    """Re-prove the retained bytes against the CURRENT keyring, pin and dpkg state.

    mode 'apply' enforces age, replay and the full dpkg policy; mode 'repair' re-proves
    authenticity and integrity only (the transaction already began; dependency
    policy would reject half-configured packages); mode 'rollback' re-proves the retained
    previous/ tree for going back: no age or replay check, downgrades allowed.

    A staged tree marked as going back skips the replay check only while it is the tree
    kept in previous/ (same review id and Packages digest); anything else is an update.
    """
    staged = Path(staged_dir)
    require_private_entry(staged, 'dir')
    require_private_entry(staged / 'manifest.json', 'file')
    try:
        manifest = json.loads(read_regular_bytes(staged / 'manifest.json', 262144).decode('utf-8'))
    except ValueError:
        fail('staged update manifest is not valid JSON')
    if (not isinstance(manifest, dict) or manifest.get('version') != MANIFEST_VERSION
            or manifest.get('verified') is not True or not isinstance(manifest.get('packages'), list)
            or not manifest['packages']):
        fail('invalid staged update manifest')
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
    if not isinstance(metadata_hashes, dict):
        fail('invalid staged update metadata record')
    signed_names = set(metadata_hashes) - {'Packages'}
    if signed_names not in ({'InRelease'}, {'Release', 'Release.gpg'}) or 'Packages' not in metadata_hashes:
        fail('invalid staged update metadata record')
    metadata_dir = staged / 'metadata'
    require_private_entry(metadata_dir, 'dir')
    if sorted(entry.name for entry in metadata_dir.iterdir()) != sorted(metadata_hashes):
        fail('staged update metadata directory has unexpected contents')
    retained = {}
    for name, expected in metadata_hashes.items():
        require_private_entry(metadata_dir / name, 'file')
        data = read_regular_bytes(metadata_dir / name, LIMIT)
        if hashlib.sha256(data).hexdigest() != expected:
            fail(f'retained {name} no longer matches the staged digest')
        retained[name] = data
    meta = {name: retained[name] for name in signed_names}
    fingerprint, release_text = verify_signed_metadata(meta, keyring=keyring, signers=signers)
    if fingerprint != manifest.get('signer_fingerprint'):
        fail('retained signature signer differs from the staged signer')
    # Valid-Until may have passed by boot; it had to be valid when the update was staged.
    release = parse_release(release_text, now=stage_time, suites=suites)
    going_back = mode == 'rollback' or (mode == 'apply' and manifest.get('rollback') is True
                                        and is_previous_tree(staged.parent / 'previous', manifest))
    if mode == 'apply' and not going_back and last_applied is not None and release['date'] <= last_applied:
        fail('staged update is not newer than the last applied update (replay refused)')
    packages_rel = manifest.get('packages_rel')
    if packages_rel not in ('Packages', 'main/binary-amd64/Packages') or packages_rel not in release['entries']:
        fail('retained Release no longer authenticates the staged Packages index')
    expected_sha, expected_size = release['entries'][packages_rel]
    packages_raw = retained['Packages']
    packages_digest = hashlib.sha256(packages_raw).hexdigest()
    if packages_digest != expected_sha or len(packages_raw) != expected_size:
        fail('retained Packages index does not match the retained signed Release')
    if packages_digest != manifest.get('packages_digest'):
        fail('retained Packages digest differs from the staged digest')
    packages = parse_packages_index(packages_raw.decode('utf-8', errors='strict'))
    check_architectures(packages, host_arch)
    key = lambda p: (p['name'], p['version'], p['architecture'], p['filename'], p['size'], p['sha256'])
    try:
        manifest_keys = sorted(key(p) for p in manifest['packages'])
    except (KeyError, TypeError):
        fail('invalid staged update package record')
    if manifest_keys != sorted(key(p) for p in packages):
        fail('staged update manifest does not match the retained signed Packages index')
    packages_dir = staged / 'packages'
    require_private_entry(packages_dir, 'dir')
    expected_names = set()
    for pkg, record in zip(sorted(packages, key=key), sorted(manifest['packages'], key=key)):
        staged_name = f'{pkg["name"]}_{pkg["sha256"]}.deb'
        if record.get('staged_filename') != staged_name or SAFE_REL_RE.fullmatch(staged_name) is None:
            fail('unsafe or inconsistent staged archive filename')
        require_private_entry(packages_dir / staged_name, 'file')
        digest, size = sha256_file(packages_dir / staged_name)
        if digest != pkg['sha256'] or size != pkg['size']:
            fail(f'staged archive {staged_name} failed SHA-256 verification')
        pkg['staged_filename'] = staged_name
        expected_names.add(staged_name)
    if {entry.name for entry in packages_dir.iterdir()} != expected_names:
        fail('staged archive directory has unexpected contents')
    actions = {}
    if mode in ('apply', 'rollback'):
        installed = load_installed_dpkg_database(dpkg_dir=dpkg_dir)
        actions = evaluate_bundle_against_installed(packages, installed, allow_downgrade=going_back)
    return {'manifest': manifest, 'tx_id': tx_id, 'packages': packages, 'actions': actions,
            'release': release, 'fingerprint': fingerprint, 'rollback': going_back}


def is_previous_tree(previous, manifest):
    """True when this manifest is the one kept in previous/ (the same signed bundle)."""
    try:
        require_private_entry(previous, 'dir')
        kept = json.loads(read_regular_bytes(previous / 'manifest.json', 262144).decode('utf-8'))
    except (ValueError, OSError):
        return False
    return (isinstance(kept, dict) and HEX64_RE.fullmatch(str(kept.get('review_id'))) is not None
            and kept.get('review_id') == manifest.get('review_id')
            and kept.get('packages_digest') == manifest.get('packages_digest'))


def real_system_required(runner, **paths):
    defaults = {'state_dir': DEFAULT_STATE_DIR, 'dpkg_dir': DEFAULT_DPKG_DIR, 'trigger_path': DEFAULT_TRIGGER,
                'keyring': DEFAULT_KEYRING, 'signers': DEFAULT_SIGNERS}
    if runner is None and (os.geteuid() != 0 or any(Path(paths[k]) != v for k, v in defaults.items() if k in paths)):
        fail('real package application requires the fixed system paths and root service')


def execute_offline_boot_transaction(state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER,
                                     dpkg_dir=DEFAULT_DPKG_DIR, runner=None, now=None,
                                     keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, host_arch=None):
    """Offline apply: revalidate retained bytes, journal 'applying' BEFORE the trigger goes, run APT."""
    return apply_staged_transaction(state_dir=state_dir, trigger_path=trigger_path, dpkg_dir=dpkg_dir,
                                    runner=runner, now=now, keyring=keyring, signers=signers,
                                    host_arch=host_arch, live=False)


def apply_staged_now(state_dir=DEFAULT_STATE_DIR, trigger_path=DEFAULT_TRIGGER, dpkg_dir=DEFAULT_DPKG_DIR,
                     runner=None, now=None, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, host_arch=None):
    """Install an app-only staged update now, through the same journaled transaction as boot.

    Refused unless staging recorded it as app-only AND it still is against the dpkg
    database right now; then the update stays staged for the restart.
    """
    return apply_staged_transaction(state_dir=state_dir, trigger_path=trigger_path, dpkg_dir=dpkg_dir,
                                    runner=runner, now=now, keyring=keyring, signers=signers,
                                    host_arch=host_arch, live=True)


def apply_staged_transaction(*, state_dir, trigger_path, dpkg_dir, runner, now, keyring, signers, host_arch,
                             live):
    store = Store(state_dir)
    trigger_path = Path(trigger_path)
    dpkg_dir = Path(dpkg_dir)
    staged_dir = store.staged
    if not owned_trigger(trigger_path, staged_dir):
        return {'status': 'not-owned'}
    real_system_required(runner, state_dir=state_dir, dpkg_dir=dpkg_dir, trigger_path=trigger_path,
                         keyring=keyring, signers=signers)
    run = runner or default_runner
    when = clock(now)
    stack = ExitStack()
    try:
        stack.enter_context(store.exclusive())
    except StateBusy:
        return {'status': 'busy'}
    with stack:
        tx_id, labels = 'unknown', []

        def record_failure(reason):
            interrupted, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
            try:
                store.append('failed', tx_id, when, packages=labels, error=clean_text(reason),
                             interrupted_dpkg=interrupted, unconfigured_packages=unconfigured,
                             rescue_strategy='Run Update repair in Settings, or boot the WrOS live media and run '
                                             'wros-rescue; the authenticated archives are retained.')
            finally:
                try:
                    unlink_trigger(trigger_path)  # never loop on reboot, even if journaling failed
                finally:
                    store.publish(trigger_path)
            fail(reason)

        try:
            require_private_entry(staged_dir, 'dir')
            try:
                tx_id = str(json.loads(read_regular_bytes(staged_dir / 'manifest.json', 262144).decode('utf-8'))
                            .get('transaction_id', 'unknown'))
            except (ValueError, AttributeError):
                tx_id = 'unknown'
            interrupted_before, unconfigured_before = inspect_dpkg_state(dpkg_dir=dpkg_dir)
            if interrupted_before:
                fail(f'dpkg already interrupted before offline update ({", ".join(unconfigured_before)})')
            with acquire_posix_dpkg_locks(dpkg_dir):
                details = revalidate_staged(staged_dir, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                            now=when, host_arch=host_arch, last_applied=store.last_applied())
            tx_id, bundled = details['tx_id'], details['packages']
            packages = to_install(bundled, details['actions'])
            kept = [p for p in bundled if details['actions'].get(p['name']) == 'keep']
            labels = package_labels(packages)
            deb_paths = [staged_dir / 'packages' / p['staged_filename'] for p in packages]
            going_back = details['rollback']
            if live:
                acting = [p | {'action': details['actions'].get(p['name'])} for p in packages]
                still, reason = live_apply_check(acting, deb_paths, dpkg_dir)
                if details['manifest'].get('live_apply') is not True or not still:
                    fail(f'this update needs a restart to install ({reason or "it was staged for one"})')
            plan_with_apt(deb_paths, packages, dpkg_dir, store.work, allow_downgrades=going_back)
            if going_back and keyring == DEFAULT_KEYRING and any(p['name'] == 'wros' for p in packages):
                installed_wros = load_installed_dpkg_database(dpkg_dir).get('wros', {}).get('version')
                retain_rollback_keyring(store, signers, installed_wros)
        except ValueError as exc:
            if live:
                raise  # nothing was journaled or removed: it stays staged for the restart
            record_failure(f'staged update revalidation failed: {exc}')
        except Exception as exc:
            record_failure(f'staged update revalidation failed: {exc}')

        # 'applying' is durable BEFORE the trigger disappears (systemd.offline-updates(7) wants it
        # gone before the package manager runs so a failure cannot boot-loop).
        store.append('applying', tx_id, when, packages=labels, boot_id=read_boot_id(), owner_pid=os.getpid(),
                     review_id=details['manifest'].get('review_id'))
        unlink_trigger(trigger_path)
        store.publish(trigger_path)
        try:
            res = run(apt_command(deb_paths, dpkg_dir, store.work, allow_downgrades=going_back))
            interrupted_after, _ = inspect_dpkg_state(dpkg_dir=dpkg_dir)
            if res.returncode != 0 or interrupted_after:
                fail('offline apt-get transaction failed; authenticated archives retained for rescue')
            installed_after = load_installed_dpkg_database(dpkg_dir)
            if any(installed_after.get(p['name'], {}).get('version') != p['version'] for p in packages):
                fail('offline apt-get did not install the reviewed package versions')
            if any(not keeps_newer(p, installed_after) for p in kept):
                fail('a newer installed Debian package was replaced during the update')
        except Exception as exc:
            reason = str(exc) if str(exc).startswith('offline apt-get') else \
                'offline apt-get transaction failed or was interrupted; authenticated archives retained for rescue'
            record_failure(reason)
        if going_back:
            # replay.json stays at the newer update: the version gone back from is not offered again.
            store.append('completed', tx_id, when, packages=labels, rollback=True,
                         automatic=details['manifest'].get('automatic') is True)
            keep_gone_back(store)
            end_probation(store)
        else:
            store.record_applied(details['release']['date'], tx_id, details['manifest'].get('review_id'))
            store.append('completed', tx_id, when, packages=labels)  # durable before the archives move
            keep_installed(store)
            start_probation(store, tx_id)
        store.publish(trigger_path)
        return {'status': 'completed', 'transaction_id': tx_id, 'packages': labels}


# ----------------------------------------------------------- repair/reconcile

def run_checked(run, command):
    result = run(command)
    return result.returncode == 0


def repair_locked(store, *, dpkg_dir, trigger_path, keyring, signers, run, when, host_arch, mark_applying=True):
    records = store.records()
    latest = records[-1] if records else None
    if latest is not None and latest['state'] == 'applying' and mark_applying:
        # The state lock was free, so no process owns this transaction: it was interrupted.
        store.append('interrupted', latest['transaction_id'], when, packages=latest.get('packages', []),
                     error='the update was interrupted before it finished')
        records = store.records()
    pending = unresolved_failure(records)
    interrupted, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
    tx_id = (pending or latest or {}).get('transaction_id') or 'repair-' + secrets.token_hex(8)
    if not interrupted:
        if pending is not None:
            store.append('recovered', pending['transaction_id'], when,
                         note='dpkg state is consistent; the earlier failure was acknowledged')
            store.publish(trigger_path)
            return {'status': 'clean', 'message': 'Package state is consistent. The earlier failed update '
                                                  'left no half-installed packages.'}
        return {'status': 'clean', 'message': 'No interrupted package operation was found.'}
    ensure_dpkg_unlocked(dpkg_dir)
    labels = (pending or {}).get('packages', [])
    steps = []
    configure = ['/usr/bin/dpkg', f'--admindir={dpkg_dir}', '--force-confdef', '--force-confold', '--configure', '-a']
    try:
        run(configure)
    except (OSError, subprocess.SubprocessError):
        pass  # the state check below decides the outcome
    steps.append('dpkg --configure -a')
    interrupted, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
    details = None
    if interrupted and store.staged.is_dir():
        try:
            details = revalidate_staged(store.staged, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                        now=when, host_arch=host_arch, last_applied=None, mode='repair')
            installed = load_installed_dpkg_database(dpkg_dir=dpkg_dir)
            installing = [p for p in details['packages'] if not keeps_newer(p, installed)]
            debs = [store.staged / 'packages' / p['staged_filename'] for p in installing]
            plan_with_apt(debs, installing, dpkg_dir, store.work, require_complete=False)
            ensure_dpkg_unlocked(dpkg_dir)
            run(apt_command(debs, dpkg_dir, store.work))
            steps.append('apt-get install of retained archives')
        except (ValueError, OSError, subprocess.SubprocessError):
            details = None
        interrupted, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
    if interrupted:
        reason = 'package state is still inconsistent' + (f' ({", ".join(unconfigured)})' if unconfigured else '')
        store.append('failed', tx_id, when, packages=labels, error=clean_text(reason),
                     interrupted_dpkg=True, unconfigured_packages=unconfigured)
        store.publish(trigger_path)
        return {'status': 'failed', 'message': reason + '. Boot the WrOS live media and run wros-rescue.'}
    note = 'repaired with ' + ' then '.join(steps)
    if details is None and store.staged.is_dir():
        # dpkg --configure -a alone may have finished the interrupted transaction: if the retained,
        # re-authenticated archives are exactly what is now installed, the update is complete.
        try:
            details = revalidate_staged(store.staged, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                        now=when, host_arch=host_arch, last_applied=None, mode='repair')
        except (ValueError, OSError):
            details = None
    if details is not None:
        installed = load_installed_dpkg_database(dpkg_dir)
        if all(installed.get(p['name'], {}).get('version') == p['version'] for p in details['packages']):
            if (details['manifest'].get('rollback') is True
                    and is_previous_tree(store.previous, details['manifest'])):
                keep_gone_back(store)  # going back never moves replay.json back
            else:
                store.record_applied(details['release']['date'], tx_id, details['manifest'].get('review_id'))
                keep_installed(store)
                start_probation(store, tx_id)
            note += '; the staged update is now fully installed'
    store.append('recovered', tx_id, when, packages=labels, note=note)
    store.publish(trigger_path)
    return {'status': 'recovered', 'message': 'Package state was repaired (' + note + ').'}


def repair_updates(*, state_dir=DEFAULT_STATE_DIR, dpkg_dir=DEFAULT_DPKG_DIR, trigger_path=DEFAULT_TRIGGER,
                   keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, runner=None, now=None, host_arch=None):
    """Privileged bounded repair using only retained, re-authenticated archives."""
    real_system_required(runner, state_dir=state_dir, dpkg_dir=dpkg_dir, trigger_path=trigger_path,
                         keyring=keyring, signers=signers)
    store = Store(state_dir)
    try:
        with store.exclusive():
            return repair_locked(store, dpkg_dir=Path(dpkg_dir), trigger_path=Path(trigger_path), keyring=keyring,
                                 signers=signers, run=runner or default_runner, when=clock(now),
                                 host_arch=host_arch)
    except StateBusy:
        return {'status': 'failed', 'message': 'An update operation is running; try again when it finishes.'}


def reconcile(*, state_dir=DEFAULT_STATE_DIR, dpkg_dir=DEFAULT_DPKG_DIR, trigger_path=DEFAULT_TRIGGER,
              keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, runner=None, now=None, host_arch=None,
              cache=ONLINE_CACHE):
    """Normal-boot reconcile: name an orphaned 'applying' transaction, republish status, bounded repair.

    Never reboots and never touches a foreign /system-update.
    """
    real_system_required(runner, state_dir=state_dir, dpkg_dir=dpkg_dir, trigger_path=trigger_path,
                         keyring=keyring, signers=signers)
    store = Store(state_dir)
    if not os.path.lexists(store.dir):
        return {'status': 'idle', 'message': 'No update state.'}
    try:
        with store.exclusive():
            when = clock(now)
            clear_partials(store)
            records = store.records()
            finish_keeping(store, records, Path(trigger_path))
            latest = records[-1] if records else None
            interrupted, _ = inspect_dpkg_state(dpkg_dir=dpkg_dir)
            if (latest is not None and latest['state'] == 'applying') or interrupted:
                result = repair_locked(store, dpkg_dir=Path(dpkg_dir), trigger_path=Path(trigger_path),
                                       keyring=keyring, signers=signers, run=runner or default_runner,
                                       when=when, host_arch=host_arch)
                return result
            adopt_cached_install(store, cache=cache, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                                 host_arch=host_arch, when=when)
            if check_probation(store, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir,
                               trigger_path=Path(trigger_path), when=when, host_arch=host_arch):
                return {'status': 'going-back',
                        'message': 'The new version did not start twice; going back to the previous one.'}
            store.publish(trigger_path, records)
            return {'status': 'idle', 'message': 'Update state is consistent.'}
    except StateBusy:
        return {'status': 'busy', 'message': 'An update operation owns the state; nothing to reconcile.'}


# ----------------------------------------------------------- recovery status

def inspect_dpkg_state(dpkg_dir=DEFAULT_DPKG_DIR):
    dpkg_dir = Path(dpkg_dir)
    status_file = dpkg_dir / 'status'
    updates_dir = dpkg_dir / 'updates'
    unconfigured = []
    interrupted = False
    if updates_dir.is_dir() and not updates_dir.is_symlink():
        for entry in sorted(updates_dir.iterdir()):
            if entry.name.isdigit() and entry.is_file() and entry.stat().st_size > 0:
                interrupted = True
    # A trigger queued here is not in the status file until dpkg next runs;
    # `dpkg --configure -a` incorporates and processes it.
    unincorp = dpkg_dir / 'triggers' / 'Unincorp'
    if unincorp.is_file() and not unincorp.is_symlink() and unincorp.stat().st_size > 0:
        interrupted = True
    if status_file.is_file() and not status_file.is_symlink():
        text = read_regular_bytes(status_file, LIMIT).decode('utf-8', errors='replace')
        for stanza in text.split('\n\n'):
            pkg_name = None
            pkg_status = None
            for line in stanza.splitlines():
                if line.startswith('Package:'):
                    pkg_name = line.partition(':')[2].strip()
                elif line.startswith('Status:'):
                    pkg_status = line.partition(':')[2].strip()
            if pkg_name and pkg_status:
                if pkg_status not in (
                    'install ok installed',
                    'deinstall ok config-files',
                    'purge ok not-installed',
                    'hold ok installed',
                ):
                    interrupted = True
                    if pkg_name not in unconfigured:
                        unconfigured.append(pkg_name)
    return interrupted, sorted(unconfigured)


def inspect_recovery(
    mountinfo_text=None,
    dpkg_dir=DEFAULT_DPKG_DIR,
    state_dir=DEFAULT_STATE_DIR,
    trigger_path=DEFAULT_TRIGGER,
    root_dir=Path('/'),
):
    """Unprivileged: reads only the public status mirror and world-readable dpkg state."""
    if mountinfo_text is None:
        mountinfo_text = Path('/proc/self/mountinfo').read_text(encoding='utf-8', errors='replace')
    mounts = parse_mountinfo(mountinfo_text)
    root_fs, root_dev = mounts.get('/', ('unknown', 'unknown'))
    separate_home = '/home' in mounts
    rollback_capable = False  # A directory/layout alone is no tested bootable rollback protocol.
    if root_fs == 'ext4':
        strategy = (
            'Root filesystem is ext4: automatic filesystem snapshot rollback is not available '
            '(installing Snapper on ext4 does not provide rollback). Create an encrypted Restic '
            'project backup before applying updates and use Debian live/rescue media for system recovery.'
        )
    else:
        strategy = (
            f'Root filesystem is {root_fs}: automatic filesystem rollback is not qualified on this layout. '
            'Create an encrypted Restic project backup before applying updates.'
        )
    interrupted_dpkg, unconfigured = inspect_dpkg_state(dpkg_dir=dpkg_dir)
    state_dir = Path(state_dir)
    trigger_path = Path(trigger_path)
    public = read_public_status(state_dir) or {}
    update_state = public.get('update_state', 'idle')
    staged_update = update_state == 'staged' and owned_trigger(trigger_path, state_dir / 'staged')
    staged_packages = []
    if staged_update:
        staged_packages = [p for p in public.get('packages', []) if isinstance(p, str)][:MAX_PACKAGES]
    elif update_state == 'staged':
        update_state = 'idle'  # the trigger is gone or foreign: nothing will be applied
    parts = [
        f'Root filesystem: {root_fs} '
        + ('(btrfs snapshot rollback available)' if rollback_capable else '(no automatic filesystem rollback)'),
        f'dpkg: {"interrupted (" + (", ".join(unconfigured) or "queued triggers") + ")" if interrupted_dpkg else "clean"}',
        f'staged offline update: {len(staged_packages)} package(s)' if staged_update else 'no offline update staged',
    ]
    last_state = public.get('last_state')
    if last_state in ('completed', 'failed', 'applying', 'interrupted', 'recovered'):
        detail = ''
        if last_state in ('failed', 'interrupted') and public.get('error'):
            detail = f' ({clean_text(public["error"])})'
        parts.append(f'last offline update: {last_state}{detail}')
    if public.get('unresolved_failure') and last_state not in ('failed', 'interrupted'):
        parts.append('an earlier update failure is unresolved; run repair')
    return {
        'root_filesystem': root_fs,
        'root_device': root_dev,
        'separate_home': separate_home,
        'rollback_capable': rollback_capable,
        'rollback_strategy': strategy,
        'interrupted_dpkg': interrupted_dpkg,
        'unconfigured_packages': unconfigured,
        'staged_update': staged_update,
        'staged_packages': staged_packages,
        'update_state': update_state,
        'previous_version': public.get('previous_version') if isinstance(public.get('previous_version'), str)
        else None,
        'probation': public.get('probation') is True,
        'went_back': public.get('went_back') is True,
        'went_back_automatically': public.get('went_back_automatically') is True,
        'status': ' · '.join(parts) + '.',
    }


# --------------------------------------------------------------------- review

def review_bundle(bundle_dir, *, keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, dpkg_dir=DEFAULT_DPKG_DIR,
                  state_dir=DEFAULT_STATE_DIR, now=None, host_arch=None, suites=PINNED_SUITES, use_apt=True):
    """Unprivileged review: full authentication plus APT's own simulated plan."""
    public = read_public_status(state_dir) or {}
    last_applied = None
    if public.get('last_applied_date'):
        last_applied = parse_iso(public['last_applied_date'], 'last applied')
    with BundleDir(bundle_dir) as bundle:
        raw = verify_open_bundle(bundle, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir, now=now,
                                 host_arch=host_arch, last_applied=last_applied, suites=suites)
        if use_apt:
            with tempfile.TemporaryDirectory(prefix='wros-update-review-') as scratch:
                installing = to_install(raw['packages'], raw['actions'])
                debs = [Path(bundle_dir) / p['filename'] for p in installing]
                plan_with_apt(debs, installing, dpkg_dir, scratch)
    packages = []
    for pkg in raw['packages']:
        before = raw['installed'].get(pkg['name'])
        packages.append({'name': pkg['name'], 'from_version': before['version'] if before else None,
                         'to_version': pkg['version'], 'action': raw['actions'][pkg['name']]})
    return {
        'status': 'reviewed',
        'review_id': raw['review_id'],
        'signer': raw['fingerprint'],
        'suite': raw['release']['suite'],
        'date': raw['release']['date'].isoformat(),
        'valid_until': raw['release']['valid_until'].isoformat(),
        'packages': packages,
        'removals': [],
        'backup_recommended': True,
    }


# ------------------------------------------------------------------ entry code

LAUNCHER_VERBS = ('stage', 'cancel', 'repair', 'media', 'fetch', 'apply', 'rollback', 'healthy')


# ----------------------------------------------------------- online updates

def read_online_metadata(base_url, *, now, keyring, signers, package_keyring, opener, seen=None):
    """Signed InRelease and the Packages index it authenticates, from the update server."""
    inrelease = http_get(base_url + 'InRelease', 1024 * 1024, opener, seen=seen)
    _, release_text = verify_signed_metadata({'InRelease': inrelease}, keyring=keyring, signers=signers,
                                             package_keyring=package_keyring)
    release = parse_release(release_text, now=now)
    relative = select_packages_entry(release['entries'])
    expected_sha, expected_size = release['entries'][relative]
    packages_raw = http_get(base_url + relative, 4 * 1024 * 1024, opener)
    if hashlib.sha256(packages_raw).hexdigest() != expected_sha or len(packages_raw) != expected_size:
        fail('Packages index SHA-256 or byte size does not match signed Release metadata')
    packages = parse_packages_index(packages_raw.decode('utf-8', errors='strict'))
    wros = next((p for p in packages if p['name'] == 'wros'), None)
    if wros is None:
        fail('the signed update index lists no wros package')
    return inrelease, relative, packages_raw, packages, wros


def check_online(*, base_url=ONLINE_URL, now=None, dpkg_dir=DEFAULT_DPKG_DIR, keyring=DEFAULT_KEYRING,
                 signers=DEFAULT_SIGNERS, package_keyring=None, opener=None):
    """Unprivileged: is a newer signed WrOS published? Fetches only InRelease and Packages."""
    moment = clock(now)
    reads = moment.astimezone().strftime('%Y-%m-%d %H:%M')
    installed = load_installed_dpkg_database(dpkg_dir=dpkg_dir).get('wros', {}).get('version')
    result = {'status': 'invalid', 'version': None, 'installed': installed, 'clock': reads}
    seen = {}
    try:
        _, _, _, _, wros = read_online_metadata(base_url, now=now, keyring=keyring, signers=signers,
                                                package_keyring=package_keyring, opener=opener, seen=seen)
    except (OSError, TimeoutError) as exc:
        if getattr(exc, 'code', None) == 404 and str(getattr(exc, 'url', '')).endswith('/InRelease'):
            return result | {'status': 'unpublished'}  # the server answered: nothing is published there yet
        wrong = tls_clock_failure(exc) or moment < CLOCK_FLOOR
        return result | {'status': 'clock' if wrong else 'unreachable'}
    except ValueError as exc:
        text = str(exc)
        if 'Packages index SHA-256' in text:
            status = 'unreachable'  # mid-publish: the signed index and its Packages disagree for a while
        elif moment < CLOCK_FLOOR:
            status = 'clock'
        elif 'has expired (Valid-Until passed)' in text and server_agrees(seen, moment):
            status = 'expired'  # this clock is right; the server stopped re-signing
        elif any(failure in text for failure in CLOCK_FAILURES):
            status = 'clock'
        else:
            status = 'invalid'
        return result | {'status': status}
    newer = installed is None or compare_dpkg_versions(wros['version'], 'gt', installed)
    return result | {'status': 'available' if newer else 'current', 'version': wros['version']}


def fetch_online(*, base_url=ONLINE_URL, cache=ONLINE_CACHE, now=None, dpkg_dir=DEFAULT_DPKG_DIR,
                 keyring=DEFAULT_KEYRING, signers=DEFAULT_SIGNERS, package_keyring=None, host_arch=None,
                 opener=None):
    """Root (via wros-update-fetch): download a newer signed update into the cache, checking every
    archive against the signed index, and publish the folder only once the whole bundle verifies.
    The launcher's umask is 077; review reads the result unprivileged, so it is published 0755/0644."""
    previous = os.umask(0o022)
    try:
        return _fetch_online(base_url=base_url, cache=cache, now=now, dpkg_dir=dpkg_dir, keyring=keyring,
                             signers=signers, package_keyring=package_keyring, host_arch=host_arch, opener=opener)
    finally:
        os.umask(previous)


def _fetch_online(*, base_url, cache, now, dpkg_dir, keyring, signers, package_keyring, host_arch, opener):
    try:
        inrelease, relative, packages_raw, packages, wros = read_online_metadata(
            base_url, now=now, keyring=keyring, signers=signers, package_keyring=package_keyring, opener=opener)
    except (OSError, TimeoutError):
        fail('could not download the update index from the WrOS update server')
    installed = load_installed_dpkg_database(dpkg_dir=dpkg_dir).get('wros', {}).get('version')
    if installed is not None and not compare_dpkg_versions(wros['version'], 'gt', installed):
        fail(f'WrOS is already up to date ({installed})')
    cache = Path(cache)
    cache.mkdir(parents=True, exist_ok=True)
    for directory in (cache.parent, cache):  # may predate this umask
        os.chmod(directory, 0o755)
    target = cache / hashlib.sha256(inrelease).hexdigest()[:16]
    partial = cache / ('.partial-' + secrets.token_hex(8))
    partial.mkdir(mode=0o755)
    try:
        (partial / 'InRelease').write_bytes(inrelease)
        (partial / relative).parent.mkdir(parents=True, exist_ok=True)
        (partial / relative).write_bytes(packages_raw)
        for pkg in packages:
            try:
                data = http_get(base_url + pkg['filename'], pkg['size'], opener, timeout=60)
            except (OSError, TimeoutError):
                fail(f'could not download {Path(pkg["filename"]).name} from the WrOS update server')
            if len(data) != pkg['size'] or hashlib.sha256(data).hexdigest() != pkg['sha256']:
                fail(f'archive {pkg["filename"]} failed SHA-256 or size check against signed Packages')
            destination = partial / pkg['filename']
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
        verify_bundle(partial, keyring=keyring, signers=signers, dpkg_dir=dpkg_dir, now=now,
                      host_arch=host_arch, package_keyring=package_keyring)
        if target.exists():
            shutil.rmtree(target)
        os.replace(partial, target)
    except BaseException:
        shutil.rmtree(partial, ignore_errors=True)
        raise
    for older in cache.iterdir():
        if older != target and older.is_dir() and re.fullmatch('[0-9a-f]{16}', older.name):
            shutil.rmtree(older, ignore_errors=True)
    return {'status': 'fetched', 'path': str(target), 'version': wros['version']}


def launcher_main(verb, argv, pkexec_uid, *, euid=None, runner=None, **paths):
    """Shared hardening for the pkexec launchers: exact argc, strict tokens, root + polkit caller."""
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
        check_bundle_path(argv[0], paths.pop('allowed_prefixes', ALLOWED_MEDIA_PREFIXES))
        if HEX64_RE.fullmatch(argv[1]) is None:
            fail('invalid review id')
        return stage_update(argv[0], argv[1], allowed_prefixes=None, **paths)
    if verb == 'cancel':
        if argv:
            fail('usage: wros-update-cancel')
        return cancel_staged(**{k: v for k, v in paths.items() if k in ('state_dir', 'trigger_path', 'now')})
    if verb == 'repair':
        if argv:
            fail('usage: wros-update-repair')
        return repair_updates(runner=runner, **paths)
    if verb == 'apply':
        if argv:
            fail('usage: wros-update-apply')
        return apply_staged_now(runner=runner, **{k: v for k, v in paths.items()
                                                  if k in ('state_dir', 'trigger_path', 'dpkg_dir', 'keyring',
                                                           'signers', 'host_arch', 'now')})
    if verb == 'rollback':
        if argv:
            fail('usage: wros-update-rollback')
        return stage_rollback(**{k: v for k, v in paths.items()
                                 if k in ('state_dir', 'trigger_path', 'dpkg_dir', 'keyring', 'signers',
                                          'host_arch', 'now')})
    if verb == 'healthy':
        if argv not in (['started'], ['ready']):
            fail('usage: wros-update-healthy started|ready')
        return report_health(argv[0], **{k: v for k, v in paths.items() if k in ('state_dir', 'trigger_path')})
    if verb == 'fetch':
        if argv:
            fail('usage: wros-update-fetch')
        return fetch_online(**{k: v for k, v in paths.items()
                               if k in ('base_url', 'cache', 'now', 'dpkg_dir', 'keyring', 'signers', 'host_arch')})
    if argv != ['mount']:
        fail('usage: wros-update-media mount')
    return find_update_media(runner=runner, **{k: v for k, v in paths.items() if k in ('media_root', 'mountinfo_text')})


def continue_boot_after_failure(run=None):
    """A failed or unverified offline update is never followed by an automatic reboot, but the
    system must not stay in system-update.target with no login. Its trigger is already gone, so
    continue this boot into multi-user.target: wros-update-reconcile runs before greetd, and the
    writer sees the failure and the Repair action in Settings."""
    run = run or subprocess.run
    try:
        run(['/usr/bin/systemctl', '--no-block', 'isolate', 'multi-user.target'],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            timeout=15, check=False, env=safe_env())
    except (OSError, subprocess.SubprocessError):
        pass  # best effort: the journal already records the failure and the trigger is removed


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
                f"Signature, signer pin and contents verified for {verified['package_count']} package(s). "
                'Use Review to see what would change before staging.'
            ),
        }
    elif argv == ['run-offline-boot']:
        reserved_role(environ, 'WROS_SYSTEMD_OFFLINE_UPDATE')
        ours = owned_trigger(DEFAULT_TRIGGER, DEFAULT_STATE_DIR / 'staged')
        try:
            result = execute_offline_boot_transaction()
        except ValueError:
            if ours:
                continue_boot_after_failure()
            raise
        if ours and result.get('status') == 'completed':
            # Reboot only after a verified, fully completed transaction; never for failed,
            # foreign or unverified ones (the operator or reconcile handles those).
            subprocess.run(['/usr/bin/systemctl', '--no-block', 'reboot'],
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, timeout=15, check=True, env=safe_env())
    elif argv == ['reconcile']:
        reserved_role(environ, 'WROS_SYSTEMD_RECONCILE')
        result = reconcile()
        if result.get('status') == 'going-back':
            # Staged like any update: the reboot installs it offline, before the next login screen.
            subprocess.run(['/usr/bin/systemctl', '--no-block', 'reboot'],
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, timeout=15, check=False, env=safe_env())
    elif argv == ['rescue-repair']:
        # Reserved for wros-rescue running as root inside the chroot of an installed system.
        if os.geteuid() != 0 or 'PKEXEC_UID' in environ or environ.get('WROS_RESCUE') != '1':
            fail(UNAVAILABLE)
        result = repair_updates()
    else:
        fail(UNAVAILABLE)
    print(json.dumps(result, sort_keys=True))
    return 1 if argv == ['rescue-repair'] and result.get('status') == 'failed' else 0
