#!/usr/bin/env python3
"""Offline, read-only structural documentation/content/notice checks. Not legal approval."""
import argparse
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT/'docs'
REQUIRED = 'README FEATURE_MATRIX ARCHITECTURE INSTALLATION LINUX_SYSTEM_INTEGRATION COLEMAK WORKSPACES KEYBOARD_SHORTCUTS WRITING_TOOLS CHALLENGE_LIBRARY CONTENT_LICENSES STORY_SPARK DAILY_CHALLENGES WRITING_CHECKS SYNC_AND_BACKUP TUTORIAL TESTING'.split()
REQUIRED_DOCS = [ROOT/'AGENTS.md', *(DOCS/(name+'.md') for name in REQUIRED)]
ERRORS = []

def check(ok, message):
    if not ok:
        ERRORS.append(message)

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

BOM_TREES = ('os/', 'tools/', '.github/', 'docs/')

def line_ending_errors(root):
    """Tracked text must be LF in the index; BOMs are refused in infrastructure trees.

    `git diff --check` only sees unstaged edits, so a committed CRLF script would
    pass it on a clean CI checkout. Paths marked -text in .gitattributes (retained
    upstream bytes) are exempt. Returns [] when git metadata is unavailable.
    """
    try:
        listing = subprocess.run(['git', '-C', str(root), 'ls-files', '--eol', '-z'],
                                 capture_output=True, check=True, timeout=120).stdout
    except (OSError, subprocess.SubprocessError):
        return []
    errors = []
    for entry in listing.split(b'\0'):
        if not entry:
            continue
        info, _, name = entry.partition(b'\t')
        fields = info.decode().split()
        path = name.decode()
        if len(fields) < 3 or '-text' in fields[2]:
            continue
        index_eol = fields[0]
        if index_eol in ('i/crlf', 'i/mixed'):
            errors.append(f'{path}: {index_eol[2:]} line endings in the index (WrOS requires LF)')
        if index_eol in ('i/lf', 'i/crlf', 'i/mixed', 'i/none') and path.startswith(BOM_TREES):
            file = Path(root)/path
            if file.is_file() and not file.is_symlink():
                with file.open('rb') as handle:
                    if handle.read(3) == b'\xef\xbb\xbf':
                        errors.append(f'{path}: UTF-8 byte-order mark')
    return errors

def load(name):
    try:
        return json.loads((DOCS/name).read_text(encoding='utf-8'))
    except (OSError, ValueError) as exc:
        ERRORS.append(f'{name}: {exc}')
        return {}

class OfflineHTML(HTMLParser):
    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        for field in ('src', 'href'):
            value = attrs.get(field, '')
            check(not value or value.startswith(('data:', '#')), f'HTML uses external resource {value!r}')
        check(tag not in ('script', 'iframe'), f'unnecessary active HTML: {tag}')

def check_reader_guidance():
    """Check published instructions against the constraints of the shipped desk."""
    def text(file):
        return ' '.join((ROOT/file).read_text(encoding='utf-8').split())

    def topic(name):
        return text(f'assets/help/{name}.md')

    check('F1' in topic('01-getting-started').split('Any other key')[0], 'welcome help key missing')
    check('the same pages' not in topic('05-notes-and-tks'), 'footnotes promise identical pages')
    history = topic('11-history-and-recovery')
    drive = history.partition('**If project sync is off**')[2].split('**Stays:**')[0]
    check('turn sync back on' in drive.lower(), 'missing deferred Drive cleanup')
    safe_copy = history.partition('If `.grimoire/recovery/`')[2].split('If the power goes')[0]
    away = history.partition("## When the project's folder goes away")[2].split('## The Trash')[0]
    check('copy your words' in safe_copy and 'copy your words' in away, 'missing recovery copy failure guidance')
    goals = topic('13-sprints-and-targets')
    clear_date = goals.partition('Clearing **Done by**')[2].split('##')[0]
    check('last saved daily target' in clear_date, 'missing saved target when clearing the date')
    check('**Today**:' in goals and '**This week**:' in goals, 'daily aim applied to weekly count')
    music = topic('17-music').partition('Settings › Music')[2]
    check('F7' in music[:250] and 'Plex' in music[:250], 'missing server player shortcut')
    compile_help = topic('18-compile')
    check('LibreOffice' in compile_help.split('## PDF')[-1], 'PDF fallback missing')
    check('changed PDF' in compile_help[:500], 'missing guidance on where WrOS keeps a changed PDF')
    check('copy the first export out of' in compile_help, 'missing way to keep both MLA exports')
    paperback = topic('19-paperback-and-epub')
    check('PDF is set in Libertinus Serif' not in paperback, 'fixed fallback font')
    check('LibreOffice' in paperback and 'Typst is missing' in paperback,
          'paperback help omits the LibreOffice fallback')
    pdf_access = text('docs/API_AND_NETWORK_USE.md')
    check('LibreOffice can make manuscript and paperback PDFs' in pdf_access,
          'network-use docs omit the paperback fallback')
    for path in ('docs/feature-status.json', 'docs/FEATURE_MATRIX.md'):
        check('LibreOffice can make manuscript and paperback PDFs' in text(path),
              f'{path} omits the paperback fallback')
    for path in ('docs/NATIVE_BACKUP.md', 'assets/help/20-sync-and-conflicts.md'):
        sync = text(path).lower()
        check(all(detail in sync for detail in ('shared version', 'different paragraphs',
                                                'automatically', 'unsaved')),
              f'{path} omits when Drive changes merge or wait')
    restore = topic('20-sync-and-conflicts')
    check('512 MiB' in restore and 'twice the size of your notes' in restore, 'wrong room for restoring notes')
    check('folder WrOS reports' in restore and 'wait for the downloads to finish' in restore,
          'missing last steps before renaming restored Commonplace')
    history_scope = topic('21-writing-sessions')
    check('whole `typst/` folder' in history_scope, 'timeline help omits writer files in the copies folder')
    sessions = history_scope.split('`b` brings')[-1]
    check('created' in sessions[:190], 'missing session restore limit')
    menus = topic('27-the-menu')
    check('complete copy of projects in the new format' in menus, 'menu help omits the complete-copy format limit')
    check('keep project sync on until Drive confirms' in menus, 'menu help omits the Drive cleanup condition')
    check('Super+1 to Super+4 or **Open a view**' not in topic('41-the-graphical-desk'), 'unavailable desk menu')
    for path in ('assets/help/41-the-graphical-desk.md',
                 'docs/superpowers/specs/2026-12-24-rc37-sway-desk-design.md'):
        layout = text(path).partition('If RC36 saves')[2].split('.')[0]
        check(all(detail in layout for detail in ('tabs', 'extra desks', 'which view was on which screen')),
              f'{path} omits what an RC36 layout save can drop')
    keys = text('docs/INPUT_OWNERSHIP.md').split('## Super')[-1]
    check('Super+Ctrl' in keys and 'Super+1' in keys, 'missing desk chords')
    check('Modifier(LeftSuper)' not in keys, 'Wayland cannot deliver a Super tap')
    check('RC_RESCUE.md' in text('docs/INSTALLATION.md'), 'rescue instructions unreachable')
    page = text('docs/keyboard-reference.html').split('<kbd>Ctrl-P</kbd>')[-1].split('</tr>')[0]
    check('desk' in page, 'printable page key missing graphical prerequisite')
    storage = text('docs/superpowers/specs/2026-12-24-rc37-book-storage-design.md')
    check('whole project lives in one checked file' not in storage, 'snapshot described as complete')
    check('changes.wros' in storage, 'save log absent from storage design')
    boxes = text('docs/superpowers/specs/2026-12-25-rc37-boxes-design.md')
    check('inline comment' in boxes.lower(), 'missing comment removal exception')
    check('WROS_SESSION=wayland' in text('README.md'), 'source build lacks page prerequisite')

    release = text('docs/RELEASE_CHECKLIST.md').partition('## Check Brain Go back')[2].split('##')[0]
    check('each newly activated format' in release and 'each operation' in release
          and 'RC36 fixture' in release and 'journal-only' in release and 'checkpoint' in release,
          'release checklist omits rollback coverage for newly activated formats')

def main():
    check_reader_guidance()
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--require-current-evidence', action='store_true', help='also reject stale-source or failed software/VM evidence')
    args=parser.parse_args()
    ERRORS.extend(line_ending_errors(ROOT))
    for path in REQUIRED_DOCS:
        check(path.is_file(), f'missing {path.name}')
    project_help = ROOT/'assets/help/26-your-projects.md'
    check(project_help.is_file() and
          project_help.read_text(encoding='utf-8').startswith('# Your projects\n'),
          'missing or mistitled help page: assets/help/26-your-projects.md')
    for path in [ROOT/'AGENTS.md', *DOCS.glob('*.md')]:
        if not path.is_file():
            continue
        text = path.read_text(encoding='utf-8')
        for target in re.findall(r'!?\[[^\]]*\]\(([^\s)]+)(?:\s+[^)]*)?\)', text):
            target = unquote(target).split('#')[0].split('?')[0]
            if target and not re.match(r'[a-zA-Z][a-zA-Z0-9+.-]*:', target):
                check((path.parent/target).exists(), f'{path.relative_to(ROOT)}: broken link {target}')
    content = load('content-licenses.json')
    for entry in content.get('bundled', []):
        file = ROOT/entry['file']
        check(file.is_file(), f'content file missing: {entry["id"]}')
        if file.is_file():
            check(digest(file) == entry.get('sha256'), f'content hash changed: {entry["id"]}; review/regenerate manifest')
        check((ROOT/entry.get('license_notice', '')).is_file(), f'license notice missing: {entry["id"]}')
    for entry in content.get('evaluated_sources', []):
        check(entry.get('bundled') is False, f'unreviewed candidate included: {entry["id"]}')
    software = load('software-licenses.json')
    check(software.get('rust_packages'), 'Rust license inventory empty')
    bundle = ROOT/software.get('rust_notice_bundle', 'MISSING')
    check(bundle.is_file(), 'retained Rust third-party notices missing')
    dictionaries = software.get('existing_dictionaries', {})
    for entry in dictionaries.get('files', []):
        path = ROOT/entry['file']
        check(path.is_file() and digest(path) == entry['sha256'], f'dictionary hash changed: {entry["file"]}')
    features = load('feature-status.json').get('features', [])
    allowed = {'Existing', 'Planned', 'In progress', 'Implemented', 'Tested', 'Hardware verified', 'Blocked'}
    check(len(features) >= 60, 'feature inventory unexpectedly truncated')
    for feature in features:
        check(feature.get('status') in allowed, f'invalid feature status: {feature}')
        check(not feature.get('hardware_verified'), 'hardware claims require new identified hardware evidence/review')
        expected='| '+' | '.join(str(feature[k]).replace('|','\\|') for k in ['area','capability','status','verification','detail'])+' |'
        check(expected in (DOCS/'FEATURE_MATRIX.md').read_text(encoding='utf-8'), f'matrix differs from machine inventory: {feature["capability"]}')
    lessons = json.loads((ROOT/'crates/grimoire-core/assets/wros/tutorial.json').read_text(encoding='utf-8'))
    sequenced = isinstance(lessons, list) and 50 <= len(lessons) <= 255 and all(
        isinstance(lesson, dict) and type(lesson.get('id')) is int and lesson['id'] == expected
        for expected, lesson in enumerate(lessons, 1))
    check(sequenced,
          'tutorial must keep IDs 1–50 and number later lessons in sequence')
    if sequenced:
        check(lessons[25].get('event') == 'SpellingOpened' and lessons[39].get('event') == 'GrammarApplied',
              'historic spelling cannot be reinterpreted as new grammar evidence')
    reference = DOCS/'keyboard-reference.html'
    check(reference.is_file(), 'printable reference missing')
    if reference.is_file():
        html = reference.read_text(encoding='utf-8')
        OfflineHTML().feed(html)
        check(digest(ROOT/'assets/help/24-every-key.md') in html, 'printable keys stale; run tools/generate-keyboard-reference.py')
    if args.require_current_evidence:
        from wros_source import fingerprint
        current=fingerprint()
        results=load('evidence/test-results.json')
        vm=load('evidence/vm-boot.json')
        for label,record in [('software',results),('VM',vm)]:
            check(record.get('source_fingerprint') == current, f'{label} evidence is historical, not current source')
        check(bool(results.get('rust_suites')), 'missing Rust suite evidence')
        for suite in results.get('rust_suites',[]):
            check(suite.get('exit_code') == 0 and suite.get('failed') == 0 and suite.get('passed',0)>0, 'Rust evidence does not pass')
        python=results.get('python',{})
        check(python.get('exit_code') == 0 and python.get('failed') == 0 and python.get('skipped') == 0 and python.get('passed',0)>0, 'Python evidence missing, skipped or failing')
        check(vm.get('passed') is True, 'VM evidence did not pass')
    if ERRORS:
        print('\n'.join('ERROR: '+e for e in ERRORS), file=sys.stderr)
        return 1
    print(f'PASS: {len(REQUIRED_DOCS)} required docs, local links, {len(features)} capability rows, {len(lessons)} lessons, content/dictionary hashes, notices, offline printable reference')
    if args.require_current_evidence:
        print('PASS: software and VM evidence fingerprints match the current source; this is NOT physical hardware verification')
    print(f'RELEASE GATE: {len(software.get("missing_root_notice_files_requiring_review", []))} all-platform Rust packages lack root-level notice files; {len(software.get("selected_build", {}).get("missing_root_notice_files", []))} used by the Linux no-audio build. No legal/hardware/production clearance implied.')
    return 0

if __name__ == '__main__':
    raise SystemExit(main())
