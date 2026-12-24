"""The release scripts: no personal paths or secrets, and nothing runs without its settings."""
import os
from pathlib import Path
import shutil
import subprocess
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
    'release-build.sh': ('WROS_SRC', 'WROS_BUILD_TREE', 'WROS_LOCK', 'WROS_GIT', 'WROS_CLIENTS'),
    'qualify.sh': ('WROS_WORK', 'WROS_BUILD_TREE', 'WROS_LOCK', 'WROS_GIT', 'WROS_BASELINES', 'WROS_CLIENTS'),
    'sign-thin.sh': ('WROS_BUILD_TREE', 'WROS_KEYS'),
    'channel-check.sh': ('WROS_TAGS_REPO', 'WROS_GIT', 'WROS_BASELINES'),
    'rufus-stick.sh': ('WROS_BUILD_TREE',),
    'iso-boot-check.sh': ('WROS_BUILD_TREE',),
    'iso-checks.sh': ('WROS_BUILD_TREE',),
}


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
        self.path = os.pathsep.join([str(self.root / 'shims'), os.environ['PATH']])

    def bash(self, *args, **env):
        base = {k: v for k, v in os.environ.items() if not k.startswith(('WROS_', 'XDG_'))}
        return subprocess.run([BASH, *map(str, args)], capture_output=True, text=True, encoding='utf-8',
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


class ReleaseScripts(Scripts):
    def test_no_personal_paths_or_secrets(self):
        self.assertTrue(list(RELEASE.glob('*.sh')))
        for path in RELEASE.iterdir():
            text = path.read_text(encoding='utf-8')
            self.assertNotRegex(text, r'/mnt/[a-z]/Users/|[A-Za-z]:[\\/]Users[\\/]|/home/\w+', path.name)
            self.assertNotRegex(text, r'PRIVATE KEY|client_secret"?\s*[:=]\s*"', path.name)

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
            'a worktree': folder('worktree', 'os/VERSION', 'flake.nix', '.git'),
            'a clone': folder('clone', 'os/VERSION', 'flake.nix', '.git/HEAD', '.git/logs/HEAD'),
            # Git can be told to keep no logs, so these have commits and nothing under .git/logs.
            'a branch': folder('branch', 'os/VERSION', 'flake.nix', '.git/HEAD', '.git/refs/heads/main'),
            'packed branches': folder('packed', 'os/VERSION', 'flake.nix', '.git/HEAD', '.git/packed-refs'),
            'no branch': folder('detached', 'os/VERSION', 'flake.nix', '.git/HEAD'),
        }
        (refused['no branch'] / '.git/HEAD').write_text('ab' * 20 + '\n', encoding='utf-8')
        # `git init` with no commit is what a stopped qualify.sh leaves behind.
        allowed = {
            'an earlier copy': folder('copy', 'os/VERSION', 'flake.nix', '.git/HEAD'),
            'a new folder': self.root / 'not there yet',
        }
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=/nowhere work=$1; build_folder_ok'
        for what, path in refused.items():
            with self.subTest(what):
                done = self.bash('-c', script, 'bash', path.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('is not a copy WrOS made', done.stderr)
                for rev in ('', 'HEAD'):
                    full = script.replace('build_folder_ok', 'sync_src')
                    self.assertNotEqual(self.bash('-c', full, 'bash', path.as_posix(), WROS_REV=rev).returncode, 0)
                self.assertEqual(self.ran(), [])
        for what, path in allowed.items():
            with self.subTest(what):
                done = self.bash('-c', script, 'bash', path.as_posix())
                self.assertEqual((done.returncode, done.stderr), (0, ''))

    def test_a_copy_that_fails_is_not_reported_as_the_source(self):
        script = f'. "{(RELEASE / "sync-src.sh").as_posix()}"; src=/nowhere work=$1; sync_src'
        copy = self.root / 'copy'
        for name in ('os/VERSION', 'flake.nix'):
            (copy / name).parent.mkdir(parents=True, exist_ok=True)
            (copy / name).write_text('old', encoding='utf-8')
        self.shim('rm', 'exit 1')
        self.shim('nix-shell', 'exit 1')
        self.shim('git', 'tar -c -C "$TREES/new" .')
        self.tree('new')
        for what, rev in (('emptying the folder', 'HEAD'), ('rsync', '')):
            with self.subTest(what):
                done = self.bash('-c', script, 'bash', copy.as_posix(), WROS_REV=rev, WROS_GIT='git',
                                 TREES=self.root.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertNotIn('source:', done.stdout)

    def test_check_refuses_a_command_it_does_not_know(self):
        for args in (['gate'], []):
            with self.subTest(args=args):
                done = self.bash(RELEASE / 'check.sh', *args, SRC=self.root.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('usage', done.stderr)
                self.assertEqual(self.ran(), [])

    def test_cleanup_refuses_while_any_build_runs_and_reports_a_failure(self):
        self.shim('pgrep', 'grep -Eq -- "$2" "$RUNNING"')
        self.shim('sudo', 'exec "$@"')
        self.shim('fstrim', ':')
        self.shim('du', 'echo 1G x')
        running = self.root / 'running'
        for line in ('nix build --impure .#wros-iso --no-link', '/nix/store/x-nix/bin/nix build --no-link /src#a',
                     'nix develop -c bash', '/nix/store/y/bin/qemu-system-x86_64 -m 2048'):
            running.write_text(line + '\n', encoding='utf-8')
            with self.subTest(line):
                done = self.bash(RELEASE / 'nix-cleanup.sh', RUNNING=running.as_posix())
                self.assertNotEqual(done.returncode, 0)
                self.assertEqual(self.ran(), [])
        running.write_text('/nix/store/x-nix/bin/nix-daemon --daemon\n', encoding='utf-8')
        done = self.bash(RELEASE / 'nix-cleanup.sh', RUNNING=running.as_posix())
        self.assertIn('nix-collect-garbage', self.ran(), done.stderr)
        self.shim('nix-collect-garbage', 'exit 1')
        self.assertNotEqual(self.bash(RELEASE / 'nix-cleanup.sh', RUNNING=running.as_posix()).returncode, 0)


class Qualify(Scripts):
    """qualify.sh and build.sh with made-up nix and git: what lets a release be built, and what doesn't."""

    def setUp(self):
        super().setUp()
        (self.root / 'shims/rm').unlink()
        # The scripts call their neighbours, so a copy lets the release step be a note of its own.
        self.scripts = self.root / 'scripts'
        shutil.copytree(RELEASE, self.scripts)
        (self.scripts / 'release-build.sh').write_text('echo release >> "$NOTED"; echo DONE\n', encoding='utf-8', newline='\n')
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
        return self.bash(self.scripts / 'qualify.sh', RC='37', LAPTOP='36', TREES=self.root.as_posix(),
                         WROS_WORK=(self.root / 'work').as_posix(), WROS_BUILD_TREE=(self.root / 'copy').as_posix(),
                         WROS_LOCK=self.lock.as_posix(), WROS_GIT='git', WROS_CLIENTS=self.lock.as_posix(),
                         WROS_BASELINES=(self.root / 'baselines').as_posix(), **{'ONLY': 'good', **env})

    def assertStopped(self, done, *reason):
        self.assertNotEqual(done.returncode, 0, done.stdout)
        self.assertNotIn('release', self.ran())
        for text in reason:
            self.assertIn(text, done.stderr)

    def test_a_release_is_built_when_every_check_passes(self):
        done = self.qualify()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn('release', self.ran())

    def test_a_failed_check_stops_the_release(self):
        self.assertStopped(self.qualify(BAD_CHECK='.good'), 'a check failed')

    def test_checks_that_cannot_be_listed_stop_the_release(self):
        self.assertStopped(self.qualify(ONLY='', EVAL_FAILS='1'), 'could not list the checks')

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

    def test_iso_checks_fail_when_a_step_or_a_boot_does(self):
        iso = self.root / 'store/iso'
        iso.mkdir(parents=True)
        (iso / 'wros.iso').touch()
        (self.home / 'rufus').mkdir()
        (self.home / 'rufus/stick16.img').touch()  # an earlier run's stick
        (self.scripts / 'rufus-stick.sh').write_text('exit "${STICK:-0}"\n', encoding='utf-8', newline='\n')
        (self.scripts / 'iso-boot-check.sh').write_text(
            'echo "boot:$MODES" >> "$NOTED"; mkdir -p "$2"; echo "${SAYS:-login:}" > "$2/serial-$MODES.log"; exit "${BOOT:-0}"\n',
            encoding='utf-8', newline='\n')

        def run(**env):
            return self.bash(self.scripts / 'iso-checks.sh', iso.parent.as_posix(), (self.root / 'out').as_posix(),
                             WROS_BUILD_TREE=self.root.as_posix(), **env).returncode
        self.assertEqual(run(), 0)
        self.assertNotEqual(run(SAYS='Kernel panic - not syncing: Attempted to kill init!'), 0)
        self.assertNotEqual(run(BOOT='1'), 0)
        self.noted.unlink()
        self.assertNotEqual(run(STICK='1'), 0)
        self.assertEqual(self.ran(), [])


if __name__ == '__main__':
    unittest.main()
