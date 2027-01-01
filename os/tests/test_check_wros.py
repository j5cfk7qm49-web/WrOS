"""Exercise the documentation gate with read-only changes to its inputs."""
from contextlib import redirect_stderr, redirect_stdout
import importlib.util
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('check_wros', ROOT / 'tools/check-wros.py')
checker = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(checker)
TUTORIAL = ROOT / 'crates/grimoire-core/assets/wros/tutorial.json'


class DocumentationGate(unittest.TestCase):
    def run_gate(self):
        checker.ERRORS.clear()
        with patch.object(sys, 'argv', ['check-wros.py']), \
             redirect_stdout(io.StringIO()) as stdout, redirect_stderr(io.StringIO()) as stderr:
            status = checker.main()
        return status, stdout.getvalue(), stderr.getvalue()

    def test_current_index_and_lesson_sequence_pass(self):
        status, stdout, stderr = self.run_gate()
        self.assertEqual(status, 0, stderr)
        count = len(json.loads(TUTORIAL.read_bytes()))
        self.assertIn(f'{count} lessons', stdout)

    def test_agents_md_holds_the_routine_and_links_resolve(self):
        agents = ROOT / 'AGENTS.md'
        self.assertTrue(agents.is_file(), 'missing AGENTS.md')
        text = agents.read_text(encoding='utf-8')
        self.assertEqual([line for line in text.splitlines() if line.startswith('## ')], [
            '## The routine for each RC',
            '## Sharing the work',
            '## Later',
        ])
        self.assertEqual([line for line in text.splitlines() if line.startswith('### ')], [
            '### At the start of an RC',
            '### For every change',
            '### At release',
            '### Clean up after the release',
        ])
        for name in ('tools/rc-upstream-report.py', 'tools/rc-nixpkgs-report.py',
                     'docs/RELEASE_CHECKLIST.md', 'docs/UPSTREAM.md', 'neon/prompts'):
            self.assertIn(name, text)
        self.assertNotIn('\u2014', text)
        self.assertIn('@AGENTS.md', (ROOT / 'CLAUDE.md').read_text(encoding='utf-8').splitlines())

        read_text = Path.read_text

        def read(path, *args, **kwargs):
            content = read_text(path, *args, **kwargs)
            return content + '\n[broken link](missing-rc-doc.md)\n' if path == agents else content

        with patch.object(Path, 'read_text', read):
            status, _, stderr = self.run_gate()
        self.assertEqual(status, 1)
        self.assertIn('AGENTS.md: broken link missing-rc-doc.md', stderr)

    def test_missing_current_document_is_rejected(self):
        is_file = Path.is_file
        removed = ROOT / 'docs/INSTALLATION.md'
        with patch.object(Path, 'is_file', lambda path: path != removed and is_file(path)):
            status, _, stderr = self.run_gate()
        self.assertEqual(status, 1)
        self.assertIn('missing INSTALLATION.md', stderr)

    def test_missing_inputs_are_reported_together_and_help_needs_no_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / 'tools/check-wros.py'
            script.parent.mkdir()
            shutil.copyfile(ROOT / 'tools/check-wros.py', script)
            command = [sys.executable, '-I', str(script)]
            help_result = subprocess.run([*command, '--help'], capture_output=True, text=True)
            result = subprocess.run(command, capture_output=True, text=True)

        self.assertEqual(help_result.returncode, 0, help_result.stderr)
        self.assertIn('--require-current-evidence', help_result.stdout)
        self.assertEqual(result.returncode, 1, result.stderr)
        for path in ('docs/INSTALLATION.md', 'docs/keyboard-reference.html',
                     'crates/grimoire-core/assets/wros/tutorial.json'):
            self.assertIn(f'ERROR: {path}:', result.stderr)
        self.assertNotIn('Traceback', result.stderr)
        self.assertNotIn('rescue instructions unreachable', result.stderr)

    def test_missing_duplicate_and_noninteger_lesson_ids_are_rejected(self):
        lessons = json.loads(TUTORIAL.read_bytes())
        read_text = Path.read_text
        for changed in (
            lessons[:9] + lessons[10:],
            lessons[:9] + [lessons[8]] + lessons[10:],
            [dict(lessons[0], id=True), *lessons[1:]],
            [dict(lessons[0], id=1.0), *lessons[1:]],
        ):
            def read(path, *args, **kwargs):
                return json.dumps(changed) if path == TUTORIAL else read_text(path, *args, **kwargs)

            with patch.object(Path, 'read_text', read):
                status, _, stderr = self.run_gate()
            self.assertEqual(status, 1)
            self.assertIn('tutorial must keep IDs 1–50', stderr)

    def test_guidance_needs_its_own_row_or_section(self):
        read = checker.read_input
        for file, marker, message in (
            ('docs/keyboard-reference.html', '<kbd>Ctrl-P</kbd>', 'printable page key'),
            ('assets/help/18-compile.md', '## PDF', 'PDF fallback missing'),
            ('assets/help/21-writing-sessions.md', '`b` brings', 'missing session restore limit'),
            ('docs/INPUT_OWNERSHIP.md', '## Super', 'missing desk chords'),
        ):
            def changed(path):
                data = read(path)
                if path == ROOT / file:
                    if file.endswith('.html'):
                        return ''.join(line for line in data.splitlines(True) if marker not in line)
                    return 'created ' + data.replace(marker, '')
                return data

            with self.subTest(file=file), patch.object(checker, 'read_input', changed):
                checker.ERRORS.clear()
                checker.check_reader_guidance()
                self.assertIn(message, str(checker.ERRORS))
