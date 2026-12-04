"""Test the nixpkgs report without GitHub or Nix."""
import importlib.machinery
import importlib.util
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch
from urllib.error import HTTPError


ROOT = Path(__file__).resolve().parents[2]
LOADER = importlib.machinery.SourceFileLoader('rc_nixpkgs_report', str(ROOT / 'tools/rc-nixpkgs-report.py'))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
tool = importlib.util.module_from_spec(SPEC)
LOCK = {
    'nodes': {
        'nixpkgs': {
            'locked': {'owner': 'NixOS', 'repo': 'nixpkgs', 'rev': 'old'},
            'original': {'ref': 'nixos-26.05'},
        },
    },
}


class NixpkgsReport(unittest.TestCase):
    def setUp(self):
        LOADER.exec_module(tool)
        lock = patch.object(tool, 'read_lock', return_value=LOCK)
        lock.start()
        self.addCleanup(lock.stop)

    def unexpected_eval(self, args):
        self.fail(f'unexpected Nix command: {args}')

    def test_pinned_reads_the_nixpkgs_node(self):
        self.assertEqual(tool.pinned(LOCK), ('NixOS', 'nixpkgs', 'old', 'nixos-26.05'))

    def test_pinned_reads_the_repository_lock(self):
        lock = json.loads((ROOT / 'flake.lock').read_bytes())
        owner, name, rev, ref = tool.pinned(lock)
        current = lock['nodes']['nixpkgs']['locked']
        self.assertEqual((owner, name, rev), (current['owner'], current['repo'], current['rev']))
        self.assertRegex(ref, r'^nixos-\d+\.\d+$')
        self.assertIn(f'branch `{ref}`', (ROOT / 'docs/NIXOS_BASE.md').read_text(encoding='utf-8'))

    def test_unchanged_head_says_up_to_date(self):
        def fetch(url):
            self.assertEqual(url, 'https://api.github.com/repos/NixOS/nixpkgs/commits/nixos-26.05')
            return b'{"sha":"old"}'

        self.assertIn('Up to date', tool.report(ROOT, fetch, self.unexpected_eval))

    def changed_head(self, url):
        if url.endswith('/commits/nixos-26.05'):
            return b'{"sha":"new","commit":{"committer":{"date":"2026-12-04T00:00:00Z"}}}'
        self.assertEqual(url, 'https://api.github.com/repos/NixOS/nixpkgs/compare/old...new')
        return b'{"ahead_by":45,"behind_by":0}'

    def test_changed_versions_list_patched_ones_first(self):
        def run(args):
            if args[-1].endswith('.mesa.version'):
                return '3'
            return '1' if '/old#' in args[-1] else '2'

        with patch.object(tool, 'WATCH', ['linuxPackages.kernel', 'mesa', 'greetd']):
            result = tool.report(ROOT, self.changed_head, run)
        self.assertIn('45 commits ahead', result)
        self.assertIn('2026-12-04', result)
        self.assertIn('greetd (patched): 1 -> 2', result)
        self.assertLess(result.index('greetd'), result.index('linuxPackages.kernel'))
        self.assertNotIn('mesa', result)

    def test_rate_limited_lookup_is_reported(self):
        def fetch(url):
            with HTTPError(url, 403, 'Forbidden', {}, None) as error:
                raise error

        result = tool.report(ROOT, fetch, self.unexpected_eval)
        self.assertIn('GitHub API refused', result)
        self.assertIn('rate limit', result)
        self.assertIn('could not check:', result)

    def test_without_network_the_report_says_it_could_not_check(self):
        def fetch(url):
            raise OSError('offline')

        result = tool.report(ROOT, fetch, self.unexpected_eval)
        self.assertIn('could not check: offline', result)
        self.assertIn('Pinned nixpkgs: old', result)

    def test_a_failed_eval_marks_that_package(self):
        def run(args):
            if args[-1].endswith('.greetd.version'):
                raise subprocess.CalledProcessError(1, args, stderr='not cached')
            return '1' if '/old#' in args[-1] else '2'

        with patch.object(tool, 'WATCH', ['greetd', 'mesa']):
            result = tool.report(ROOT, self.changed_head, run)
        self.assertIn('greetd (patched): could not check: could not evaluate', result)
        self.assertIn('not cached', result)
        self.assertIn('mesa: 1 -> 2', result)


if __name__ == '__main__':
    unittest.main()
