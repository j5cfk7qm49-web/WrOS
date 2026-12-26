"""Test the RC source report with local inputs and stubbed requests."""
import importlib.machinery
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
LOADER = importlib.machinery.SourceFileLoader('rc_upstream_report', str(ROOT / 'tools/rc-upstream-report.py'))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
tool = importlib.util.module_from_spec(SPEC)
LOADER.exec_module(tool)


def offline(url):
    raise OSError(f'offline: {url}')


class SourceReport(unittest.TestCase):
    def test_parse_lock_reads_names_and_versions_past_hashes_and_markers(self):
        example = 'foo==1.2 \\\n    --hash=sha256:123\nBar_Baz==3.0 ; python_version >= "3.11"\n# comment\n'
        self.assertEqual(tool.parse_lock(example), {'foo': '1.2', 'bar-baz': '3.0'})

    def test_parse_lock_reads_the_repository_lock(self):
        lock = tool.parse_lock((ROOT / 'os/python-tools/requirements.lock').read_text(encoding='utf-8'))
        artifacts = json.loads((ROOT / 'docs/python-tools-lock.json').read_bytes())['packages']
        self.assertEqual(lock, {tool.pypi_name(pkg['name']): pkg['version'] for pkg in artifacts})

    def test_unifont_version_reads_the_repository_source_note(self):
        note = ROOT / 'assets/fonts/UNIFONT-SOURCE.md'
        version = tool.unifont_version(note.read_text(encoding='utf-8'))
        self.assertTrue(note.with_name(f'unifont-{version}.hex.gz').is_file())

    def test_flag_paths_sorts_paths_into_areas(self):
        paths = [
            'src/main.rs', 'crates/grimoire-core/src/editor.rs',
            'crates/grimoire-core/src/project.rs', 'crates/grimoire-core/src/sync.rs',
            'src/music/local.rs', 'README.md',
        ]
        areas = tool.flag_paths(paths)
        self.assertEqual(set(areas), set(tool.SENSITIVE))
        self.assertIn('crates/grimoire-core/src/editor.rs', areas['Keys and input'])
        self.assertIn('crates/grimoire-core/src/project.rs', areas['Saving, file formats and project store'])
        self.assertIn('crates/grimoire-core/src/sync.rs', areas['Sync and backup'])
        self.assertIn('src/main.rs', areas['Lock'])
        self.assertIn('src/main.rs', areas['Updater'])
        self.assertIn('src/main.rs', areas['Start-up and sign-in'])
        self.assertTrue(all('README.md' not in matches for matches in areas.values()))

    def test_without_network_every_source_says_it_could_not_check(self):
        requested = []

        def fetch(url):
            requested.append(url)
            return offline(url)

        def git(args):
            if args[0] == 'fetch':
                raise OSError('offline git fetch')
            return 'ok'

        output = tool.report(ROOT, fetch, git)
        self.assertGreater(len(requested), 2)
        self.assertEqual(output.count('could not check:'), len(requested) + 1)
        self.assertIn('offline git fetch', output)
        for url in requested:
            self.assertIn(f'could not check: offline: {url}', output)

    def test_every_pinned_store_is_listed(self):
        def git(args):
            raise OSError('offline')

        output = tool.report(ROOT, offline, git)
        for name in ('automerge', 'fsrs', 'loro', 'rusqlite'):
            self.assertRegex(output, rf'(?m)^  {name}: \d+\.\d+\.\d+; check by hand$')

    def test_a_missing_upstream_remote_says_how_to_add_it(self):
        def git(args):
            self.assertEqual(args, ['remote', 'get-url', 'upstream'])
            raise subprocess.CalledProcessError(2, args, stderr='error: No such remote')

        output = tool.report(ROOT, offline, git)
        self.assertIn('git remote add upstream https://github.com/kelsierbot/GrimoireTUI', output)
        self.assertIn('crossterm', output)
        self.assertIn('GNU Unifont', output)

    def preview(self, incoming='README.md', local='', conflicts=''):
        def git(args):
            command = args[0]
            if command in ('remote', 'fetch', 'ls-files'):
                return ''
            if command == 'merge-base':
                return 'base'
            if command == 'rev-parse':
                return 'tip'
            if command == 'rev-list':
                return '1'
            if command == 'log':
                return '1234567 Upstream change'
            if command == 'diff':
                if args[-1] == 'tip':
                    return incoming + '\0'
                if args[-2:] == ['base', 'HEAD']:
                    return local + '\0'
                return ''
            if command == 'merge-tree':
                if conflicts:
                    raise subprocess.CalledProcessError(1, args, output=f'tree\0{conflicts}\0')
                return 'tree\0'
            self.fail(f'unexpected git call: {args!r}')

        return tool.grimoire_report(tool.SOURCES[0], ROOT, git)

    def test_clean_behaviour_neutral_upstream_says_merge(self):
        self.assertIn('Merge it yourself (follow docs/UPSTREAM.md)', self.preview())

    def test_conflicts_or_flagged_areas_say_report_to_the_owner(self):
        for args, detail in (
            ({'conflicts': 'README.md'}, 'Conflicts: README.md'),
            ({'incoming': 'src/main.rs'}, 'Keys and input: src/main.rs'),
            ({'local': 'README.md'}, 'Changed on both sides: README.md'),
        ):
            with self.subTest(args=args):
                output = self.preview(**args)
                self.assertIn('Report to the owner', output)
                self.assertIn(detail, output)
                self.assertNotIn('Merge it yourself', output)

    def test_the_preview_leaves_the_checkout_untouched(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def git(*args):
                return tool.git_command(root, list(args))

            git('init', '-b', 'local')
            git('config', 'user.name', 'Report Test')
            git('config', 'user.email', 'report-test@example.invalid')
            git('config', 'commit.gpgsign', 'false')
            path = root / 'README.md'
            path.write_text('base\n', encoding='utf-8')
            git('add', '.')
            git('commit', '-m', 'Base')
            git('branch', 'incoming')
            path.write_text('local\n', encoding='utf-8')
            git('commit', '-am', 'Local edit')
            git('checkout', 'incoming')
            path.write_text('incoming\n', encoding='utf-8')
            git('commit', '-am', 'Incoming edit')
            git('checkout', 'local')
            git('remote', 'add', 'upstream', '.')
            git('update-ref', 'refs/remotes/upstream/main', 'incoming')
            (root / 'Cargo.toml').write_text('[workspace.package]\nversion = "1.0.0"\n', encoding='utf-8')
            path.write_text('uncommitted\n', encoding='utf-8')
            before = git('status', '--porcelain'), git('rev-parse', 'HEAD'), git('count-objects')

            def preview_git(args):
                return '' if args[0] == 'fetch' else git(*args)

            output = tool.grimoire_report(tool.SOURCES[0], root, preview_git)
            self.assertIn('Conflicts: README.md', output)
            self.assertEqual((git('status', '--porcelain'), git('rev-parse', 'HEAD'),
                              git('count-objects')), before)
            self.assertEqual(path.read_text(encoding='utf-8'), 'uncommitted\n')


if __name__ == '__main__':
    unittest.main()
