"""The release scripts: no personal paths or secrets, and nothing runs without its settings."""
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / 'tools/release'
BASH = shutil.which('bash')
# A script's first line can't name a path with a space in it, as Git for Windows's bash has.
SHELL = '/usr/bin/bash' if ' ' in BASH else BASH
# Commands that build, sign, delete or need root: each is replaced by one that only notes its name.
WATCHED = ('nix', 'nix-build', 'nix-shell', 'nix-store', 'nix-collect-garbage', 'sudo', 'gpg', 'gpgv', 'rm', 'rsync')
SETTINGS = {
    'build.sh': ('WROS_SRC', 'WROS_BUILD_TREE', 'WROS_LOCK', 'WROS_GIT'),
    'release-build.sh': ('WROS_SRC', 'WROS_BUILD_TREE', 'WROS_LOCK', 'WROS_GIT', 'WROS_CLIENTS', 'WROS_BASELINES'),
    'qualify.sh': ('WROS_WORK', 'WROS_BUILD_TREE', 'WROS_LOCK', 'WROS_GIT', 'WROS_BASELINES', 'WROS_CLIENTS'),
    'sign-thin.sh': ('WROS_KEYS', 'WROS_GIT'),
    'channel-check.sh': ('WROS_TAGS_REPO', 'WROS_GIT', 'WROS_BASELINES'),
    'rufus-stick.sh': ('WROS_BUILD_TREE',),
    'iso-boot-check.sh': ('WROS_BUILD_TREE',),
    'iso-checks.sh': ('WROS_BUILD_TREE',),
}


# What a person sets for one run of a script. A test sets its own.
ASKED = {'ALSO', 'ALSO_PRESENT', 'CHECK', 'DST', 'EXTRA', 'HOLDS', 'LAPTOP', 'MODES', 'NAME', 'NEW', 'NIX_EXTRA', 'ONLY',
         'RC', 'REV', 'SKIP', 'SRC', 'TARGET', 'VGA', 'WITH_ISO'}


class Scripts(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix='wros-release-')
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.home = self.root / 'home'
        self.home.mkdir()
        self.noted = self.root / 'noted'
        (self.root / 'shims').mkdir()
        for name in WATCHED:
            self.shim(name, f'echo {name} >> "$NOTED"')
        self.shim('flock', '[ -z "${BUSY:-}" ]')  # Git for Windows has none
        self.path = os.pathsep.join([str(self.root / 'shims'), os.environ['PATH']])

    def bash(self, *args, cwd=None, **env):
        base = {k: v for k, v in os.environ.items() if not k.startswith(('WROS_', 'XDG_')) and k not in ASKED}
        return subprocess.run([BASH, *map(str, args)], capture_output=True, text=True, encoding='utf-8', cwd=cwd,
                              env={**base, 'HOME': self.home.as_posix(), 'PATH': self.path,
                                   'NOTED': self.noted.as_posix(), **env})

    def ran(self):
        return self.noted.read_text().split() if self.noted.exists() else []

    def shim(self, name, body):
        path = self.root / 'shims' / name
        path.write_text(f'#!{SHELL}\n{body}\n', encoding='utf-8', newline='\n')
        path.chmod(0o755)

    def tree(self, name, version='0.1.0~rc37', lock='pinned'):
        folder = self.root / name
        (folder / 'os').mkdir(parents=True)
        for file, text in (('os/VERSION', version), ('flake.lock', lock), ('flake.nix', '{}')):
            (folder / file).write_text(text + '\n', encoding='utf-8', newline='\n')
        return folder

    def mark(self, folder):
        done = self.bash('-c', f'. "{(RELEASE / "sync-src.sh").as_posix()}"; note_folder "$1"', 'bash', folder.as_posix())
        self.assertEqual((done.returncode, done.stderr), (0, ''))
        return folder


# A secret written out, quoted or not. One read from a variable is fine.
SECRET = r"""PRIVATE KEY|GOCSPX-|client_secret["']?\s*[:=]\s*["']?[\w-]"""


class ReleaseScripts(Scripts):
    def test_no_personal_paths_or_secrets(self):
        self.assertTrue(list(RELEASE.glob('*.sh')))
        for path in RELEASE.iterdir():
            text = path.read_text(encoding='utf-8')
            self.assertNotRegex(text, r'/mnt/[a-z]/Users/|[A-Za-z]:[\\/]Users[\\/]|/home/\w+', path.name)
            self.assertNotRegex(text, SECRET, path.name)
        for text in ('client_secret="abc"', "client_secret='abc'", 'client_secret=abc', '"client_secret": "abc"'):
            self.assertRegex(text, SECRET)
        for text in ('client_secret=$secret', 'client_secret="$(cat file)"', '[.client_id, .client_secret] | all'):
            self.assertNotRegex(text, SECRET)

    def test_every_flake_is_named_as_a_folder(self):
        """Without path:, Nix looks for a Git folder around the copy, and sees only the files that one tracks."""
        for script in RELEASE.glob('*.sh'):
            text = script.read_text(encoding='utf-8')
            for unnamed in (r'(?<!path:)\.#', r'--inputs-from (?!"?path:)', r'nix develop (?!.*path:)'):
                self.assertNotRegex(text, unnamed, script.name)

    def test_a_script_missing_any_setting_stops_before_doing_anything(self):
        for script, needed in SETTINGS.items():
            for missing in needed:
                have = {name: self.root.as_posix() for name in needed if name != missing}
                with self.subTest(script=script, missing=missing):
                    done = self.bash(RELEASE / script, 'one', 'two', RC='37', LAPTOP='36', NEW='37', **have)
                    self.assertNotEqual(done.returncode, 0)
                    self.assertIn(f'{missing} is not set', done.stderr)
                    self.assertEqual(self.ran(), [])
                    self.assertEqual(list(self.home.iterdir()), [])

    def test_settings_come_from_the_file_unless_the_caller_gave_one(self):
        (self.home / '.config').mkdir()
        (self.home / '.config/wros-release.env').write_text(
            '# where things are\nWROS_WORK=/from the file\nWROS_KEYS=/keys $(touch oops)\nPATH=/nowhere\n',
            encoding='utf-8', newline='\n')
        script = f'. "{(RELEASE / "settings.sh").as_posix()}" WROS_WORK WROS_KEYS; printf "%s|" "$WROS_WORK" "$WROS_KEYS"; [ "$PATH" != /nowhere ]'
        done = self.bash('-c', script)
        self.assertEqual((done.returncode, done.stdout), (0, '/from the file|/keys $(touch oops)|'), done.stderr)
        self.assertEqual(self.bash('-c', script, WROS_WORK='/mine').stdout, '/mine|/keys $(touch oops)|')

    def test_a_settings_line_is_read_as_meant_or_refused(self):
        (self.home / '.config').mkdir()
        file = self.home / '.config/wros-release.env'
        script = f'. "{(RELEASE / "settings.sh").as_posix()}" WROS_WORK; printf "%s|" "$WROS_WORK"'
        file.write_bytes(b'# saved on Windows\r\n\r\nWROS_WORK=/a=b c\r\n')
        done = self.bash('-c', script)
        self.assertEqual((done.returncode, done.stdout), (0, '/a=b c|'), done.stderr)
        for line in ('WROS_WORK = /x', ' WROS_WORK=/x', 'export WROS_WORK=/x', 'WROS_WORK="/x"', "WROS_WORK='/x'",
                     'WROS_WORK= /x', 'WROS_WORK'):
            with self.subTest(line):
                file.write_text(line + '\n', encoding='utf-8', newline='\n')
                done = self.bash('-c', script, WROS_WORK='/mine')
                self.assertNotEqual(done.returncode, 0, done.stdout)
                self.assertIn('no quotes', done.stderr)

    @unittest.skipUnless(os.name == 'posix', "Git for Windows's bash changes the paths it is given")
    def test_a_setting_can_be_named_from_the_folder_the_caller_is_in(self):
        """The scripts change folder before they use them all."""
        script = f'. "{(RELEASE / "settings.sh").as_posix()}" WROS_LOCK WROS_GIT WROS_KEYS; cd /; printf "%s|" "$WROS_LOCK" "$WROS_GIT" "$WROS_KEYS"'
        done = self.bash('-c', script, cwd=self.root, WROS_LOCK='flake.lock', WROS_GIT='git', WROS_KEYS='/keys')
        self.assertEqual((done.returncode, done.stdout), (0, f'{self.root.resolve()}/flake.lock|git|/keys|'), done.stderr)

    def test_a_build_with_nothing_to_build_is_refused(self):
        have = {name: self.root.as_posix() for name in SETTINGS['build.sh']}
        done = self.bash(RELEASE / 'build.sh', 'smoke', **have)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('usage: build.sh', done.stderr)
        self.assertEqual(self.ran(), [])

    @unittest.skipUnless(os.name == 'posix', 'needs symbolic links')
    def test_emptying_a_linked_folder_keeps_the_link(self):
        (self.root / 'shims/rm').unlink()
        folder, link = self.root / 'folder', self.root / 'link'
        (folder / 'os').mkdir(parents=True)
        (folder / '.hidden').touch()
        link.symlink_to(folder)
        self.mark(link)
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; empty_folder "$1" && folder_ok "$1"'
        for path in (link, self.root / 'new/one'):
            done = self.bash('-c', script, 'bash', path)
            self.assertEqual((done.returncode, done.stderr), (0, ''))
            self.assertEqual(list(path.iterdir()), [])
        self.assertTrue(link.is_symlink())
        self.assertEqual(list(folder.iterdir()), [])

    def test_a_build_folder_with_anything_else_in_it_is_left_alone(self):
        """Copying the source empties the build folder first, so a wrong setting must not lose work."""
        def folder(name, *files):
            for file in files:
                path = self.root / name / file
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text('ref: refs/heads/main\n' if path.name == 'HEAD' else 'mine', encoding='utf-8')
            return self.root / name
        refused = {
            'other files': folder('letters', 'draft.txt'),
            'an unpacked source archive': folder('unpacked', 'os/VERSION', 'flake.nix'),
            # Copies that someone has worked in since.
            'a worktree': self.mark(folder('worktree', 'os/VERSION', 'flake.nix', '.git')),
            'a clone': self.mark(folder('clone', 'os/VERSION', 'flake.nix', '.git/HEAD', '.git/logs/HEAD')),
            # Git can be told to keep no logs, so these have commits and nothing under .git/logs.
            'a branch': self.mark(folder('branch', 'os/VERSION', 'flake.nix', '.git/HEAD', '.git/refs/heads/main')),
            'packed branches': self.mark(folder('packed', 'os/VERSION', 'flake.nix', '.git/HEAD', '.git/packed-refs')),
            'no branch': self.mark(folder('detached', 'os/VERSION', 'flake.nix', '.git/HEAD')),
        }
        # The note is about the folder it was made for, not about whatever has its name now.
        folder('replaced', 'draft.txt')
        self.mark(self.root / 'replaced')
        (self.root / 'replaced').rename(self.root / 'moved away')
        refused['another folder of that name'] = folder('replaced', 'os/VERSION', 'flake.nix')
        (refused['no branch'] / '.git/HEAD').write_text('ab' * 20 + '\n', encoding='utf-8')
        # `git init` with no commit is what a stopped qualify.sh leaves behind.
        allowed = {
            'an earlier copy': self.mark(folder('copy', 'os/VERSION', 'flake.nix', '.git/HEAD')),
            'a copy that stopped halfway': self.mark(folder('half', 'os/VERSION')),
            'a new folder': self.root / 'not there yet',
        }
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=/nowhere work=$1; folder_ok "$work"'
        for what, path in refused.items():
            with self.subTest(what):
                done = self.bash('-c', script, 'bash', path.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is not a folder these scripts filled', done.stderr)
                for rev in ('', 'HEAD'):
                    full = script.replace('folder_ok "$work"', 'sync_src')
                    self.assertNotEqual(self.bash('-c', full, 'bash', path.as_posix(), WROS_REV=rev).returncode, 0)
                self.assertEqual(self.ran(), [])
        for what, path in allowed.items():
            with self.subTest(what):
                done = self.bash('-c', script, 'bash', path.as_posix())
                self.assertEqual((done.returncode, done.stderr), (0, ''))

    def test_a_copy_that_holds_the_source_is_not_emptied(self):
        """Somebody put the project into an earlier copy. Filling that copy would delete the project."""
        copy = self.root / 'copy'
        project = copy / 'project'
        project.mkdir(parents=True)
        (project / 'flake.nix').write_text('mine', encoding='utf-8')
        self.mark(copy)
        beside = self.root / 'copy of mine'
        beside.mkdir()
        (beside / 'flake.nix').touch()
        sources = {'inside': (project, False), 'the same': (copy, False), 'beside': (beside, True)}
        if os.name == 'posix':
            (self.root / 'link').symlink_to(project)
            sources['behind a link'] = (self.root / 'link', False)
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=$1; folder_ok "$2"'
        for what, (source, allowed) in sources.items():
            with self.subTest(what):
                done = self.bash('-c', script, 'bash', source.as_posix(), copy.as_posix())
                self.assertEqual(done.returncode == 0, allowed, done.stderr)
                if not allowed:
                    self.assertIn('holds the source', done.stderr)
        for run, env in ((('build.sh', 'x', 'y'), {'WROS_SRC': project.as_posix(), 'WROS_BUILD_TREE': copy.as_posix()}),
                         (('check.sh', 'gates'), {'SRC': project.as_posix(), 'DST': copy.as_posix()})):
            with self.subTest(run[0]):
                done = self.bash(RELEASE / run[0], *run[1:], WROS_GIT='git', WROS_LOCK='/x', **env)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('holds the source', done.stderr)
                self.assertEqual((project / 'flake.nix').read_text(encoding='utf-8'), 'mine')

    def test_a_copy_does_not_go_inside_the_source(self):
        """It would copy itself, and be in the source of the next build."""
        source = self.tree('source')
        inside = source / 'copy'
        for run, env in ((('build.sh', 'x', 'y'), {'WROS_SRC': source.as_posix(), 'WROS_BUILD_TREE': inside.as_posix()}),
                         (('check.sh', 'gates'), {'SRC': source.as_posix(), 'DST': inside.as_posix()})):
            with self.subTest(run[0]):
                done = self.bash(RELEASE / run[0], *run[1:], WROS_GIT='git', WROS_LOCK='/x', **env)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is inside the source', done.stderr)
                self.assertFalse(inside.exists())
                self.assertNotIn('rsync', self.ran())

    @unittest.skipUnless(os.name == 'posix', 'needs symbolic links')
    def test_what_a_laptop_has_is_read_before_the_build_changes_it(self):
        """`next` leads to the last system until the new one is built, and then to the new one."""
        (self.root / 'shims/rm').unlink()
        lock = (self.tree('source') / 'flake.lock').as_posix()
        for name in ('laptop', 'older', 'top/etc/wros', 'bundle', 'baselines'):
            (self.root / name).mkdir(parents=True)
        (self.root / 'top/etc/wros/google-client.json').write_text('{}', encoding='utf-8')
        (self.root / 'top/etc/wros/version').write_text('0.1.0~rc37\n', encoding='utf-8')
        (self.root / 'baselines/next').symlink_to(self.root / 'laptop')
        self.shim('git', 'case "$*" in *archive*) tar -c -C "$TREES/source" . ;; esac')
        self.shim('nix', 'case "$*" in *toplevel*) ln -sfn "$TREES/top" "$TREES/baselines/next"; echo "$TREES/top" ;; '
                         '*) echo "$TREES/bundle" ;; esac')
        self.shim('nix-shell', 'case "$*" in *"jq -r"*) echo "$TREES/top" ;; esac')
        self.shim('nix-store', 'shift; for one; do realpath "$one"; done')
        done = self.bash(RELEASE / 'release-build.sh', 'out', 'baselines/next', cwd=self.root, WROS_GIT='git',
                         TREES=self.root.as_posix(), WROS_SRC='/x', WROS_REV='1', WROS_LOCK=lock, WROS_CLIENTS=lock,
                         WROS_BUILD_TREE=(self.root / 'copy').as_posix(), ALSO_PRESENT='older',
                         WROS_BASELINES=(self.root / 'baselines').as_posix())
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        laptop, older = ((self.root / name).resolve().as_posix() for name in ('laptop', 'older'))
        self.assertEqual((self.root / 'out/baseline-paths.txt').read_text(encoding='utf-8').split(), [laptop, older])
        self.assertEqual((self.root / 'out/baseline-toplevel.txt').read_text(encoding='utf-8').strip(), laptop)

    def test_a_release_and_the_build_tree_are_never_in_one_another(self):
        """Filling the build tree for the next release would delete the last one."""
        lock = (self.tree('source') / 'flake.lock').as_posix()
        for what, out, work, said in (('a release in the tree', 'tree/release', 'tree', 'are in one another'),
                                      ('the tree in a release', 'release', 'release/tree', 'are in one another'),
                                      ('both the same', 'tree', 'tree', 'are in one another'),
                                      ('a release in the source', 'source/release', 'tree', 'is inside the source')):
            with self.subTest(what):
                done = self.bash(RELEASE / 'release-build.sh', out, '/nix/store/base', cwd=self.root, WROS_GIT='git',
                                 WROS_SRC=(self.root / 'source').as_posix(), WROS_LOCK=lock, WROS_CLIENTS=lock,
                                 WROS_BUILD_TREE=(self.root / work).as_posix(), WROS_BASELINES='/x')
                self.assertNotEqual(done.returncode, 0)
                self.assertIn(said, done.stderr)
                self.assertEqual(self.ran(), [])

    def test_a_copy_that_fails_is_not_reported_as_the_source(self):
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=/nowhere work=$1; sync_src'
        copy = self.root / 'copy'
        for name in ('os/VERSION', 'flake.nix'):
            (copy / name).parent.mkdir(parents=True, exist_ok=True)
            (copy / name).write_text('old', encoding='utf-8')
        self.mark(copy)
        self.shim('nix-shell', 'echo nix-shell >> "$NOTED"; exit 1')
        self.shim('git', 'tar -c -C "$TREES/new" .')
        self.tree('new')
        for what, rev, ran in (('emptying the folder', 'HEAD', []), ('rsync', '', ['nix-shell'])):
            with self.subTest(what):
                self.shim('rm', 'exit 1')
                if ran:  # emptying it works, so that it gets as far as the copy
                    (self.root / 'shims/rm').unlink()
                done = self.bash('-c', script, 'bash', copy.as_posix(), WROS_REV=rev, WROS_GIT='git',
                                 TREES=self.root.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertNotIn('source:', done.stdout)
                self.assertEqual(self.ran(), ran)

    def test_check_refuses_a_command_it_does_not_know(self):
        for args in (['gate'], []):
            with self.subTest(args=args):
                done = self.bash(RELEASE / 'check.sh', *args, SRC=self.root.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('usage', done.stderr)
                self.assertEqual(self.ran(), [])

    def test_check_leaves_a_folder_with_other_files_alone(self):
        """The copy deletes whatever the source doesn't have, so it may only replace an earlier copy."""
        source = self.tree('source')
        for what, folder, env in (('the usual folder', self.home / 'check-source', {}),
                                  ('a folder the caller named', self.root / 'mine', {'DST': (self.root / 'mine').as_posix()})):
            with self.subTest(what):
                folder.mkdir()
                (folder / 'draft.txt').write_text('mine', encoding='utf-8')
                done = self.bash(RELEASE / 'check.sh', 'gates', SRC=source.as_posix(), **env)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is not a folder these scripts filled', done.stderr)
                self.assertEqual(self.ran(), [])
                (folder / 'draft.txt').unlink()
                self.assertEqual(self.bash(RELEASE / 'check.sh', 'gates', SRC=source.as_posix(), **env).returncode, 0)
                self.assertIn('rsync', self.ran())
                self.noted.unlink()

    def test_the_gates_see_which_files_git_tracks(self):
        """Without that, check-wros.py skips its line-ending check and says nothing."""
        source = self.tree('source')
        (source / 'tools').mkdir()
        (source / 'tools/nix-gates.sh').write_text('cat .git/made >> "$NOTED"\n', encoding='utf-8', newline='\n')
        self.shim('rsync', 'args=("$@"); mkdir -p "${args[-1]}"; cp -r "${args[-2]}." "${args[-1]}"')
        self.shim('nix', 'while [ "$1" != -c ]; do shift; done; shift; exec "$@"')
        self.shim('git', 'case $1 in init) mkdir -p .git; echo ref: refs/heads/main > .git/HEAD; echo init > .git/made ;; add) echo "$*" >> .git/made ;; esac')
        (self.root / 'shims/rm').unlink()
        for run in ('first', 'again'):
            with self.subTest(run):
                done = self.bash(RELEASE / 'check.sh', 'gates', SRC=source.as_posix())
                self.assertEqual((done.returncode, self.ran()), (0, ['init', 'add', '-A']), done.stderr)
                self.noted.unlink()

    def test_every_rust_check_reads_the_copy(self):
        """Also when the worktree was named from the folder it is in."""
        self.tree('source')
        self.shim('nix', 'case $1 in develop) while [ "$1" != -c ]; do shift; done; shift; '
                         'exec "${@//export LD_PRELOAD/unused}" ;; esac')
        self.shim('cargo', 'echo "$1:$(basename "$PWD")" >> "$NOTED"')
        done = self.bash(RELEASE / 'check.sh', 'all', cwd=self.root, SRC='source', TARGET=self.root.as_posix())
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.ran(), ['rsync', 'fmt:check-source', 'clippy:check-source', 'test:check-source'])

    def test_the_cargo_folder_can_be_named_from_the_folder_it_is_in(self):
        self.tree('source')
        self.shim('nix', 'case $1 in develop) while [ "$1" != -c ]; do shift; done; shift; '
                         'exec "${@//export LD_PRELOAD/unused}" ;; esac')
        self.shim('cargo', '[[ $CARGO_TARGET_DIR == /* ]] && basename "$(dirname "$CARGO_TARGET_DIR")" >> "$NOTED"')
        done = self.bash(RELEASE / 'check.sh', 'all', cwd=self.root, SRC='source', TARGET='cargo target')
        self.assertEqual((done.returncode, self.ran()[1:]), (0, [self.root.name] * 3), done.stderr)

    def test_a_copy_can_be_named_from_the_folder_it_is_in(self):
        self.tree('source')
        self.shim('nix', 'for arg; do case $arg in path:*) (cd "${arg#path:}" && basename "$PWD") >> "$NOTED" ;; esac; done')
        # The same folder each time, however it's written.
        for name in ('copy', 'copy/', 'copy//', 'copy/.', 'copy/./', './copy'):
            with self.subTest(name):
                done = self.bash(RELEASE / 'check.sh', 'gates', cwd=self.root, SRC='source', DST=name)
                self.assertEqual((done.returncode, self.ran()[-1]), (0, 'copy'), done.stderr)
                (self.root / 'copy/earlier').touch()
        self.assertFalse((self.root / 'copy/.wros-copy').exists())

    @unittest.skipUnless(os.name == 'posix' and os.geteuid(), 'root can write everywhere')
    def test_a_folder_whose_note_has_no_place_says_what_to_do(self):
        shut = self.root / 'shut'
        (shut / 'copy').mkdir(parents=True)
        shut.chmod(0o555)
        self.addCleanup(shut.chmod, 0o755)
        done = self.bash('-c', f'. "{(RELEASE / "sync-src.sh").as_posix()}"; empty_folder "$1"', 'bash', shut / 'copy')
        self.assertNotEqual(done.returncode, 0)
        self.assertIn(f'nothing can be written beside {shut.resolve().as_posix()}/copy: name a folder in another place', done.stderr)

    @unittest.skipUnless(os.name == 'posix', 'needs symbolic links')
    def test_a_release_is_one_by_every_name_its_folder_has(self):
        """A copy that stopped before its first file left an empty folder, and a release then went there."""
        self.tree('source')
        release, link = self.root / 'release', self.root / 'link'
        release.mkdir()
        link.symlink_to(release)
        self.mark(release)
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; empty_folder "$1" results'
        (self.root / 'shims/rm').unlink()
        self.assertEqual(self.bash('-c', script, 'bash', link).returncode, 0)
        (release / 'signed').mkdir()
        for name in ('release', 'link'):
            with self.subTest(name):
                done = self.bash(RELEASE / 'check.sh', 'gates', cwd=self.root, SRC='source', DST=name)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is not a folder these scripts filled', done.stderr)
                self.assertTrue((release / 'signed').is_dir())

    @unittest.skipUnless(os.name == 'posix', 'needs symbolic links')
    def test_a_linked_folder_is_known_by_the_name_every_script_gives_it(self):
        self.tree('source')
        self.shim('nix', '')
        (self.root / 'on another disk').mkdir()
        (self.root / 'copy').symlink_to(self.root / 'on another disk')
        done = self.bash(RELEASE / 'check.sh', 'gates', cwd=self.root, SRC='source', DST='copy')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue((self.root / 'on another disk.wros-copy').is_file())

    def test_a_copy_for_a_build_has_no_git_left_in_it(self):
        """The gates leave one. Nix would then build only the files it knew at the time."""
        source, copy = self.tree('source'), self.tree('copy')
        (self.root / 'shims/rm').unlink()
        (copy / '.git').mkdir()
        (copy / '.git/HEAD').write_text('ref: refs/heads/main\n', encoding='utf-8', newline='\n')
        self.mark(copy)
        self.shim('nix-shell', '')
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=$FROM work=$TO; sync_src'
        done = self.bash('-c', script, FROM=source.as_posix(), TO=copy.as_posix())
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertFalse((copy / '.git').exists())
        self.assertTrue((copy / 'flake.nix').is_file())
        # One that won't go stops the build: Nix would read it.
        (copy / '.git').mkdir()
        (copy / '.git/HEAD').write_text('ref: refs/heads/main\n', encoding='utf-8', newline='\n')
        self.shim('rm', 'exit 1')
        self.assertNotEqual(self.bash('-c', script, FROM=source.as_posix(), TO=copy.as_posix()).returncode, 0)

    def test_a_folder_on_a_disk_without_birth_times_is_only_known_where_numbers_are_not_used_again(self):
        """Windows's disks never give a new folder an old one's number. Others can."""
        folder = self.tree('copy')
        script = (f'. "{(RELEASE / "sync-src.sh").as_posix()}"; '
                  '{ [ -z "$NOTE" ] || note_folder "$1"; } && folder_ok "$1"')
        for disk, known in (('v9fs', True), ('nfs', False)):
            with self.subTest(disk):
                self.shim('stat', f'case "$*" in *" -f "*) echo {disk} ;; *) echo "7 -" ;; esac')
                self.assertEqual(self.bash('-c', script, 'bash', folder, NOTE='1').returncode == 0, known)
                self.assertEqual(self.bash('-c', script, 'bash', folder, NOTE='').returncode == 0, known)

    def test_no_step_builds_anything_the_lock_does_not_name(self):
        """Without the flag, or with --no-write-lock-file, Nix only updates a stale lock in memory."""
        found = 0
        for script in sorted(RELEASE.glob('*.sh')):
            for line in script.read_text(encoding='utf-8').splitlines():
                # `--inputs-from` ("pin") only fetches a tool, by the lock of a commit that passed these steps.
                if re.search(r'\bnix (build|develop|eval) ', line) and not re.search(r'--inputs-from|\{pin\[', line):
                    found += 1
                    with self.subTest(f'{script.name}: {line.strip()}'):
                        self.assertIn(' --no-update-lock-file ', line)
        self.assertGreater(found, 8)

    def test_the_stick_gets_the_iso_s_hidden_files_too(self):
        for package, program, body in (
                ('libisoburn', 'xorriso', 'mkdir "${@: -1}/.disk" "${@: -1}/EFI"'),
                ('mtools', 'mcopy', 'for file; do basename "$file" >> "$NOTED"; done'), ('mtools', 'mdir', ''),
                ('parted', 'parted', ''), ('dosfstools', 'mkfs.fat', '')):
            path = self.root / f'tools/x-{package}-1/bin' / program
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(f'#!{SHELL}\n{body}\n', encoding='utf-8', newline='\n')
            path.chmod(0o755)
        self.shim('nix', 'printf "%s\\n" "$TREES"/tools/*')
        self.shim('truncate', 'touch "${@: -1}"')
        self.shim('dd', '')
        done = self.bash(RELEASE / 'rufus-stick.sh', 'wros.iso', (self.root / 'stick.img').as_posix(),
                         WROS_BUILD_TREE=self.root.as_posix(), TREES=self.root.as_posix(), TMPDIR=self.root.as_posix())
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertLessEqual({'.disk', 'EFI'}, set(self.ran()))

    @unittest.skipUnless(shutil.which('rsync'), 'needs rsync')
    def test_an_edit_that_keeps_the_size_and_time_is_copied(self):
        """And Cargo builds it again: it goes by the time, so only a file that changed gets a new one."""
        (self.root / 'shims/rsync').unlink()
        self.shim('nix-shell', 'exec bash -c "${@: -1}"')
        self.shim('nix', '')
        self.shim('git', '')
        sync = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=$SRC work=$DST; sync_src'
        for what, args in (('sync-src.sh', ['-c', sync]), ('check.sh', [RELEASE / 'check.sh', 'py'])):
            with self.subTest(what):
                source, copy = self.tree(f'{what}-source'), self.root / f'{what}-copy'
                for text in ('flag = 0', 'flag = 1'):
                    (source / 'flake.nix').write_text(text, encoding='utf-8')
                    for name in ('flake.nix', 'os/VERSION'):
                        os.utime(source / name, (1_000_000_000, 1_000_000_000))
                    done = self.bash(*args, SRC=source.as_posix(), DST=copy.as_posix())
                    self.assertEqual(done.returncode, 0, done.stderr)
                    self.assertEqual((copy / 'flake.nix').read_text(encoding='utf-8'), text)
                    for name in ('flake.nix', 'os/VERSION') if text == 'flag = 0' else ():
                        os.utime(copy / name, (1_000_000_000, 1_000_000_000))
                self.assertGreater((copy / 'flake.nix').stat().st_mtime, 1_000_000_000)
                self.assertEqual((copy / 'os/VERSION').stat().st_mtime, 1_000_000_000)

    def test_a_folder_name_with_a_quote_in_it_can_be_copied(self):
        source = self.tree("o'brien/source")
        copy = self.root / "o'brien/copy"
        self.shim('nix-shell', 'exec bash -c "${@: -1}"')
        self.shim('rsync', 'printf "%s\\n" "${@: -2}" > "$NOTED"')
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=$FROM work=$TO; sync_src'
        done = self.bash('-c', script, FROM=source.as_posix(), TO=copy.as_posix())
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.noted.read_text().splitlines(), [source.as_posix() + '/', copy.as_posix() + '/'])

    def test_the_update_check_takes_folder_names_with_a_quote_in_them(self):
        (self.root / 'baselines/rc36').mkdir(parents=True)
        engine = self.root / 'tag/nixos/scripts/wros_update_common.py'
        engine.parent.mkdir(parents=True)
        engine.write_text("GPGV = '/usr/bin/gpgv'\n", encoding='utf-8', newline='\n')
        (self.root / "o'brien").mkdir()
        self.shim('git', 'tar -c -C "$TREES/tag" .')
        self.shim('nix-shell', 'exec bash -c "${@: -1}"')
        self.shim('python3', 'printf "%s\\n" "$@" > "$NOTED"')
        serve = (self.root / "o'brien/signed").as_posix()
        # Git for Windows's bash would take the quote out of an argument.
        done = self.bash('-c', 'bash "$SCRIPT" "$SERVE"', SCRIPT=(RELEASE / 'channel-check.sh').as_posix(), SERVE=serve,
                         NEW='37', LAPTOP='36', WROS_TAGS_REPO='/x', WROS_GIT='git',
                         WROS_BASELINES=(self.root / 'baselines').as_posix(), TREES=self.root.as_posix(),
                         TMPDIR=(self.root / "o'brien").as_posix())
        self.assertEqual(done.returncode, 0, done.stderr)
        flag, stdin, src, work, *rest = self.noted.read_text(encoding='utf-8').splitlines()
        self.assertEqual((flag, stdin, src, rest[:3]), ('-I', '-', work + '/src', [serve, '36', '37']))
        self.assertIn("/o'brien/", work)

    @unittest.skipUnless(os.name == 'posix', 'the update engine only runs on Linux')
    def test_the_update_check_looks_at_the_firmware_of_every_laptop(self):
        """Which of it a laptop downloads depends on its devices, and this one has none of them."""
        engine = """
import json, os, types
from pathlib import Path
GPGV = '/usr/bin/gpgv'
_base = types.SimpleNamespace()
ONLINE_URL = 'http://127.0.0.1:9/'
def check_online(**_):
    return {}
def fetch_online(*, cache, **_):
    (cache / 'cache').mkdir()
    (cache / 'closure-manifest.json').write_text(os.environ['MANIFEST'])
    return {'status': 'fetched', 'version': '0.1.0~rc37', 'path': str(cache)}
"""
        tag = self.root / 'tag'
        for path in ('nixos/scripts/wros_update_common.py', 'nixos/scripts/wros-update-engine.py'):
            (tag / path).parent.mkdir(parents=True, exist_ok=True)
            (tag / path).write_text(engine, encoding='utf-8')
        (tag / 'os/config/update-trust').mkdir(parents=True)
        for name in ('wros-archive-keyring.gpg', 'update-signers'):
            (tag / 'os/config/update-trust' / name).touch()
        (self.root / 'baselines/rc36').mkdir(parents=True)
        self.shim('git', 'tar -c -C "$TREES/tag" .')
        self.shim('nix-shell', 'case "$*" in *"command -v gpgv"*) echo /x/gpgv ;; *) exec bash -c "${@: -1}" ;; esac')
        self.shim('python3', f'exec "{sys.executable}" "$@"')
        (self.root / 'shims/rm').unlink()
        archive = self.root / 'signed/firmware/cache/nar/x.nar.zst'
        archive.parent.mkdir(parents=True)
        archive.write_bytes(b'firmware')
        manifest = {'firmware_subdir': True, 'firmware': {'ath10k': {'files': [
            {'path': 'cache/nar/x.nar.zst', 'size': 8, 'sha256': hashlib.sha256(b'firmware').hexdigest()}]}}}

        def check():
            return self.bash(RELEASE / 'channel-check.sh', self.root / 'signed', NEW='37', LAPTOP='36',
                             WROS_TAGS_REPO='/x', WROS_GIT='git', WROS_BASELINES=(self.root / 'baselines').as_posix(),
                             TREES=self.root.as_posix(), TMPDIR=self.root.as_posix(), MANIFEST=json.dumps(manifest))
        done = check()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        archive.write_bytes(b'firmwarf')
        self.assertNotEqual(check().returncode, 0)
        archive.unlink()
        done = check()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('cache/nar/x.nar.zst', done.stdout)
        # Releases before the split have the signature check in the Debian engine; without one, nothing is checked.
        archive.write_bytes(b'firmware')
        (tag / 'os/scripts').mkdir()
        (tag / 'nixos/scripts/wros_update_common.py').rename(tag / 'os/scripts/wros-update-engine.py')
        self.assertEqual(check().returncode, 0)
        (tag / 'os/scripts/wros-update-engine.py').unlink()
        self.assertNotEqual(check().returncode, 0)

    @unittest.skipUnless(os.name == 'posix', 'needs symbolic links')
    def test_another_folder_behind_the_same_link_is_not_a_copy(self):
        folder, link = self.root / 'folder', self.root / 'link'
        folder.mkdir()
        (folder / 'flake.nix').touch()
        link.symlink_to(folder)
        self.mark(link)
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; folder_ok "$1"'
        self.assertEqual(self.bash('-c', script, 'bash', link).returncode, 0)
        folder.rename(self.root / 'moved away')
        folder.mkdir()
        (folder / 'draft.txt').touch()
        done = self.bash('-c', script, 'bash', link)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('is not a folder these scripts filled', done.stderr)

    def test_the_boot_check_takes_folder_names_with_a_space_or_a_comma(self):
        """QEMU splits its options at commas, and its monitor splits a command at spaces."""
        scripts = self.root / 'scripts'
        shutil.copytree(RELEASE, scripts)
        script = scripts / 'iso-boot-check.sh'
        text = script.read_text(encoding='utf-8')
        self.assertEqual(text.count("grep '^/nix/store/'"), 1)
        script.write_text(text.replace("grep '^/nix/store/'", "grep '/store/'"), encoding='utf-8', newline='\n')
        for path, body in (
                ('qemu-1/bin/qemu-system-x86_64', 'printf "%s\\n" "$@" > "$NOTED"'), ('OVMF-1/FV/OVMF.fd', ''),
                ('netpbm-1/bin/pnmtopng', 'cat "$1"'),
                ('socat-1/bin/socat', 'read -r what file _; [ "$what" != screendump ] || echo shown > "$file"')):
            tool = self.root / f'store/x-{path}'
            tool.parent.mkdir(parents=True)
            tool.write_text(f'#!{SHELL}\n{body}\n', encoding='utf-8', newline='\n')
            tool.chmod(0o755)
        self.shim('nix', 'printf "%s\\n" "$TREES"/store/*; echo "these paths will be fetched" >&2')
        self.shim('sleep', '')
        folder = self.root / 'rc 37, again'
        folder.mkdir()
        (folder / 'wros.iso').touch()
        def check(mode='uefi'):
            return self.bash(script, 'wros.iso', 'the pictures, too', cwd=folder, WROS_BUILD_TREE=self.root.as_posix(), MODES=mode,
                             TREES=self.root.as_posix())
        done = check()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(sorted(p.name for p in (folder / 'the pictures, too').glob('*.png')),
                         ['uefi-3s.png', 'uefi-40s.png', 'uefi-6s.png', 'uefi-75s.png', 'uefi-tty2.png'])
        self.assertEqual((folder / 'the pictures, too/tools.err').read_text(), 'these paths will be fetched\n')
        options = self.noted.read_text(encoding='utf-8').splitlines()
        drive = next(option for option in options if option.startswith('if=none'))
        self.assertTrue(drive.endswith('/rc 37,, again/wros.iso'), drive)
        for name in ('-monitor', '-serial'):
            self.assertNotIn('pictures', options[options.index(name) + 1])
        # The boot menu alone says nothing about the system behind it.
        self.assertEqual(check('bios').returncode, 0)
        self.assertTrue((folder / 'the pictures, too/bios-75s.png').is_file())
        # A machine that doesn't stop when told to is stopped, and the check fails.
        (self.root / 'store/x-qemu-1/bin/qemu-system-x86_64').write_text(
            f'#!{SHELL}\nwhile [ $SECONDS -lt 20 ]; do :; done\n', encoding='utf-8', newline='\n')
        done = check()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('QEMU did not stop', done.stdout)

    def test_a_release_goes_where_the_caller_said(self):
        """A path from the caller's folder, not from the build folder, which the next build empties."""
        (self.root / 'shims/rm').unlink()
        self.tree('source')
        top = self.root / 'top'
        (top / 'etc/wros').mkdir(parents=True)
        (top / 'etc/wros/google-client.json').write_text('{}', encoding='utf-8')
        (top / 'etc/wros/version').write_text('0.1.0~rc37\n', encoding='utf-8')
        bundle = self.root / 'bundle'
        bundle.mkdir()
        (bundle / 'closure-manifest.json').write_text('{}', encoding='utf-8')
        self.shim('git', 'case "$*" in *archive*) tar -c -C "$TREES/source" . ;; esac')
        self.shim('nix', 'case "$*" in *toplevel*) echo "$TREES/top" ;; *) echo "$TREES/bundle" ;; esac')
        self.shim('nix-shell', 'case "$*" in *"jq -r"*) echo "$TREES/top" ;; esac')
        self.shim('nix-store', 'echo /nix/store/x')
        lock = (self.root / 'source/flake.lock').as_posix()

        def build(out, clients=lock):
            return self.bash(RELEASE / 'release-build.sh', out, '/nix/store/base', cwd=self.root,
                             TREES=self.root.as_posix(), WROS_SRC='/x', WROS_REV='1', WROS_LOCK=lock, WROS_GIT='git',
                             WROS_CLIENTS=clients, WROS_BUILD_TREE=(self.root / 'copy').as_posix(),
                             WROS_BASELINES=(self.root / 'baselines').as_posix())
        for run in ('new', 'again'):
            with self.subTest(run):
                done = build('out here/build')
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                self.assertTrue((self.root / 'out here/build/unsigned/closure-manifest.json').is_file())
                self.assertFalse((self.root / 'copy/out here').exists())
        # A release and a copy of the source never take each other's place.
        for script, args, env in (('check.sh', ('gates',), {'SRC': 'source', 'DST': 'out here/build'}),
                                  ('release-build.sh', ('copy', '/nix/store/base'), {})):
            with self.subTest(script):
                done = self.bash(RELEASE / script, *args, cwd=self.root, TREES=self.root.as_posix(), **{
                    'WROS_SRC': '/x', 'WROS_REV': '1', 'WROS_LOCK': lock, 'WROS_GIT': 'git', 'WROS_CLIENTS': lock,
                    'WROS_BUILD_TREE': (self.root / 'copy').as_posix(), 'WROS_BASELINES': '/x', **env})
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is not a folder these scripts filled', done.stderr)
                self.assertTrue((self.root / 'out here/build/unsigned/closure-manifest.json').is_file())
                self.assertTrue((self.root / 'copy/os/VERSION').is_file())
        # Cleaning up between the build and the release must not take the system that was built.
        self.shim('nix', 'case "$*" in *toplevel*) echo "$*" > "$TREES/how"; echo "$TREES/top" ;; *) echo "$TREES/bundle" ;; esac')
        done = build('out here/build')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn(f"--out-link {(self.root / 'baselines').as_posix()}/next ", (self.root / 'how').read_text(encoding='utf-8'))
        # Someone changes the client file between the builds: they must all still see the same one.
        clients = self.root / 'clients'
        clients.write_text('first', encoding='utf-8')
        self.shim('nix', 'cat "$WROS_GOOGLE_CLIENTS" >> "$TREES/seen"; echo >> "$TREES/seen"; echo "$WROS_GOOGLE_CLIENTS" > "$TREES/where"; '
                         'stat -c %a "$WROS_GOOGLE_CLIENTS" > "$TREES/mode"; echo other > "$TREES/clients"; '
                         'case "$*" in *toplevel*) echo "$TREES/top" ;; *) echo "$TREES/bundle" ;; esac')
        done = build('out here/build', clients.as_posix())
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual((self.root / 'seen').read_text(encoding='utf-8').split(), ['first', 'first'])
        if os.name == 'posix':
            self.assertEqual((self.root / 'mode').read_text(encoding='utf-8').strip(), '600')
            self.assertFalse(Path((self.root / 'where').read_text(encoding='utf-8').strip()).exists())
        # What passed before no longer counts, even if this build fails before it replaces anything.
        self.shim('nix', 'exit 1')
        for clients in (lock, '/not/there'):
            (self.root / 'out here/build/qualified.sha256').touch()
            self.assertNotEqual(build('out here/build', clients).returncode, 0)
            self.assertFalse((self.root / 'out here/build/qualified.sha256').exists(), clients)
        self.assertTrue((self.root / 'out here/build/unsigned/closure-manifest.json').is_file())
        # A folder with anything else in it is refused before the long build, not after it.
        (self.root / 'letters').mkdir()
        (self.root / 'letters/draft.txt').write_text('mine', encoding='utf-8')
        self.shim('nix', 'echo nix >> "$NOTED"')
        done = build('letters')
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('is not a folder these scripts filled', done.stderr)
        self.assertEqual(self.ran(), [])
        self.assertTrue((self.root / 'letters/draft.txt').is_file())

    def test_nothing_as_large_as_the_limit_is_hosted(self):
        """docs/RELEASE_CHECKLIST.md: smaller than 95,000,000 bytes. `find` rounds sizes given in M."""
        line = next(line for line in (RELEASE / 'sign-thin.sh').read_text(encoding='utf-8').splitlines()
                    if line.startswith('big='))
        hosted = self.root / 'nixos-updates'
        hosted.mkdir()
        for size, found in ((94_999_999, False), (95_000_000, True), (96_000_000, True)):
            with self.subTest(size):
                with open(hosted / 'package.nar.xz', 'wb') as file:
                    file.truncate(size)
                done = self.bash('-c', f'check=$1; {line}; echo "$big"', 'bash', self.root.as_posix())
                self.assertEqual('package.nar.xz' in done.stdout, found)

    def test_one_release_script_runs_at_a_time(self):
        """They share the build tree, the USB stick image and the release's folder."""
        settings = {name: '/x' for names in SETTINGS.values() for name in names}
        for name, args in (('build.sh', ('n', 'x')), ('release-build.sh', ('out', '/x')),
                           ('iso-checks.sh', ('/x', 'out')), ('qualify.sh', ()), ('nix-cleanup.sh', ()),
                           ('check.sh', ('gates',)), ('rufus-stick.sh', ('iso', 'img')),
                           ('iso-boot-check.sh', ('iso', 'out')), ('channel-check.sh', ('signed',))):
            with self.subTest(name):
                done = self.bash(RELEASE / name, *args, cwd=self.root, BUSY='1', RC='37', LAPTOP='36', NEW='37', SRC='/x',
                                 **settings)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('another release script is running', done.stderr)
                self.assertEqual(self.ran(), [])
        # Looking at the live update site shares nothing with them.
        done = self.bash(RELEASE / 'channel-check.sh', BUSY='1', LAPTOP='36', NEW='37', **settings)
        self.assertNotIn('another release script', done.stderr)
        # A script started by another one works under that one's lock.
        outer = 'set -e; . "$1"; one_at_a_time; export BUSY=1; bash -c "$INNER" bash "$1"'
        for lost, code in (('', 0), ('unset WROS_RELEASE_LOCKED; ', 1)):
            done = self.bash('-c', outer, 'bash', (RELEASE / 'settings.sh').as_posix(),
                             INNER=f'set -e; . "$1"; {lost}one_at_a_time; echo in')
            self.assertEqual((done.returncode, done.stdout), (code, '' if lost else 'in\n'), done.stderr)
            self.assertEqual(done.stderr, 'another release script is running\n' if lost else '')

    def test_steps_shows_the_driver_s_lines(self):
        logs = self.home / 'build-n'
        logs.mkdir()
        name = 'vm-test-run-wros-wayland-greeter> '
        (logs / 'greeter_.log').write_text(''.join(line + '\n' for line in (
            'building something',
            name + '\x1b[1m[0.01s] installer: starting vm\x1b[0m',
            name + '[0.53s] wayland: waiting for unit greetd.service',
            name + '[0.60s] wayland # [    0.000000] Linux version',
            name + '[9.10s] !!! Test "sign in" failed',
            name + 'machine: an older driver, with no time',
        )), encoding='utf-8', newline='\n')
        done = self.bash(RELEASE / 'steps.sh', 'n', 'greeter')
        self.assertEqual(done.stdout.splitlines(), [
            '[0.01s] installer: starting vm', '[0.53s] wayland: waiting for unit greetd.service',
            '[9.10s] !!! Test "sign in" failed', 'machine: an older driver, with no time'], done.stderr)

    def test_space_says_when_it_cannot_ask_the_store(self):
        self.shim('nix-store', 'echo "finding garbage collector roots..." >&2; printf "/nix/store/a\\n/nix/store/b\\n"')
        self.assertIn('2 dead paths', self.bash(RELEASE / 'space.sh').stdout)
        self.shim('nix-store', 'echo "error: cannot connect to the daemon" >&2; exit 1')
        done = self.bash(RELEASE / 'space.sh')
        self.assertIn('cannot connect to the daemon', done.stdout)
        self.assertNotIn('dead paths', done.stdout)

    def test_cleanup_refuses_while_any_build_runs_and_reports_a_failure(self):
        self.shim('pgrep', 'grep -Eq -- "$2" "$RUNNING"')
        self.shim('sudo', 'exec "$@"')
        self.shim('fstrim', ':')
        self.shim('find', ':')
        self.shim('du', 'echo 1G x')
        running = self.root / 'running'
        for line in ('nix build --impure .#wros-iso --no-link', '/nix/store/x-nix/bin/nix build --no-link /src#a',
                     'nix develop -c bash', '/nix/store/y/bin/qemu-system-x86_64 -m 2048',
                     # Between two builds, only the script that starts them is running.
                     'bash tools/release/release-build.sh /out /nix/store/base', 'bash qualify.sh',
                     'bash sign-thin.sh /out /src', 'bash /x/iso-checks.sh /nix/store/iso /out', 'nix-shell -p jq --run jq'):
            running.write_text(line + '\n', encoding='utf-8')
            with self.subTest(line):
                done = self.bash(RELEASE / 'nix-cleanup.sh', RUNNING=running.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertEqual(self.ran(), [])
        running.write_text('/nix/store/x-nix/bin/nix-daemon --daemon\n', encoding='utf-8')
        done = self.bash(RELEASE / 'nix-cleanup.sh', RUNNING=running.as_posix())
        self.assertIn('nix-collect-garbage', self.ran(), done.stderr)
        self.assertEqual(done.returncode, 0, done.stderr)
        for command in ('fstrim', 'find', 'nix-collect-garbage'):
            with self.subTest(fails=command):
                self.shim(command, 'exit 1')
                self.assertNotEqual(self.bash(RELEASE / 'nix-cleanup.sh', RUNNING=running.as_posix()).returncode, 0)
                self.shim(command, ':')


class Sign(Scripts):
    """sign-thin.sh with made-up git, nix, Python and GnuPG: what gets signed, and what it leaves."""
    INPUTS = ('baseline-paths.txt', 'baseline-toplevel.txt', 'qualified.txt', 'unsigned/closure-manifest.json')
    RESULT = ('signed/bundle', 'wros-nixos-updates-thin.tar', 'wros-nixos-updates-thin.tar.sha256', 'sign.log')

    def setUp(self):
        super().setUp()
        (self.root / 'shims/rm').unlink()
        self.out = self.root / 'build'
        (self.out / 'unsigned').mkdir(parents=True)
        self.bundle = self.out / 'unsigned/closure-manifest.json'
        commit = self.tree('commit', lock='the-commit-s-own')
        for name, text in (('tools/build-nixos-update-bundle.py', "GPG = 'gpg'"),
                           ('nixos/scripts/wros_update_common.py', "'/usr/bin/gpgv'"),
                           ('os/config/update-trust/update-signers', 'ABCD')):
            (commit / name).parent.mkdir(parents=True, exist_ok=True)
            (commit / name).write_text(text + '\n', encoding='utf-8', newline='\n')
        (self.root / 'keys').mkdir()
        (self.root / 'keys/update-signers').write_text('ABCD\n', encoding='utf-8', newline='\n')
        self.shim('git', 'shift 2; case $1 in rev-parse) rev=${@: -1}; [ "$rev" != gone^{commit} ] || exit 1; '
                         'echo "full-${rev%%^*}" ;; archive) echo "tools:$3" >> "$NOTED"; tar -c -C "$TREES/commit" . ;; esac')
        # The tools that run beside the key come from the commit's own pinned inputs. MEANWHILE is what
        # someone else does once the files have been checked.
        self.shim('nix', 'while [ "$1" != --inputs-from ]; do shift; done; cat "${2#path:}/flake.lock" >> "$NOTED"; '
                         'eval "${MEANWHILE:-}"; echo "$TREES/tool"')
        # As Python: gives the version, "signs" by copying the manifest, and unpacks what will be hosted.
        self.program('python3', '''case $* in
  -c*) echo 0.1.0 ;;
  *build-nixos-update-bundle.py*) echo "signing $(cat "$3/closure-manifest.json")"; mkdir "$5"; cat "$3/closure-manifest.json" > "$5/bundle"; [ -z "${SIGNING_FAILS:-}" ] ;;
  *check-bundle*) mkdir -p "$5"; echo hosted > "$5/file"; [ -z "${CHECK_FAILS:-}" ] ;;
esac''')
        self.program('gpg', '')
        self.program('gpgv', '')
        self.passed()

    def program(self, name, body):
        path = self.root / 'tool/bin' / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'#!{SHELL}\n{body}\n', encoding='utf-8', newline='\n')
        path.chmod(0o755)

    def passed(self, manifest='checked'):
        """The build as qualify.sh leaves it."""
        self.bundle.write_text(manifest, encoding='utf-8')
        for name in self.INPUTS[:2]:
            (self.out / name).write_text('/nix/store/x\n', encoding='utf-8', newline='\n')
        (self.out / 'qualified.txt').write_text('commit full-1\nchecks: only good\n', encoding='utf-8', newline='\n')
        self.list(self.INPUTS)

    def list(self, names):
        (self.out / 'qualified.sha256').write_text(''.join(
            f'{hashlib.sha256((self.out / name).read_bytes()).hexdigest()}  ./{name}\n' for name in names),
            encoding='utf-8', newline='\n')

    def sign(self, commit='1', **env):
        self.noted.unlink(missing_ok=True)
        return self.bash(RELEASE / 'sign-thin.sh', self.out.as_posix(), '/x', *([commit] if commit else []),
                         WROS_KEYS=(self.root / 'keys').as_posix(), WROS_GIT='git', TREES=self.root.as_posix(),
                         TMPDIR=self.root.as_posix(), **env)

    def result(self):
        return {name: (self.out / name).read_bytes() for name in self.RESULT if (self.out / name).is_file()}

    def assertSigned(self, done, manifest='checked'):
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual((self.out / 'signed/bundle').read_text(encoding='utf-8'), manifest)
        checked = self.bash('-c', 'sha256sum --quiet -c ./*.tar.sha256 && tar -xOf ./*.tar ./bundle', cwd=self.out)
        self.assertEqual((checked.returncode, checked.stdout), (0, manifest), checked.stderr)
        self.assertEqual({path.name for path in self.out.iterdir()},
                         {name.split('/')[0] for name in self.INPUTS + self.RESULT} | {'qualified.sha256'})

    def assertRefused(self, why, *args, **env):
        done = self.sign(*args, **env)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn(why, done.stderr)
        self.assertEqual(self.ran(), [])
        self.assertFalse((self.out / 'signed').exists())

    def test_the_named_commit_s_build_is_signed_with_that_commit_s_tools(self):
        done = self.sign()
        self.assertSigned(done)
        self.assertIn('checks: only good', done.stdout)
        self.assertEqual(self.ran()[:2], ['tools:full-1', 'the-commit-s-own'])

    def test_the_check_of_the_signed_files_uses_the_pinned_gpgv_or_stops(self):
        commit = self.root / 'commit'
        (commit / 'os/scripts').mkdir(exist_ok=True)
        # Before the split, the signature check was in the Debian engine.
        (commit / 'nixos/scripts/wros_update_common.py').rename(commit / 'os/scripts/wros-update-engine.py')
        self.assertSigned(self.sign())
        (commit / 'os/scripts/wros-update-engine.py').unlink()
        self.assertNotEqual(self.sign().returncode, 0)

    def test_anything_else_is_refused(self):
        self.assertRefused('is commit full-1, not full-2', '2')
        self.assertRefused('no commit gone', 'gone')
        self.assertRefused('usage:', '')
        self.assertRefused('another release script is running', BUSY='1')
        self.bundle.write_text('rebuilt', encoding='utf-8')
        self.assertRefused('is not what qualify.sh passed')
        (self.out / 'qualified.sha256').unlink()
        self.assertRefused('is not what qualify.sh passed')
        # Every file that gets signed has to be on the list.
        for name in self.INPUTS:
            with self.subTest(name):
                self.passed()
                self.list([other for other in self.INPUTS if other != name])
                self.assertRefused('is not what qualify.sh passed')
        self.passed()
        (self.out / 'unsigned/added later.nar.xz').write_text('new', encoding='utf-8')
        self.assertRefused('is not what qualify.sh passed')
        # The ISO isn't signed here, but it is part of the same release.
        (self.out / 'unsigned/added later.nar.xz').unlink()
        (self.out / 'wros.iso').write_text('checked', encoding='utf-8')
        self.list((*self.INPUTS, 'wros.iso'))
        (self.out / 'wros.iso').write_text('changed', encoding='utf-8')
        self.assertRefused('is not what qualify.sh passed')

    def test_only_the_key_laptops_trust_signs(self):
        trusted, own = self.root / 'commit/os/config/update-trust/update-signers', self.root / 'keys/update-signers'
        for what, theirs, ours in (('another key', 'EFGH', 'ABCD'), ('a retired key', '# ABCD\nEFGH', 'ABCD'),
                                   ('part of a key', 'ABCDEF', 'ABCD'), ('no key', 'ABCD', '# none yet')):
            with self.subTest(what):
                trusted.write_text(theirs + '\n', encoding='utf-8', newline='\n')
                own.write_text(ours + '\n', encoding='utf-8', newline='\n')
                done = self.sign()
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is not the pinned signer', done.stderr)
                self.assertFalse((self.out / 'signed').exists())
        trusted.write_text('# the old one\nEFGH\nAB CD\n', encoding='utf-8', newline='\n')
        own.write_text('# mine\nABCD\n', encoding='utf-8', newline='\n')
        self.assertSigned(self.sign())
        # As laptops read their list (load_pinned_signers).
        trusted.write_text('EFGH # the old one\n\tabcd\t# this one\n', encoding='utf-8', newline='\n')
        own.write_text('ABCD # mine\n', encoding='utf-8', newline='\n')
        self.assertSigned(self.sign())

    def test_a_file_changed_after_the_check_is_not_what_gets_signed(self):
        self.assertSigned(self.sign(MEANWHILE='echo swapped > "$TREES/build/unsigned/closure-manifest.json"'))

    def test_the_last_signed_release_stays_until_the_new_one_has_passed(self):
        self.assertSigned(self.sign())
        before = self.result()
        self.passed('newer')
        # The last two fail once everything has passed: moving the last release aside, then the new one in.
        self.shim('mv', f'''case "$*" in *"${{MV_FAILS:-nothing}}"*) [ -e "$HOME/failed" ] || {{ touch "$HOME/failed"; exit 1; }} ;; esac
exec "{Path(shutil.which('mv')).as_posix()}" "$@"''')
        for env in ({'SIGNING_FAILS': '1'}, {'CHECK_FAILS': '1'}, {'MV_FAILS': 'build/wros-nixos-updates-thin.tar '},
                    {'MV_FAILS': '.new-signed/wros-nixos-updates-thin.tar '}):
            with self.subTest(env):
                (self.home / 'failed').unlink(missing_ok=True)
                self.assertNotEqual(self.sign(**env).returncode, 0)
                self.assertEqual(self.result(), before)
        self.assertSigned(self.sign(), 'newer')

    def test_a_release_whose_replacement_was_cut_short_comes_back(self):
        """As after a power cut: the last release is half moved aside, and the new one half in place."""
        self.assertSigned(self.sign())
        before = self.result()
        aside, staged = self.out / '.old-signed', self.out / '.new-signed'
        aside.mkdir()
        staged.mkdir()
        for name in ('signed', 'wros-nixos-updates-thin.tar'):
            (self.out / name).rename(aside / name)
        (self.out / 'signed').mkdir()
        (self.out / 'signed/bundle').write_text('newer', encoding='utf-8')
        (staged / 'wros-nixos-updates-thin.tar').write_text('newer', encoding='utf-8')
        (staged / 'wros-nixos-updates-thin.tar.sha256').write_text('newer', encoding='utf-8')
        (staged / 'sign.log').write_text('newer', encoding='utf-8')
        self.assertNotEqual(self.sign(SIGNING_FAILS='1').returncode, 0)
        self.assertEqual(self.result(), before)
        # Cut short later still, with the new one all in place: that one stays.
        aside.mkdir(exist_ok=True)
        (aside / 'signed').mkdir()
        shutil.rmtree(staged, ignore_errors=True)
        self.assertNotEqual(self.sign(SIGNING_FAILS='1').returncode, 0)
        self.assertEqual(self.result(), before)
        self.assertFalse(aside.exists())


class Qualify(Scripts):
    """qualify.sh and build.sh with made-up nix and git: what lets a release be built, and what doesn't."""

    def setUp(self):
        super().setUp()
        (self.root / 'shims/rm').unlink()
        # The scripts call their neighbours, so a copy lets the release step be a note of its own.
        self.scripts = self.root / 'scripts'
        shutil.copytree(RELEASE, self.scripts)
        (self.scripts / 'release-build.sh').write_text(
            '. "$(dirname "$0")/sync-src.sh"; echo release >> "$NOTED"; empty_folder "$1" results || exit 1\n'
            'mkdir "$1/unsigned"; echo x > "$1/unsigned/closure-manifest.json"\n'
            'echo "iso store: $TREES/store"; echo DONE\n', encoding='utf-8', newline='\n')
        self.lock = self.root / 'lock'
        self.lock.write_text('pinned\n', encoding='utf-8', newline='\n')
        (self.root / 'baselines/rc36').mkdir(parents=True)
        self.tree('trees/HEAD')
        self.tree('work/rc37')
        # `archive` gives the tree of the revision asked for; HEAD's commit is "1".
        self.shim('git', r'''shift 2
rev=${@: -1}; rev=${rev%%^*}
case "$*" in
  *--short*) echo short ;;
  rev-parse*) [ "$rev" = HEAD ] && rev=1; echo "$rev" ;;
  archive*) echo "archive:$rev" >> "$NOTED"
    [ ! -e "$TREES/stop" ] || [ "$(grep -c archive: "$NOTED")" -lt 2 ] || exit 1
    case $rev in 1) rev=HEAD ;; esac
    tar -c -C "$TREES/trees/$rev" . ;;
esac''')
        self.shim('nix', '''echo "nix:$1" >> "$NOTED"
case $1 in
  eval) [ -z "${EVAL_FAILS:-}" ] || exit 1; echo '["good","bad"]' ;;
  build) case "$*" in *"${BAD_CHECK:-none}"*) exit 1 ;; esac ;;
esac''')
        self.summary = self.home / 'build-rc37q/summary.txt'

    def qualify(self, **env):
        return self.bash(self.scripts / 'qualify.sh', RC='37', TREES=self.root.as_posix(),
                         WROS_WORK=(self.root / 'work').as_posix(),
                         WROS_LOCK=self.lock.as_posix(), WROS_GIT='git', WROS_CLIENTS=self.lock.as_posix(),
                         WROS_BASELINES=(self.root / 'baselines').as_posix(), **{'LAPTOP': '36', 'ONLY': 'good',
                                                         'WROS_BUILD_TREE': (self.root / 'copy').as_posix(), **env})

    def assertStopped(self, done, *reason):
        self.assertNotEqual(done.returncode, 0, done.stdout)
        self.assertNotIn('release', self.ran())
        for text in reason:
            self.assertIn(text, done.stderr)

    def test_a_release_is_built_when_every_check_passes(self):
        done = self.qualify()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn('release', self.ran())
        build = self.root / 'work/rc37-release/build'
        passed = (build / 'qualified.sha256').read_text(encoding='utf-8')
        self.assertEqual(sorted(line.split()[1].lstrip('*') for line in passed.splitlines()),
                         ['./qualified.txt', './unsigned/closure-manifest.json'])
        # sign-thin.sh's own test of the list: a good release must pass it.
        checked = self.bash('-c', 'sha256sum --quiet -c qualified.sha256', cwd=build)
        self.assertEqual(checked.returncode, 0, checked.stderr)

    def test_a_release_build_that_fails_at_the_very_end_is_not_passed(self):
        with (self.scripts / 'release-build.sh').open('a', encoding='utf-8', newline='\n') as script:
            script.write('exit 1\n')
        done = self.qualify()
        self.assertNotEqual(done.returncode, 0, done.stdout)
        self.assertIn('the release build failed', done.stdout + done.stderr)
        self.assertFalse((self.root / 'work/rc37-release/build/qualified.sha256').exists())

    def test_a_run_that_fails_takes_back_what_passed_before(self):
        record = self.root / 'work/rc37-release/build/qualified.sha256'
        self.shim('nix-store', '[ "$1" != -qR ] || [ -e "$2" ]')
        for what, env in (('a check', {'BAD_CHECK': 'good'}), ('the baseline', {'LAPTOP': '35'}), ('the lock', {})):
            with self.subTest(what):
                self.lock.write_text('pinned\n', encoding='utf-8', newline='\n')
                done = self.qualify()
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                self.assertTrue(record.is_file())
                if what == 'the lock':
                    self.lock.write_text('another\n', encoding='utf-8', newline='\n')
                self.assertNotEqual(self.qualify(**env).returncode, 0)
                self.assertFalse(record.exists())

    def test_a_version_that_only_looks_like_the_release_s_is_refused(self):
        (self.root / 'trees/HEAD/os/VERSION').write_text('0.1+0~rc37\n', encoding='utf-8', newline='\n')
        self.assertStopped(self.qualify(), 'os/VERSION is not')

    def test_the_signer_is_told_which_checks_ran(self):
        for env, said in (({}, 'checks: only good'), ({'ONLY': ''}, 'checks: every one'),
                          ({'ONLY': '', 'SKIP': 'bad'}, 'checks: all but bad')):
            with self.subTest(said):
                self.assertEqual(self.qualify(**env).returncode, 0)
                note = (self.root / 'work/rc37-release/build/qualified.txt').read_text(encoding='utf-8')
                self.assertEqual(note.splitlines(), ['commit 1', said])

    def test_a_release_whose_iso_does_not_boot_cannot_be_signed(self):
        """Its files are there by then, so the note that they passed must not be."""
        self.assertEqual(self.qualify().returncode, 0)
        (self.scripts / 'iso-checks.sh').write_text('exit 1\n', encoding='utf-8', newline='\n')
        self.assertNotEqual(self.qualify(WITH_ISO='1').returncode, 0)
        self.assertTrue((self.root / 'work/rc37-release/build/unsigned').is_dir())
        self.assertFalse((self.root / 'work/rc37-release/build/qualified.sha256').exists())

    def test_a_missing_baseline_stops_before_the_long_build(self):
        """`readlink -f` gives a path for a link that isn't there, or whose system has been cleaned up."""
        self.shim('nix-store', '[ "$1" != -qR ] || [ -e "$2" ] || [ "$2" = /nix/store/held ]')
        for env, said in (({'LAPTOP': '34'}, 'for rc34'), ({'ALSO': '35'}, 'for 35'), ({'ALSO': '/nix/store/gone'}, 'gone')):
            with self.subTest(said):
                self.assertStopped(self.qualify(**env), said)
                self.assertEqual(self.ran(), [])
        done = self.qualify(ALSO='36 /nix/store/held')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_failed_check_stops_the_release(self):
        self.assertStopped(self.qualify(BAD_CHECK='.good'), 'a check failed')

    def test_checks_that_cannot_be_listed_stop_the_release(self):
        self.assertStopped(self.qualify(ONLY='', EVAL_FAILS='1'), 'could not list the checks')

    def test_a_release_in_the_build_tree_stops_before_the_tree_is_emptied(self):
        done = self.qualify(WROS_BUILD_TREE=(self.root / 'work/rc37-release').as_posix())
        self.assertStopped(done, 'are in one another')
        self.assertNotIn('nix:build', self.ran())

    def test_an_earlier_pass_is_not_taken_for_this_one(self):
        self.summary.parent.mkdir()
        self.summary.write_text('checks.x86_64-linux.good rc=0 1s\nDONE\n', encoding='utf-8', newline='\n')
        (self.root / 'stop').touch()  # the second copy of the source, build.sh's, fails
        self.assertStopped(self.qualify())

    def test_every_step_builds_the_commit_named_at_the_start(self):
        self.qualify()
        archived = [line for line in self.ran() if line.startswith('archive:')]
        self.assertGreater(len(archived), 1)
        self.assertEqual(set(archived), {'archive:1'})

    def test_the_version_and_lock_checked_are_the_commit_s_own(self):
        """The working tree may have moved on, or not be there yet, when an older commit is qualified."""
        self.tree('trees/older', version='0.1.0~rc36')
        self.tree('trees/unpinned', lock='another')
        self.assertStopped(self.qualify(REV='older'), 'os/VERSION')
        self.assertStopped(self.qualify(REV='unpinned'), 'flake.lock')
        for name in ('os/VERSION', 'flake.lock'):
            (self.root / 'work/rc37' / name).write_text('later', encoding='utf-8')
        done = self.qualify()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_lock_that_changes_during_the_checks_is_not_what_gets_released(self):
        """The pinned lock is usually a worktree's own file, and that worktree can move on meanwhile."""
        self.shim('nix', 'case $1 in build) cat flake.lock >> "$NOTED"; echo later > "$PINNED" ;; esac')
        step = self.scripts / 'release-build.sh'
        step.write_text('cat "$WROS_LOCK" >> "$NOTED"\n' + step.read_text(encoding='utf-8'), encoding='utf-8', newline='\n')
        done = self.qualify(PINNED=self.lock.as_posix())
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(self.lock.read_text(encoding='utf-8'), 'later\n')
        self.assertEqual([line for line in self.ran() if line in ('pinned', 'later')], ['pinned', 'pinned'])

    def test_a_script_changed_while_it_runs_finishes_as_it_started(self):
        """Bash reads a script as it goes: a longer line near its start made it run half of a later one."""
        script = self.scripts / 'qualify.sh'
        self.shim('nix', 'case $1 in build) { echo "# $(printf %300s)"; cat "$CHANGED"; } > "$CHANGED.new"\n'
                         'cat "$CHANGED.new" > "$CHANGED" ;; esac')
        done = self.qualify(CHANGED=script.as_posix())
        self.assertEqual((done.returncode, done.stderr), (0, ''), done.stdout)
        self.assertGreater(script.stat().st_size, (RELEASE / 'qualify.sh').stat().st_size)
        self.assertIn('release', self.ran())
        self.assertTrue((self.root / 'work/rc37-release/build/qualified.sha256').is_file())

    def read_whole(self, text):
        """One { } around everything: a } at the start of a line before the last one ends a function."""
        lines = [line for line in text.splitlines() if line and not line.startswith('#')]
        if lines[0][:1] != '{' or not re.fullmatch('exit.*; }', lines[-1]):
            return False
        starts = [line for line in lines[:-1] if not line[0].isspace()]
        return all(re.match(r'\w+\(\) \{', before) for before, line in zip(starts, starts[1:]) if line[0] == '}')

    def test_a_script_that_ends_its_braces_early_is_noticed(self):
        body = '#!/bin/bash\n{  # why\nset -e\nf() {\n  :\n}\necho one\n%sexit; }\n'
        self.assertTrue(self.read_whole(body % ''))
        for early in ('}\necho two\n{\n', '};\n{\n', '} 8>&-\n{\n'):
            self.assertFalse(self.read_whole(body % early), early)
        self.assertFalse(self.read_whole((body % '').replace('{  # why\n', '')))

    def test_every_script_is_read_whole_before_it_starts(self):
        for script in sorted(RELEASE.glob('*.sh')):
            text = script.read_text(encoding='utf-8')
            if 'shellcheck shell=bash' in text.splitlines()[0]:
                continue  # sourced, which reads all of it
            with self.subTest(script.name):
                self.assertTrue(self.read_whole(text))

    def test_build_says_when_something_failed(self):
        env = dict(WROS_SRC='/x', WROS_REV='1', WROS_BUILD_TREE=(self.root / 'copy').as_posix(),
                   WROS_GIT='git', TREES=self.root.as_posix())
        lock = self.lock.as_posix()
        done = self.bash(self.scripts / 'build.sh', 'n', 'good', 'bad', WROS_LOCK=lock, BAD_CHECK='bad', **env)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('good rc=0', done.stdout)
        self.assertIn('bad rc=1', done.stdout)
        self.assertEqual(self.bash(self.scripts / 'build.sh', 'n', 'good', WROS_LOCK=lock, **env).returncode, 0)
        self.noted.unlink()
        self.assertNotEqual(self.bash(self.scripts / 'build.sh', 'n', 'good', WROS_LOCK=lock + '-gone', **env).returncode, 0)
        self.assertNotIn('nix:build', self.ran())

    def test_a_list_that_could_not_be_written_whole_is_not_left(self):
        self.shim('mv', 'exit 1')
        self.assertNotEqual(self.qualify().returncode, 0)
        self.assertFalse((self.root / 'work/rc37-release/build/qualified.sha256').exists())

    @unittest.skipUnless(shutil.which('flock'), 'needs the real flock')
    def test_the_next_script_can_start_as_soon_as_a_build_ends(self):
        (self.root / 'shims/flock').unlink()
        env = dict(WROS_SRC='/x', WROS_REV='1', WROS_BUILD_TREE=(self.root / 'copy').as_posix(),
                   WROS_LOCK=self.lock.as_posix(), WROS_GIT='git', TREES=self.root.as_posix())
        # Into files: with a pipe, this would wait for whatever the first build left running.
        twice = 'for run in 1 2; do bash "$1" n good > "$HOME/$run" 2>&1 || { cat "$HOME/$run"; exit 1; }; done'
        done = self.bash('-c', twice, 'bash', (self.scripts / 'build.sh').as_posix(), **env)
        self.assertEqual((done.returncode, done.stdout), (0, ''))

    def test_iso_checks_fail_when_a_step_or_a_boot_does(self):
        iso = self.root / 'store/iso'
        iso.mkdir(parents=True)
        (iso / 'wros.iso').touch()
        (self.home / 'rufus').mkdir()
        (self.home / 'rufus/stick16.img').write_text('mine', encoding='utf-8')
        (self.scripts / 'rufus-stick.sh').write_text('echo made > "$2"; exit "${STICK:-0}"\n', encoding='utf-8', newline='\n')
        (self.scripts / 'iso-boot-check.sh').write_text(
            'echo "boot:$MODES" >> "$NOTED"; mkdir -p "$2"; echo "${SAYS:-wros login: }" > "$2/serial-$MODES.log"; exit "${BOOT:-0}"\n',
            encoding='utf-8', newline='\n')

        def run(**env):
            return self.bash(self.scripts / 'iso-checks.sh', iso.parent.as_posix(), (self.root / 'out').as_posix(),
                             WROS_BUILD_TREE=self.root.as_posix(), **env).returncode
        self.assertEqual(run(), 0)
        self.assertEqual((self.home / 'rufus/stick16.img').read_text(encoding='utf-8'), 'mine')
        self.assertEqual([p.name for p in self.home.rglob('*.img')], ['stick16.img'], 'the stick it made is still there')
        # All that a machine which stopped after the boot menu leaves behind.
        self.assertNotEqual(run(SAYS='Loading graphical boot menu...'), 0)
        self.assertNotEqual(run(SAYS='wros login: Kernel panic - not syncing: Attempted to kill init!'), 0)
        self.assertNotEqual(run(BOOT='1'), 0)
        self.noted.unlink()
        self.assertNotEqual(run(STICK='1'), 0)
        self.assertEqual(self.ran(), [])
        shutil.rmtree(self.root / 'out')
        (self.root / 'out').mkdir()
        (self.root / 'out/draft.txt').write_text('mine', encoding='utf-8')
        self.assertNotEqual(run(), 0)
        self.assertEqual(self.ran(), [])
        self.assertTrue((self.root / 'out/draft.txt').is_file())
        # A finished release is a folder these scripts filled, too.
        sync = f'. "{(self.scripts / "sync-src.sh").as_posix()}"; '
        note = self.bash('-c', sync + 'note_folder "$1" results', 'bash', (self.root / 'out').as_posix())
        self.assertEqual((note.returncode, note.stderr), (0, ''))
        self.assertNotEqual(run(), 0)
        self.assertEqual(self.ran(), [])
        self.assertTrue((self.root / 'out/draft.txt').is_file())
        # And no release takes the place of the pictures.
        shutil.rmtree(self.root / 'out')
        self.assertEqual(run(), 0)
        release = self.bash('-c', sync + 'folder_ok "$1" results', 'bash', (self.root / 'out').as_posix())
        self.assertNotEqual(release.returncode, 0)


if __name__ == '__main__':
    unittest.main()
