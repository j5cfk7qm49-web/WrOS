"""The VM test workflow: which checks a merge runs, and which names it accepts."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / '.github/workflows/nix-vm.yml').read_text(encoding='utf-8')
FLAKE = (ROOT / 'flake.nix').read_text(encoding='utf-8')
VM_CHECKS = re.findall(r'^\s*([a-z0-9-]+)\s*=\s*vmTest\s', FLAKE, re.M)
CORE = ['boot-unlock-login', 'wayland-session', 'desk-session', 'wayland-lock',
        'brain-backup', 'update-goback', 'update-apply-fails']


def step(name):
    """A step's own lines: they are indented further than its dash."""
    return re.split(r'\n(?= {0,6}\S)', WORKFLOW.split('- name: ' + name, 1)[1])[0]


def plan(requested, folder=ROOT):
    """Run the workflow's plan step as GitHub would, returning the checks its matrix gets."""
    script = textwrap.dedent(step('Turn the requested checks into a matrix').split('run: |\n', 1)[1])
    default = re.search(r'^  DEFAULT_CHECKS: >-\n((?:    .+\n)+)', WORKFLOW, re.M)
    default = default.group(1) if default else re.search(r'^  DEFAULT_CHECKS: (.+)$', WORKFLOW, re.M).group(1)
    with tempfile.TemporaryDirectory(prefix='wros-vm-plan-') as tmp:
        output = Path(tmp) / 'output'
        output.touch()
        env = {**os.environ, 'GITHUB_OUTPUT': str(output), 'REQUESTED': requested,
               'DEFAULT_CHECKS': ' '.join(default.split())}
        subprocess.run([shutil.which('bash'), '-e', '-c', script], cwd=folder, env=env,
                       capture_output=True, text=True, check=True)
        outputs = dict(line.split('=', 1) for line in output.read_text().splitlines())
    checks = json.loads(outputs['checks'])
    # The job that prepares the tests builds the same list the matrix runs.
    assert outputs['names'].split() == checks, outputs
    return checks


class VmWorkflow(unittest.TestCase):
    def test_a_merge_runs_the_core_checks(self):
        self.assertIn('branches: [development]', WORKFLOW)
        self.assertNotIn("'ci/vm-*'", WORKFLOW)
        self.assertEqual(plan(''), CORE)
        self.assertLessEqual(set(CORE), set(VM_CHECKS))

    def test_all_runs_every_vm_check(self):
        self.assertEqual(len(VM_CHECKS), len(re.findall(r'=\s*vmTest\s', FLAKE)), 'a check with a name the workflow would miss')
        self.assertGreater(len(VM_CHECKS), len(CORE))
        self.assertEqual(sorted(plan('all')), sorted(VM_CHECKS))

    def test_spaces_do_not_hide_a_check(self):
        with tempfile.TemporaryDirectory(prefix='wros-vm-flake-') as tmp:
            (Path(tmp) / 'flake.nix').write_text(textwrap.dedent("""\
                checks.${system} = {
                  a =  vmTest ./a.nix;
                  b  = vmTest ./b.nix;
                  c=vmTest	./c.nix;
                };
                """), encoding='utf-8', newline='\n')
            self.assertEqual(plan('all', tmp), ['a', 'b', 'c'])

    def test_a_named_list_runs_only_those(self):
        # initrd-stable is a check without a VM; it can be asked for by name.
        self.assertEqual(plan('import-book initrd-stable'), ['import-book', 'initrd-stable'])

    def test_an_unknown_check_is_refused_by_name(self):
        for requested in ('wayland-sesion', 'wayland-session wayland-sesion', '$(id)', '*'):
            with self.subTest(requested), self.assertRaises(subprocess.CalledProcessError) as caught:
                plan(requested)
            self.assertIn(requested.split()[-1], caught.exception.stderr)

    def test_a_blank_request_does_not_pass_with_nothing_run(self):
        with self.assertRaises(subprocess.CalledProcessError) as caught:
            plan('   ')
        self.assertIn('no checks', caught.exception.stderr)

    def test_a_newer_merge_waits_for_the_running_one(self):
        self.assertIn('cancel-in-progress: false', WORKFLOW)
        # Only runs in one group wait for each other: all merges share one, and a run by hand has its own.
        self.assertIn("group: nix-vm-${{ github.ref }}-${{ github.event_name == 'workflow_dispatch' && github.run_id || 'push' }}\n", WORKFLOW)

    def test_the_job_before_the_tests_builds_their_systems_and_no_disk_image(self):
        """A test's driver brings a disk image for each VM that boots like a laptop. Images aren't
        cached, and those of all the tests together filled the runner's disk."""
        prepare = step("Build the systems inside each requested test's VMs")
        self.assertIn('NAMES: ${{ steps.plan.outputs.names }}', prepare)
        script = textwrap.dedent(prepare.split('run: |\n', 1)[1])
        # Stands in for nix: two-vms has two VMs, no-vm has none, and broken can't be evaluated.
        nix = textwrap.dedent("""\
            nix() {
              echo "$*" >> calls
              case "$*" in
                eval*no-vm*) ;;
                eval*broken*) return 1 ;;
                eval*two-vms*) echo '/nix/store/a.drv^out /nix/store/b.drv^out' ;;
                eval*) echo '/nix/store/a.drv^out' ;;
              esac
            }
            """)

        def run(names):
            with tempfile.TemporaryDirectory(prefix='wros-vm-warm-') as tmp:
                done = subprocess.run([shutil.which('bash'), '-e', '-c', nix + script], cwd=tmp,
                                      env={**os.environ, 'NAMES': names}, capture_output=True, text=True)
                calls = (Path(tmp) / 'calls').read_text().splitlines()
            self.assertFalse([c for c in calls if 'driver' in c])
            return done.returncode, [c for c in calls if c.startswith('build')]

        # A system that two tests share is asked for once.
        self.assertEqual(run('one-vm two-vms no-vm'),
                         (0, ['build -L /nix/store/a.drv^out /nix/store/b.drv^out']))
        self.assertEqual(run('no-vm'), (0, []))
        code, built = run('one-vm broken')
        self.assertNotEqual(code, 0, "a test that can't be evaluated has to stop the run")
        self.assertEqual(built, [])


if __name__ == '__main__':
    unittest.main()
