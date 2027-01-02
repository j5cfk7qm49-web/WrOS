"""A note starts on the page of its number, wherever on the page that number is.

Typst gives a note the room under the line with its number. Asked to keep two or three
lines of a paragraph together, it then moved that line to the next page and left the note
behind. These are the real exports of made-up books, with the number at many places on a page.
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

WORDS = 'The retained source explains the archival context and preserves its original account for later review. '
KINDS = {
    'words': '',
    'quote': '> ',
    'item': '- ',
    'number': '1. ',
    'centred': '{.center} ',
    'right': '{.right} ',
    'heading': '### ',
}
BEFORE = range(12)
NOTES = (0, 1, 4, 12, 20)


def count(text):
    # Once in WORDS, never hyphenated, and in no other word. Poppler may miss the narrow
    # spaces of a justified line.
    return text.count('its')


def cases(long):
    return [(kind, before, long) for kind in KINDS for before in BEFORE]


def scene(case, name, lead):
    kind, before, long = case
    parts = [WORDS * 3] * before
    said = WORDS * (0 if kind == 'heading' else lead)
    after = '' if kind == 'heading' else WORDS * 2
    parts.append(f'{KINDS[kind]}{said}Seen BODY{name}Z[^n{name}] and {after}'.strip())
    parts += [WORDS * 3] * 4
    note = [f'NOTE{name}Z {WORDS * 3}'] + [WORDS * 3] * long + [f'LAST{name}Z {WORDS}']
    return '\n\n'.join(parts) + f'\n\n[^n{name}]: ' + '\n\n    '.join(p.strip() for p in note) + '\n'


@unittest.skipUnless(BINARY.is_file(), 'build the current binary first')
@unittest.skipUnless(shutil.which('pdftotext'), 'needs Poppler utilities')
class NotesStartOnThePageOfTheirNumber(unittest.TestCase):
    def pages(self, project, pdf):
        out = subprocess.run(['pdftotext', '-raw', str(pdf), '-'], capture_output=True,
                             encoding='utf-8', check=True, timeout=120).stdout
        return out.split('\f')

    def export(self, base, *flags):
        env = os.environ | {'HOME': str(base / 'home'), 'XDG_CONFIG_HOME': str(base / 'home/config'),
                            'XDG_CACHE_HOME': str(base / 'home/cache'), 'XDG_DATA_HOME': str(base / 'home/data')}
        result = subprocess.run([str(BINARY.resolve()), 'export', *flags, str(base / 'book')], env=env,
                                capture_output=True, encoding='utf-8', timeout=300)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return sorted((base / 'book/exports').glob('*.pdf'))

    def check(self, what, pages, sources):
        where = {}
        for number, page in enumerate(pages):
            for name in re.findall(r'(?:BODY|NOTE|LAST)\d+Z', page):
                where.setdefault(name, []).append(number)
        wrong = []
        for name, case in sources.items():
            body, note, last = (where.get(f'{k}{name}Z', []) for k in ('BODY', 'NOTE', 'LAST'))
            self.assertEqual([len(body), len(note), len(last)], [1, 1, 1], f'{what}: words of {case} are lost')
            if body != note:
                wrong.append((case, body[0] + 1, note[0] + 1))
        self.assertEqual(wrong, [], f'{what}: {len(wrong)} of {len(sources)} notes start on another page')

    def book(self, base, lead, long, meta=''):
        project = base / 'book'
        project.mkdir()
        (base / 'home').mkdir()
        (project / 'project.toml').write_text(f'title = "Notes"\nauthor = "WrOS Test Writer"\n{meta}', encoding='utf-8')
        sources, words = {}, 0
        for i, case in enumerate(cases(long)):
            name = f'{i:03}'
            text = scene(case, name, lead)
            folder = project / f'manuscript/{i + 1:03}-Chapter'
            folder.mkdir(parents=True)
            (folder / '01-Scene.md').write_text(text, encoding='utf-8')
            sources[name] = case
            words += count(text)
        return sources, words

    def test_in_the_manuscript_and_the_paperback(self):
        for lead, long in itertools.product((0, 2), NOTES):
            with self.subTest(lead=lead, long=long), tempfile.TemporaryDirectory(prefix='wros-note-pages-') as temp:
                base = Path(temp)
                sources, words = self.book(base, lead, long, '[paperback]\ndrop_cap = "yes"\n' if lead else '')
                pdfs = self.export(base, '--pdf', '--paperback')
                self.assertEqual(len(pdfs), 2, 'the manuscript and the paperback')
                for pdf in pdfs:
                    with self.subTest(pdf=pdf.stem):
                        pages = self.pages(base / 'book', pdf)
                        self.assertEqual(sum(map(count, pages)), words, 'every word is there')
                        self.check(f'{pdf.stem}, {lead} before it', pages, sources)

    def test_in_an_essay(self):
        for lead, long in itertools.product((0, 2), NOTES):
            with self.subTest(lead=lead, long=long), tempfile.TemporaryDirectory(prefix='wros-note-pages-') as temp:
                base = Path(temp)
                made = subprocess.run([str(BINARY.resolve()), 'new', '--essay', str(base / 'book')],
                                      capture_output=True, encoding='utf-8', timeout=60)
                self.assertEqual(made.returncode, 0, made.stderr)
                (base / 'home').mkdir()
                project = base / 'book'
                with (project / 'project.toml').open('a', encoding='utf-8') as settings:
                    settings.write('\n[mla]\nname = "Casey Lane"\nsurname = "Lane"\ninstructor = "Professor Gray"\n'
                                   'course = "Writing 201"\ndate = "22 November 2026"\n')
                for old in (project / 'manuscript').iterdir():
                    old.unlink()
                sources, words = {}, 0
                for i, case in enumerate(cases(long)):
                    name = f'{i:03}'
                    text = scene(case, name, lead)
                    (project / f'manuscript/{i + 1:03}-Part.md').write_text(text, encoding='utf-8')
                    sources[name] = case
                    words += count(text)
                pdf, = self.export(base, '--pdf')
                pages = self.pages(project, pdf)
                self.assertEqual(sum(map(count, pages)), words, 'every word is there')
                self.check(f'essay, {lead} before it', pages, sources)


if __name__ == '__main__':
    unittest.main()
