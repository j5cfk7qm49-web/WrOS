"""The coverage report's summary: areas, least-covered files, and what a change lost."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
TOOL = ROOT / 'tools/coverage-summary.py'
spec = importlib.util.spec_from_file_location('coverage_summary', TOOL)
tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tool)


def rust(**files):
    """An llvm-cov export: {path with __ for /: (covered, count)}, in the repository."""
    return {'type': 'llvm.coverage.json.export', 'data': [{'files': [
        {'filename': name.replace('__', '/') + '.rs',
         'summary': {'lines': {'count': count, 'covered': covered}}}
        for name, (covered, count) in files.items()]}]}


def python(**files):
    return {'files': {name.replace('__', '/'): {'summary': {'covered_lines': covered, 'num_statements': count}}
                      for name, (covered, count) in files.items()}}


BRAIN = 'crates__grimoire_brain__src__'
RUST = rust(**{BRAIN + 'a': (3, 6), BRAIN + 'b': (2, 4), 'src__app': (9, 10)})
RUST_BETTER = rust(**{BRAIN + 'a': (5, 6), BRAIN + 'b': (2, 4), 'src__app': (9, 10)})
PYTHON = python(os__scripts__one=(1, 4), nixos__scripts__two=(3, 3))


class Summary(unittest.TestCase):
    def test_summary_adds_up_each_area(self):
        text = tool.summary(RUST, PYTHON)
        self.assertIn('| crates/grimoire_brain | 50.0% | 5 of 10 |', text)
        self.assertIn('| src | 90.0% | 9 of 10 |', text)
        self.assertIn('| os/scripts | 25.0% | 1 of 4 |', text)
        self.assertIn('| nixos/scripts | 100.0% | 3 of 3 |', text)

    def test_the_least_covered_files_come_first(self):
        text = tool.summary(RUST, PYTHON)
        listed = text.split('## Most lines not reached', 1)[1]
        self.assertLess(listed.index('crates/grimoire_brain/src/a.rs'), listed.index('src/app.rs'))
        self.assertNotIn('nixos/scripts/two', listed)

    def test_before_and_after_lists_only_files_that_lost_lines(self):
        text = tool.summary(RUST, PYTHON, before=(RUST_BETTER, PYTHON))
        lost = text.split('## Lines no longer reached', 1)[1].split('\n## ', 1)[0]
        self.assertIn('crates/grimoire_brain/src/a.rs: 5 to 3 lines', lost)
        self.assertNotIn('b.rs', lost)
        self.assertNotIn('app.rs', lost)

    def test_a_file_gone_since_the_earlier_report_is_named(self):
        before = rust(**{BRAIN + 'a': (3, 6), BRAIN + 'b': (2, 4), BRAIN + 'gone': (7, 7), 'src__app': (9, 10)})
        self.assertIn('crates/grimoire_brain/src/gone.rs: 7 lines, file gone',
                      tool.summary(RUST, PYTHON, before=(before, PYTHON)))

    def test_a_file_with_no_lines_left_is_not_called_gone(self):
        now = python(os__scripts__one=(1, 4), nixos__scripts__two=(0, 0))
        text = tool.summary(RUST, now, before=(RUST, PYTHON))
        self.assertIn('nixos/scripts/two: 3 to 0 lines', text)
        self.assertNotIn('file gone', text)
        # An area with nothing to count has no percentage.
        self.assertNotIn('| nixos/scripts |', text)

    def test_a_gone_file_that_nothing_reached_is_not_a_loss(self):
        before = rust(**{BRAIN + 'a': (3, 6), BRAIN + 'b': (2, 4), BRAIN + 'gone': (0, 7), 'src__app': (9, 10)})
        self.assertIn('No file reaches fewer lines than before.', tool.summary(RUST, PYTHON, before=(before, PYTHON)))

    def test_paths_are_the_repository_s_own(self):
        report = rust(**{'src__bin__..__pdf_reader__worker': (1, 2), 'crates__src__src__lib': (3, 4)})
        self.assertEqual(tool.rust_files(report), {'src/pdf_reader/worker.rs': (1, 2), 'crates/src/src/lib.rs': (3, 4)})
        # Where the repository starts can't be told from a full path: /home/me/src/WrOS/src/app.rs.
        report['data'][0]['files'][0]['filename'] = '/home/me/src/WrOS/src/app.rs'
        with self.assertRaisesRegex(ValueError, 'full path'):
            tool.rust_files(report)

    def test_nothing_lost_is_said_plainly(self):
        self.assertIn('No file reaches fewer lines than before.', tool.summary(RUST, PYTHON, before=(RUST, PYTHON)))

    def test_an_empty_report_is_an_error_not_full_coverage(self):
        with self.assertRaisesRegex(ValueError, 'no files'):
            tool.summary(rust(), PYTHON)

    def test_the_command_names_scripts_the_report_never_saw(self):
        with tempfile.TemporaryDirectory(prefix='wros-coverage-') as tmp:
            root = Path(tmp)
            for name, data in (('rust.json', RUST), ('python.json', PYTHON)):
                (root / name).write_text(json.dumps(data), encoding='utf-8')
            done = subprocess.run([sys.executable, '-I', str(TOOL), str(root / 'rust.json'), str(root / 'python.json')],
                                  capture_output=True, text=True, encoding='utf-8', check=True)
        # A real script in this tree that the made-up report above doesn't mention.
        self.assertIn('os/scripts/wros-backup', done.stdout.split('## Python scripts not in the report', 1)[1])


if __name__ == '__main__':
    unittest.main()
