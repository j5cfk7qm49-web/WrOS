"""Only the pages the app or its help names go to the laptop, and each of those does.

The rest of docs/ is for people who work on WrOS (owner's decision, RC37).
"""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
PAGE = re.compile(r'docs/([A-Z][A-Z0-9_]+[.]md)')
# Explains the licences whose notices sit beside it, so it's there without being named.
WITH_THE_NOTICES = {'CONTENT_LICENSES.md'}


def named_pages():
    """The pages a writer can be sent to: in the help, and in the app's own words."""
    named = set()
    for path in (ROOT / 'assets/help').rglob('*.md'):
        named.update(PAGE.findall(path.read_text(encoding='utf-8')))
    for folder in ('src', 'crates/grimoire-core/src', 'crates/wros-greeter/src', 'crates/wros-boot/src'):
        for path in (ROOT / folder).rglob('*.rs'):
            for line in path.read_text(encoding='utf-8').splitlines():
                if not line.lstrip().startswith('//'):
                    named.update(PAGE.findall(line))
    return named


class InstalledPages(unittest.TestCase):
    def test_the_laptop_gets_the_named_pages_and_no_others(self):
        recipe = (ROOT / 'nixos/pkgs/licenses.nix').read_text(encoding='utf-8')
        listed = re.search(r'pages = \[(.*?)\];', recipe, re.S).group(1)
        shipped = set(re.findall(r'"([^"]+)"', listed))
        self.assertIn('NATIVE_BACKUP.md', named_pages())
        self.assertEqual(shipped, named_pages() | WITH_THE_NOTICES)
        for page in shipped:
            self.assertTrue((ROOT / 'docs' / page).is_file(), page)

    def test_installation_guidance_links_work_offline(self):
        shipped = named_pages() | WITH_THE_NOTICES
        text = (ROOT / 'docs/INSTALLATION.md').read_text(encoding='utf-8')
        for link in re.findall(r'\]\(([^)#]+)', text):
            with self.subTest(link=link):
                self.assertIn(link, shipped)

    def test_recovery_and_drive_guidance_is_available_offline(self):
        shipped = named_pages() | WITH_THE_NOTICES
        for page, heading in [('INSTALLATION.md', 'Update an installed system'),
                              ('NATIVE_BACKUP.md', 'Readable copies in Google Drive')]:
            with self.subTest(page=page):
                text = (ROOT / 'docs' / page).read_text(encoding='utf-8')
                section = text.split('## ' + heading, 1)[1].split('\n## ', 1)[0]
                for link in re.findall(r'\]\(([A-Z_]+[.]md)(?:#[^)]*)?\)', section):
                    self.assertIn(link, shipped)

    def test_the_folder_the_help_names_is_linked(self):
        base = (ROOT / 'nixos/modules/base.nix').read_text(encoding='utf-8')
        self.assertRegex(base, r'pathsToLink = \[[^\]]*"/share/doc/wros"')

    def test_installed_pages_link_only_to_installed_files(self):
        recipe = (ROOT / 'nixos/pkgs/licenses.nix').read_text(encoding='utf-8')
        shipped = named_pages() | WITH_THE_NOTICES
        if 'install -m 644 docs/*licenses.json "$out/share/doc/wros/docs/"' in recipe:
            shipped.update(path.name for path in (ROOT / 'docs').glob('*licenses.json'))
        for page in named_pages() | WITH_THE_NOTICES:
            text = (ROOT / 'docs' / page).read_text(encoding='utf-8')
            for link in re.findall(r'\]\(([^)#]+)', text):
                if '://' not in link:
                    with self.subTest(page=page, link=link):
                        self.assertIn(link, shipped)


if __name__ == '__main__':
    unittest.main()
