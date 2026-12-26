#!/usr/bin/env python3
"""Report on the sources WrOS takes directly. Run from the checkout root."""
from collections.abc import Callable
from fnmatch import fnmatchcase
import hashlib
from http.client import HTTPException
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib
from urllib.request import Request, urlopen


SOURCES: list[dict] = [
    {'name': 'Grimoire', 'kind': 'git-remote', 'remote': 'upstream', 'branch': 'main',
     'url': 'https://github.com/kelsierbot/GrimoireTUI'},
    {'name': 'crossterm', 'kind': 'crate', 'path': 'crates/crossterm-upstream/Cargo.toml'},
    {'name': 'GNU Unifont', 'kind': 'unifont', 'path': 'assets/fonts/UNIFONT-SOURCE.md',
     'url': 'https://unifoundry.com/pub/unifont/'},
    {'name': 'Python wheels and model', 'kind': 'pypi-lock',
     'path': 'os/python-tools/requirements.lock', 'artifacts': 'docs/python-tools-lock.json'},
    {'name': 'Tesseract English models', 'kind': 'manual', 'path': 'nixos/pkgs/hp-measure.nix',
     'pins': 'tessdata'},
    {'name': 'SCOWL English dictionaries (US, GB, CA, AU)', 'kind': 'manual',
     'path': 'assets/dict/DICTIONARY-LICENSE', 'version_pattern': r'^Version (\S+)',
     'url': 'https://wordlist.sourceforge.net/'},
    {'name': 'WrOSMono (DejaVu Sans Mono and Sans)', 'kind': 'manual',
     'path': 'docs/CONTENT_LICENSES.md', 'version_pattern': r'extends the existing DejaVu Sans Mono (\S+) font',
     'url': 'https://dejavu-fonts.github.io/'},
    {'name': 'CSL MLA style', 'kind': 'manual', 'path': 'assets/csl/README.md',
     'version_pattern': r'/styles/blob/([a-f0-9]+)/modern-language-association\.csl'},
    {'name': 'CSL English (US) locale', 'kind': 'manual', 'path': 'assets/csl/README.md',
     'version_pattern': r'/locales/blob/([a-f0-9]+)/locales-en-US\.xml'},
    {'name': 'Lemurs login form port', 'kind': 'manual', 'path': 'crates/wros-greeter/src/form.rs',
     'url': 'https://github.com/coastalwhite/lemurs'},
    {'name': 'rust-overlay and Rust toolchain', 'kind': 'manual', 'path': 'flake.lock',
     'pins': 'rust-overlay', 'toolchain': 'nixos/pkgs/default.nix'},
    {'name': 'Cargo registry dependencies', 'kind': 'manual', 'path': 'Cargo.lock',
     'pins': 'cargo', 'bench': 'tools/hayro-bench/Cargo.lock'},
    {'name': 'Firmware lists', 'kind': 'ci-check', 'path': 'flake.lock',
     'check': 'firmware-lists-current'},
]

# Shared entry points can affect WrOS-only features such as lock and update handoffs.
SENSITIVE: dict[str, list[str]] = {
    'Keys and input': ['src/main.rs', 'src/app.rs', 'src/palette.rs',
                       'crates/grimoire-core/src/editor.rs', 'assets/help/24-every-key.md'],
    'Saving, file formats and project store': ['src/books.rs', 'src/scene.rs', 'src/shutdown.rs',
                                               'crates/grimoire-core/src/*'],
    'Sync and backup': ['src/books.rs', 'src/app/overlays/conflicts.rs',
                        'crates/grimoire-core/src/cloud.rs', 'crates/grimoire-core/src/sync.rs'],
    'Lock': ['src/main.rs', 'src/app.rs'],
    'Updater': ['src/main.rs', 'src/shutdown.rs'],
    'Start-up and sign-in': ['src/main.rs', 'src/books.rs', 'crates/grimoire-core/src/settings.rs'],
    'Writing and interface': ['src/*', 'crates/*', 'assets/help/*', 'assets/dict/*',
                              'Cargo.toml', 'Cargo.lock'],
}

CHECK_ERRORS = (OSError, ValueError, KeyError, HTTPException, subprocess.SubprocessError)


def read(root: Path, path: str) -> str:
    return (root / path).read_text(encoding='utf-8')


def required_match(pattern: str, text: str) -> str:
    match = re.search(pattern, text, re.MULTILINE)
    if match is None:
        raise ValueError(f'expected {pattern}')
    return match[1]


def pypi_name(name: str) -> str:
    return re.sub(r'[-_.]+', '-', name).lower()


def parse_lock(text: str) -> dict[str, str]:
    pins = re.findall(r'^\s*([\w.-]+)\s*==\s*([\w.!+-]+)(?=[\s;#\\]|$)', text, re.MULTILINE)
    return {pypi_name(name): version for name, version in pins}


def unifont_version(text: str) -> str:
    return required_match(r'^- Release: GNU Unifont (\d+(?:\.\d+)+)', text)


def flag_paths(paths: list[str]) -> dict[str, list[str]]:
    flagged = {}
    for area, patterns in SENSITIVE.items():
        matches = sorted({path for path in paths if any(fnmatchcase(path, pat) for pat in patterns)})
        if matches:
            flagged[area] = matches
    return flagged


def reason(error: Exception) -> str:
    if isinstance(error, subprocess.CalledProcessError) and error.stderr:
        return ' '.join(error.stderr.split())
    return ' '.join(str(error).split())


def paths_from(git_output: str) -> set[str]:
    return set(git_output.split('\0')) - {''}


def grimoire_report(source: dict, root: Path, git: Callable[[list[str]], str]) -> str:
    remote = source['remote']
    version = tomllib.loads(read(root, 'Cargo.toml'))['workspace']['package']['version']
    lines = [f'  WrOS workspace base: {version}']
    try:
        git(['remote', 'get-url', remote])
    except CHECK_ERRORS as error:
        lines.append(f'  could not check: {reason(error)}')
        lines.append(f'  If the remote is missing, run git remote add {remote} {source["url"]}')
        return '\n'.join(lines)

    try:
        git(['fetch', '--no-write-fetch-head', remote])
    except CHECK_ERRORS as error:
        lines.append(f'  could not check: {reason(error)}')
        return '\n'.join(lines)
    tip = git(['rev-parse', '--verify', f'{remote}/{source["branch"]}']).strip()
    base = git(['merge-base', 'HEAD', tip]).strip()
    count = int(git(['rev-list', '--count', f'{base}..{tip}']))
    lines += [f'  Merge base: {base}', f'  Upstream: {tip} ({count} new commits)']
    if count == 0:
        lines.append('  Up to date.')
        return '\n'.join(lines)

    log = git(['log', '-30', '--oneline', f'{base}..{tip}'])
    lines += [f'    {line}' for line in log.splitlines()]
    diff = ['diff', '--name-only', '--no-renames', '-z']
    incoming = paths_from(git([*diff, base, tip]))
    local = paths_from(git([*diff, base, 'HEAD']))
    local.update(paths_from(git([*diff, 'HEAD'])))
    local.update(paths_from(git(['ls-files', '--others', '--exclude-standard', '-z'])))
    overlap = incoming & local
    flagged = flag_paths(sorted(incoming))
    conflicts = set()
    try:
        git(['merge-tree', '--write-tree', '--name-only', '--no-messages', '-z', 'HEAD', tip])
    except subprocess.CalledProcessError as error:
        # Git exits 1 for conflicts and prints the tree first, then the paths.
        if error.returncode != 1 or not error.stdout:
            raise
        conflicts = paths_from(error.stdout.partition('\0')[2])
        lines.append('  Conflicts: ' + (', '.join(sorted(conflicts)) or 'see git merge-tree'))
        lines.append('  Report to the owner')
    else:
        lines.append('  Report to the owner' if overlap or flagged else
                     '  Merge it yourself (follow docs/UPSTREAM.md)')
    if overlap:
        lines.append('  Changed on both sides: ' + ', '.join(sorted(overlap)))
    for area, paths in flagged.items():
        lines.append(f'  {area}: {", ".join(paths)}')
    return '\n'.join(lines)


def python_report(source: dict, root: Path, fetch: Callable[[str], bytes]) -> str:
    pins = parse_lock(read(root, source['path']))
    artifacts = json.loads(read(root, source['artifacts']))['packages']
    manual = {}
    for pkg in artifacts:
        artifact = pkg['source_repack'] or pkg
        url = artifact['url']
        if pkg['source_repack'] or not url.startswith('https://files.pythonhosted.org/'):
            manual[pypi_name(pkg['name'])] = url
    if not pins:
        raise ValueError('no exact pins in the Python lock')
    lines = []
    for name, version in sorted(pins.items()):
        if name in manual:
            lines.append(f'  {name}: {version}; check by hand at {manual[name]}')
            continue
        try:
            latest = json.loads(fetch(f'https://pypi.org/pypi/{name}/json'))['info']['version']
            lines.append(f'  {name}: {version}; newest on PyPI: {latest}')
        except CHECK_ERRORS as error:
            lines.append(f'  {name}: {version}; could not check: {reason(error)}')
    return '\n'.join(lines)


def manual_report(source: dict, root: Path) -> str:
    text = read(root, source['path'])
    pins = source.get('pins')
    if pins == 'tessdata':
        template = required_match(r'url = "([^"]+)"', text)
        version = required_match(r'\$\{repo\}/([^/]+)/', template)
        repos = re.findall(r'= english "[^"]+" "([^"]+)"', text)
        if not repos:
            raise ValueError('no pinned Tesseract model repositories')
        return '\n'.join(f'  {repo}: {version}; check by hand at {template.replace("${repo}", repo)}'
                         for repo in repos)
    if pins == 'rust-overlay':
        lock = json.loads(text)['nodes']['rust-overlay']['locked']
        rust = required_match(r'rust-bin\.stable\."([^"]+)"', read(root, source['toolchain']))
        url = f'https://github.com/{lock["owner"]}/{lock["repo"]}'
        return f'  {lock["rev"]} (Rust {rust}); check by hand at {url}'
    if pins == 'cargo':
        packages = tomllib.loads(text)['package']
        external = [pkg for pkg in packages if 'source' in pkg]
        # Brain's stores, and the ones only its benchmark compares them with.
        exact = [entry for crate in ('grimoire-brain', 'grimoire-brain-bench') for entry in
                 tomllib.loads(read(root, f'crates/{crate}/Cargo.toml'))['dependencies'].items()]
        watched = {name for name, pin in exact
                   if (pin if isinstance(pin, str) else pin.get('version', '')).startswith('=')}
        watched.update(asset['package'] for asset in json.loads(read(root, 'docs/model-licenses.json'))['assets'])
        watched.add('blanket')  # Patched for deterministic builds in nixos/pkgs/rust-packages.nix.
        lines = [f'  {len(external)} external package versions are in {source["path"]}.',
                 '  Use tools/upstream-crates.py to check protected versions and list WrOS-only crates.']
        for pkg in external:
            name = pkg['name']
            if name in watched:
                mark = ' (patched)' if name == 'blanket' else ''
                lines.append(f'  {name}{mark}: {pkg["version"]}; check by hand')
        bench = tomllib.loads(read(root, source['bench']))['package']
        hayro = next(pkg['version'] for pkg in bench if pkg['name'] == 'hayro')
        lines.append(f'  hayro: {hayro} in {source["bench"]}; check by hand')
        return '\n'.join(lines)
    if 'version_pattern' in source:
        version = required_match(source['version_pattern'], text)
    else:
        fingerprint = hashlib.sha256((root / source['path']).read_bytes()).hexdigest()
        version = f'upstream revision unrecorded (local file SHA-256 {fingerprint})'
    url = source.get('url') or required_match(rf'(https://github\.com/[^)]+{re.escape(version)}[^)]+)', text)
    return f'  {version}; check by hand at {url}'


def report(root: Path, fetch: Callable[[str], bytes], git: Callable[[list[str]], str]) -> str:
    sections = ['Upstream sources for this RC']
    for source in SOURCES:
        kind = source['kind']
        path = source.get('path')
        heading = f'{source["name"]} ({path})' if path else source['name']
        try:
            if kind == 'git-remote':
                body = grimoire_report(source, root, git)
            elif kind == 'pypi-lock':
                body = python_report(source, root, fetch)
            elif kind == 'manual':
                body = manual_report(source, root)
            elif kind == 'ci-check':
                rev = json.loads(read(root, path))['nodes']['nixpkgs']['locked']['rev']
                body = f'  Generated from nixpkgs {rev}. Covered by {source["check"]}.'
            else:
                text = read(root, path)
                if kind == 'crate':
                    name = source['name']
                    version = tomllib.loads(text)['package']['version']
                    url = f'https://crates.io/api/v1/crates/{name}'
                else:
                    version = unifont_version(text)
                    url = source['url']
                try:
                    response = fetch(url)
                    if kind == 'crate':
                        latest = json.loads(response)['crate']['max_stable_version']
                    else:
                        versions = re.findall(r'href="unifont-(\d+(?:\.\d+)+)/"', response.decode())
                        latest = max(versions, key=lambda v: tuple(map(int, v.split('.'))))
                    body = f'  {version}; newest: {latest}'
                except CHECK_ERRORS as error:
                    body = f'  {version}; could not check: {reason(error)}'
        except CHECK_ERRORS as error:
            body = f'  could not check: {reason(error)}'
        sections.append(f'{heading}\n{body}')
    return '\n\n'.join(sections)


def fetch_url(url: str) -> bytes:
    request = Request(url, headers={'User-Agent': 'wros-rc-report'})
    with urlopen(request, timeout=20) as response:
        return response.read()


def git_command(root: Path, args: list[str]) -> str:
    command = ['git', '--no-optional-locks', '-c', 'maintenance.auto=false',
               '-c', 'gc.auto=0', '-c', 'fetch.recurseSubmodules=false',
               '-c', 'fetch.writeCommitGraph=false']
    env = dict(os.environ, GIT_TERMINAL_PROMPT='0')

    def run(arguments):
        return subprocess.run([*command, *arguments], cwd=root, env=env, check=True,
                              capture_output=True, encoding='utf-8', errors='replace',
                              timeout=60).stdout

    if args[0] != 'merge-tree':
        return run(args)
    # merge-tree writes virtual merge objects. Keep them out of the repo's object database.
    objects = run(['rev-parse', '--path-format=absolute', '--git-path', 'objects']).strip()
    with tempfile.TemporaryDirectory(prefix='wros-merge-preview-') as tmp:
        alternates = env.get('GIT_ALTERNATE_OBJECT_DIRECTORIES')
        env['GIT_ALTERNATE_OBJECT_DIRECTORIES'] = os.pathsep.join(filter(None, (objects, alternates)))
        env['GIT_OBJECT_DIRECTORY'] = tmp
        return run(args)


def main() -> None:
    root = Path.cwd()
    print(report(root, fetch_url, lambda args: git_command(root, args)))


if __name__ == '__main__':
    main()
