"""Every word of a book is in its PDF, once.

Typst can leave a part of a page out and say so only in a warning, so these read the words
back out of the real PDFs of made-up books.
"""
import itertools
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_secondary_pty import BINARY


class Words:
    """Words that are never hyphenated, each of them used once."""

    def __init__(self):
        self.said = []

    def __call__(self, count):
        new = [f'zq{len(self.said) + n:04}' for n in range(count)]
        self.said += new
        return ' '.join(new)


def scene(words, noted):
    parts = [f'Morning came late, {words(40)}{"[^one]" if noted else ""} {words(20)}.']
    parts += [words(60), f'> {words(30)}', f'- {words(20)}', f'- {words(5)}', f'1. {words(30)}',
              f'{{.center}} {words(4)}', f'{{.right}} {words(4)}', f'### {words(3)}', words(50), '* * *', words(30)]
    if noted:
        parts += [f'> {words(30)}[^two] {words(30)}', f'- {words(20)}[^three]', f'### {words(3)}[^four]', words(20)]
        for name in ('one', 'two', 'three', 'four'):
            parts.append(f'[^{name}]: {words(12)}')
    return '\n\n'.join(parts) + '\n'


@unittest.skipUnless(BINARY.is_file(), 'build the current binary first')
@unittest.skipUnless(shutil.which('pdftotext'), 'needs Poppler utilities')
class EveryWordIsPrinted(unittest.TestCase):
    def app(self, base, *args):
        env = os.environ | {'HOME': str(base / 'home'), 'XDG_CONFIG_HOME': str(base / 'home/config'),
                            'XDG_CACHE_HOME': str(base / 'home/cache'), 'XDG_DATA_HOME': str(base / 'home/data')}
        result = subprocess.run([str(BINARY.resolve()), *map(str, args)], env=env,
                                capture_output=True, encoding='utf-8', timeout=120)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def check(self, base, words, count, *flags):
        said = self.app(base, 'export', *flags, base / 'book')
        pdfs = sorted((base / 'book/exports').glob('*.pdf'))
        self.assertEqual(len(pdfs), count, said)
        for pdf in pdfs:
            with self.subTest(pdf=pdf.stem):
                text = subprocess.run(['pdftotext', '-raw', str(pdf), '-'], capture_output=True,
                                      encoding='utf-8', check=True, timeout=60).stdout
                printed = re.findall(r'zq\d{4}', text.lower())
                lost = sorted(set(words.said) - set(printed))
                self.assertEqual(lost, [], f'{len(lost)} of {len(words.said)} words are lost')
                self.assertEqual(sorted(printed), sorted(words.said), 'some are printed twice')
                self.assertRegex(text.lower(), r'm\s*orning came late')

    def test_in_the_manuscript_and_the_paperback(self):
        for noted, drop in itertools.product((False, True), ('no', 'yes')):
            with self.subTest(noted=noted, drop=drop), tempfile.TemporaryDirectory(prefix='wros-printed-') as temp:
                base, words = Path(temp), Words()
                (base / 'home').mkdir()
                (base / 'book').mkdir()
                (base / 'book/project.toml').write_text(
                    f'title = "Printed"\nauthor = "WrOS Test Writer"\n[paperback]\ndrop_cap = "{drop}"\n', encoding='utf-8')
                for n in range(3):
                    folder = base / f'book/manuscript/{n + 1:02}-Chapter'
                    folder.mkdir(parents=True)
                    (folder / '01-Scene.md').write_text(scene(words, noted and n != 1), encoding='utf-8')
                self.check(base, words, 2, '--pdf', '--paperback')

    def test_in_an_essay(self):
        for noted in (False, True):
            with self.subTest(noted=noted), tempfile.TemporaryDirectory(prefix='wros-printed-') as temp:
                base, words = Path(temp), Words()
                (base / 'home').mkdir()
                self.app(base, 'new', '--essay', base / 'book')
                with (base / 'book/project.toml').open('a', encoding='utf-8') as settings:
                    settings.write('\n[mla]\nname = "Casey Lane"\nsurname = "Lane"\ninstructor = "Professor Gray"\n'
                                   'course = "Writing 201"\ndate = "22 November 2026"\n')
                for old in (base / 'book/manuscript').iterdir():
                    old.unlink()
                (base / 'book/manuscript/01-Part.md').write_text(scene(words, noted), encoding='utf-8')
                self.check(base, words, 1, '--pdf')


if __name__ == '__main__':
    unittest.main()
