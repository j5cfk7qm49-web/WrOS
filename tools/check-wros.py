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

def read_input(path, *, binary=False):
    try:
        return path.read_bytes() if binary else path.read_text(encoding='utf-8')
    except (OSError, UnicodeError) as exc:
        ERRORS.append(f'{path.relative_to(ROOT).as_posix()}: {exc}')
        return None

def digest(path):
    data = read_input(path, binary=True)
    return hashlib.sha256(data).hexdigest() if data is not None else None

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
                try:
                    with file.open('rb') as handle:
                        if handle.read(3) == b'\xef\xbb\xbf':
                            errors.append(f'{path}: UTF-8 byte-order mark')
                except OSError as exc:
                    errors.append(f'{path}: {exc}')
    return errors

def load_json(path, fallback):
    text = read_input(path)
    if text is not None:
        try:
            return json.loads(text)
        except ValueError as exc:
            ERRORS.append(f'{path.relative_to(ROOT).as_posix()}: {exc}')
    return fallback

def load(name):
    return load_json(DOCS/name, {})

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
        raw = read_input(ROOT/file)
        return ' '.join(raw.split()) if raw is not None else None

    def topic(name):
        return text(f'assets/help/{name}.md')

    if (welcome := topic('01-getting-started')) is not None:
        check('F1' in welcome.split('Any other key')[0], 'welcome help key missing')
    if (notes := topic('05-notes-and-tks')) is not None:
        check('the same pages' not in notes, 'footnotes promise identical pages')

    if (history := topic('11-history-and-recovery')) is not None:
        drive = history.partition('**If project sync is off**')[2].split('**Stays:**')[0]
        check('turn sync back on' in drive.lower(), 'missing deferred Drive cleanup')
        safe_copy = history.partition('If `.grimoire/recovery/`')[2].split('If the power goes')[0]
        away = history.partition("## When the project's folder goes away")[2].split('## The Trash')[0]
        check('copy your words' in safe_copy and 'copy your words' in away, 'missing recovery copy failure guidance')

    if (goals := topic('13-sprints-and-targets')) is not None:
        clear_date = goals.partition('Clearing **Done by**')[2].split('##')[0]
        check('last saved daily target' in clear_date, 'missing saved target when clearing the date')
        check('**Today**:' in goals and '**This week**:' in goals, 'daily aim applied to weekly count')

    if (music := topic('17-music')) is not None:
        settings = music.partition('Settings › Music')[2][:250]
        check('F7' in settings and 'Plex' in settings, 'missing server player shortcut')

    if (compile_help := topic('18-compile')) is not None:
        check('LibreOffice' in compile_help.partition('## PDF')[2], 'PDF fallback missing')
        check('changed PDF' in compile_help[:500], 'missing guidance on where WrOS keeps a changed PDF')
        check('copy the first export out of' in compile_help, 'missing way to keep both MLA exports')

    if (paperback := topic('19-paperback-and-epub')) is not None:
        check('PDF is set in Libertinus Serif' not in paperback, 'fixed fallback font')
        check('LibreOffice' in paperback and 'Typst is missing' in paperback,
              'paperback help omits the LibreOffice fallback')

    for path in ('docs/API_AND_NETWORK_USE.md', 'docs/feature-status.json', 'docs/FEATURE_MATRIX.md'):
        if (pdf_access := text(path)) is not None:
            check('LibreOffice can make manuscript and paperback PDFs' in pdf_access,
                  f'{path} omits the paperback fallback')
    for path in ('docs/NATIVE_BACKUP.md', 'assets/help/20-sync-and-conflicts.md'):
        if (sync := text(path)) is not None:
            check(all(detail in sync.lower() for detail in ('shared version', 'different paragraphs',
                                                           'automatically', 'unsaved')),
                  f'{path} omits when Drive changes merge or wait')

    if (restore := topic('20-sync-and-conflicts')) is not None:
        check('512 MiB' in restore and 'twice the size of your notes' in restore, 'wrong room for restoring notes')
        check('folder WrOS reports' in restore and 'wait for the downloads to finish' in restore,
              'missing last steps before renaming restored Commonplace')

    if (history_scope := topic('21-writing-sessions')) is not None:
        check('whole `typst/` folder' in history_scope, 'timeline help omits writer files in the copies folder')
        sessions = history_scope.partition('`b` brings')[2]
        check('created' in sessions[:190], 'missing session restore limit')

    if (menus := topic('27-the-menu')) is not None:
        check('complete copy of projects in the new format' in menus, 'menu help omits the complete-copy format limit')
        check('keep project sync on until Drive confirms' in menus, 'menu help omits the Drive cleanup condition')

    desk_path = 'assets/help/41-the-graphical-desk.md'
    for path in (desk_path, 'docs/superpowers/specs/2026-12-24-rc37-sway-desk-design.md'):
        if (desk := text(path)) is not None:
            layout = desk.partition('If RC36 saves')[2].split('.')[0]
            check(all(detail in layout for detail in ('tabs', 'extra desks', 'which view was on which screen')),
                  f'{path} omits what an RC36 layout save can drop')
            if path == desk_path:
                check('Super+1 to Super+4 or **Open a view**' not in desk, 'unavailable desk menu')

    if (ownership := text('docs/INPUT_OWNERSHIP.md')) is not None:
        keys = ownership.partition('## Super')[2]
        check('Super+Ctrl' in keys and 'Super+1' in keys, 'missing desk chords')
        check('Modifier(LeftSuper)' not in keys, 'Wayland cannot deliver a Super tap')
        check('empty desk' in keys and 'Shift' in keys, 'missing empty desk instructions')
    if (manuscript := text('docs/MANUSCRIPT_FOOTNOTES.md')) is not None:
        check('LibreOffice' in manuscript and 'without Typst' in manuscript,
              'missing manuscript PDF fallback')
    for path in ('docs/superpowers/specs/2026-12-25-rc37-history-and-drive-copy-design.md',
                 'assets/help/20-sync-and-conflicts.md', 'assets/help/26-your-projects.md', 'CHANGELOG.md'):
        if (guide := text(path)) is not None:
            check('does not restore the timeline' in guide,
                  f'{path} omits the timeline limit on complete copies')
    if (installation := text('docs/INSTALLATION.md')) is not None:
        check('RC_RESCUE.md' in installation, 'rescue instructions unreachable')
    if (reference := text('docs/keyboard-reference.html')) is not None:
        page = reference.partition('<kbd>Ctrl-P</kbd>')[2].split('</tr>')[0]
        check('desk' in page, 'printable page key missing graphical prerequisite')
    if (storage := text('docs/superpowers/specs/2026-12-24-rc37-book-storage-design.md')) is not None:
        check('whole project lives in one checked file' not in storage, 'snapshot described as complete')
        check('changes.wros' in storage, 'save log absent from storage design')
    if (boxes := text('docs/superpowers/specs/2026-12-25-rc37-boxes-design.md')) is not None:
        check('inline comment' in boxes.lower(), 'missing comment removal exception')
    if (readme := text('README.md')) is not None:
        check('WROS_SESSION=wayland' in readme, 'source build lacks page prerequisite')

    if (checklist := text('docs/RELEASE_CHECKLIST.md')) is not None:
        release = checklist.partition('## Check Brain Go back')[2].split('##')[0]
        check('each newly activated format' in release and 'each operation' in release
              and 'RC36 fixture' in release and 'journal-only' in release and 'checkpoint' in release,
              'release checklist omits rollback coverage for newly activated formats')

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--require-current-evidence', action='store_true', help='also reject stale-source or failed software/VM evidence')
    args=parser.parse_args()
    check_reader_guidance()
    ERRORS.extend(line_ending_errors(ROOT))
    for path in REQUIRED_DOCS:
        check(path.is_file(), f'missing {path.name}')
    project_help = read_input(ROOT/'assets/help/26-your-projects.md')
    if project_help is not None:
        check(project_help.startswith('# Your projects\n'),
              'mistitled help page: assets/help/26-your-projects.md')
    for path in [ROOT/'AGENTS.md', *DOCS.glob('*.md')]:
        if not path.is_file():
            continue
        text = read_input(path)
        if text is None:
            continue
        for target in re.findall(r'!?\[[^\]]*\]\(([^\s)]+)(?:\s+[^)]*)?\)', text):
            target = unquote(target).split('#')[0].split('?')[0]
            if target and not re.match(r'[a-zA-Z][a-zA-Z0-9+.-]*:', target):
                check((path.parent/target).exists(), f'{path.relative_to(ROOT)}: broken link {target}')
    content = load('content-licenses.json')
    for entry in content.get('bundled', []):
        file = ROOT/entry['file']
        check(file.is_file(), f'content file missing: {entry["id"]}')
        if file.is_file():
            if (found := digest(file)) is not None:
                check(found == entry.get('sha256'), f'content hash changed: {entry["id"]}; review/regenerate manifest')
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
        if (found := digest(path)) is not None:
            check(found == entry['sha256'], f'dictionary hash changed: {entry["file"]}')
    features = load('feature-status.json').get('features', [])
    allowed = {'Existing', 'Planned', 'In progress', 'Implemented', 'Tested', 'Hardware verified', 'Blocked'}
    check(len(features) >= 60, 'feature inventory unexpectedly truncated')
    matrix = read_input(DOCS/'FEATURE_MATRIX.md')
    for feature in features:
        check(feature.get('status') in allowed, f'invalid feature status: {feature}')
        check(not feature.get('hardware_verified'), 'hardware claims require new identified hardware evidence/review')
        expected='| '+' | '.join(str(feature[k]).replace('|','\\|') for k in ['area','capability','status','verification','detail'])+' |'
        if matrix is not None:
            check(expected in matrix, f'matrix differs from machine inventory: {feature["capability"]}')
    lessons = load_json(ROOT/'crates/grimoire-core/assets/wros/tutorial.json', [])
    sequenced = isinstance(lessons, list) and 50 <= len(lessons) <= 255 and all(
        isinstance(lesson, dict) and type(lesson.get('id')) is int and lesson['id'] == expected
        for expected, lesson in enumerate(lessons, 1))
    check(sequenced, 'tutorial must keep IDs 1–50 and number later lessons in sequence')
    if sequenced:
        check(lessons[25].get('event') == 'SpellingOpened' and lessons[39].get('event') == 'GrammarApplied',
              'historic spelling cannot be reinterpreted as new grammar evidence')
    html = read_input(DOCS/'keyboard-reference.html')
    if html is not None:
        OfflineHTML().feed(html)
        if (keys_digest := digest(ROOT/'assets/help/24-every-key.md')) is not None:
            check(keys_digest in html, 'printable keys stale; run tools/generate-keyboard-reference.py')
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
        print('\n'.join('ERROR: '+e for e in dict.fromkeys(ERRORS)), file=sys.stderr)
        return 1
    print(f'PASS: {len(REQUIRED_DOCS)} required docs, local links, {len(features)} capability rows, {len(lessons)} lessons, content/dictionary hashes, notices, offline printable reference')
    if args.require_current_evidence:
        print('PASS: software and VM evidence fingerprints match the current source; this is NOT physical hardware verification')
    print(f'RELEASE GATE: {len(software.get("missing_root_notice_files_requiring_review", []))} all-platform Rust packages lack root-level notice files; {len(software.get("selected_build", {}).get("missing_root_notice_files", []))} used by the Linux no-audio build. No legal/hardware/production clearance implied.')
    return 0

if __name__ == '__main__':
    raise SystemExit(main())
