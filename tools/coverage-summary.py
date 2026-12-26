#!/usr/bin/env python3
"""Summarise what the tests reach, as Markdown, from the coverage-rust and coverage-python packages.

usage: coverage-summary.py RUST_JSON PYTHON_JSON [--before RUST_JSON PYTHON_JSON]

RUST_JSON is `cargo llvm-cov --json`, PYTHON_JSON is `coverage json`. With --before, it also lists
every file that has fewer lines reached than in the earlier pair of reports.
"""
import argparse
import json
from pathlib import Path
import posixpath
import sys

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ('os/scripts', 'nixos/scripts')
LISTED = 20


def rust_files(report):
    """{path in the repository: (lines reached, lines)}; coverage-rust takes the build folder off."""
    files = {}
    for entry in report['data'][0]['files']:
        path = posixpath.normpath(entry['filename'])
        if posixpath.isabs(path):
            raise ValueError(f'the Rust report has a full path: {path}')
        lines = entry['summary']['lines']
        files[path] = (lines['covered'], lines['count'])
    return files


def python_files(report):
    return {path: (entry['summary']['covered_lines'], entry['summary']['num_statements'])
            for path, entry in report['files'].items()}


def files_of(rust, python):
    groups = rust_files(rust), python_files(python)
    if not all(groups):
        raise ValueError('a coverage report has no files in it')
    return {path: lines for group in groups for path, lines in group.items()}


def area(path):
    parts = path.split('/')
    return '/'.join(parts[:2]) if parts[0] in ('crates', 'os', 'nixos') else parts[0]


def summary(rust, python, before=None):
    now = files_of(rust, python)
    files = {path: lines for path, lines in now.items() if lines[1]}  # some have nothing to count
    areas = {}
    for path, (reached, lines) in files.items():
        have = areas.setdefault(area(path), [0, 0])
        have[0] += reached
        have[1] += lines
    out = ['# Test coverage', '',
           'Lines reached by the Rust workspace tests and the Python suite. The driven app tests and '
           'the VM tests are not counted, and test code inside a source file is.', '',
           '| Area | Reached | Lines |', '|---|---|---|']
    for name, (reached, lines) in sorted(areas.items()):
        out.append(f'| {name} | {100 * reached / lines:.1f}% | {reached} of {lines} |')
    if before is not None:
        out += ['', '## Lines no longer reached', '']
        lost = []
        for path, (reached, _) in sorted(files_of(*before).items()):
            if path not in now and reached:
                lost.append(f'- {path}: {reached} lines, file gone')
            elif path in now and now[path][0] < reached:
                lost.append(f'- {path}: {reached} to {now[path][0]} lines')
        # Only the counts are compared: these reports don't say which lines were reached.
        out += lost or ['No file reaches fewer lines than before.']
    out += ['', '## Most lines not reached', '', '| File | Not reached | Reached |', '|---|---|---|']
    missed = sorted(((lines - reached, path, reached, lines) for path, (reached, lines) in files.items()
                     if reached < lines), key=lambda item: (-item[0], item[1]))
    out += [f'| {path} | {count} | {100 * reached / lines:.1f}% |' for count, path, reached, lines in missed[:LISTED]]
    return '\n'.join(out) + '\n'


def unseen_scripts(python, root=ROOT):
    """Python scripts in the tree that the report has no line about: never run, or not countable."""
    seen = set(python_files(python))
    unseen = []
    for folder in SCRIPTS:
        for path in sorted((root / folder).iterdir()):
            name = f'{folder}/{path.name}'
            if name in seen or not path.is_file():
                continue
            with path.open('rb') as file:
                first = file.readline(200)
            if path.suffix == '.py' or (first.startswith(b'#!') and b'python' in first):
                unseen.append(name)
    return unseen


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('rust', type=Path)
    parser.add_argument('python', type=Path)
    parser.add_argument('--before', nargs=2, type=Path, metavar=('RUST_JSON', 'PYTHON_JSON'))
    args = parser.parse_args()

    def load(path):
        return json.loads(path.read_text(encoding='utf-8'))

    python = load(args.python)
    text = summary(load(args.rust), python, tuple(map(load, args.before)) if args.before else None)
    unseen = unseen_scripts(python)
    text += '\n## Python scripts not in the report\n\n'
    text += ('No test ran these, or ran them in a way the report can\'t count:\n\n'
             + ''.join(f'- {name}\n' for name in unseen)) if unseen else 'None.\n'
    for path in (args.rust, args.python):
        seconds = path.with_name('seconds.txt')
        if seconds.is_file():
            text += f'\n{path.stem} tests, with counting: {seconds.read_text().strip()} seconds.\n'
    sys.stdout.reconfigure(encoding='utf-8')
    print(text, end='')


if __name__ == '__main__':
    main()
