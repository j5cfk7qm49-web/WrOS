"""Unit tests for nixos/scripts/wros-outputs-on named output wake-up."""
import importlib.machinery
import importlib.util
import json
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'nixos/scripts/wros-outputs-on'


def load_module():
    loader = importlib.machinery.SourceFileLoader('wros_outputs_on', str(SCRIPT))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class OutputsOnTests(unittest.TestCase):
    def test_clears_the_wildcard_power_off_then_wakes_each_output_by_name(self):
        # sway 1.12 keeps `output * power off` as a stored setting: a named `power on` alone
        # leaves the DRM output dark until the wildcard setting is set back to on.
        mod = load_module()
        calls = []

        def fake_run(argv, **kwargs):
            calls.append(argv)
            if argv[1:] == ['-t', 'get_outputs']:
                payload = json.dumps([
                    {'name': 'Virtual-1', 'power': False},
                    {'name': 'eDP-1', 'power': False},
                ])
                return subprocess.CompletedProcess(argv, 0, stdout=payload, stderr='')
            return subprocess.CompletedProcess(argv, 0, stdout='', stderr='')

        rc = mod.wake_outputs(run=fake_run, swaymsg='/usr/bin/swaymsg')
        self.assertEqual(rc, 0)
        self.assertEqual(calls, [
            ['/usr/bin/swaymsg', 'output', '*', 'power', 'on'],
            ['/usr/bin/swaymsg', '-t', 'get_outputs'],
            ['/usr/bin/swaymsg', 'output', 'Virtual-1', 'power', 'on'],
            ['/usr/bin/swaymsg', 'output', 'eDP-1', 'power', 'on'],
        ])

    def test_skips_unsafe_or_missing_names_and_fails_if_none_woken(self):
        mod = load_module()
        calls = []

        def fake_run(argv, **kwargs):
            calls.append(argv)
            if argv[1:] == ['-t', 'get_outputs']:
                payload = json.dumps([
                    {'name': '*'},
                    {'name': 'eDP-1; exec id'},
                    {'name': ''},
                    {},
                ])
                return subprocess.CompletedProcess(argv, 0, stdout=payload, stderr='')
            return subprocess.CompletedProcess(argv, 0, stdout='', stderr='')

        rc = mod.wake_outputs(run=fake_run, swaymsg='/usr/bin/swaymsg')
        self.assertEqual(rc, 1)
        self.assertEqual(calls, [
            ['/usr/bin/swaymsg', 'output', '*', 'power', 'on'],
            ['/usr/bin/swaymsg', '-t', 'get_outputs'],
        ])

    def test_returns_nonzero_when_swaymsg_fails(self):
        mod = load_module()

        def fake_run(argv, **kwargs):
            if argv[1:] == ['-t', 'get_outputs']:
                return subprocess.CompletedProcess(argv, 0, stdout='[{"name":"Virtual-1"}]', stderr='')
            return subprocess.CompletedProcess(argv, 1, stdout='', stderr='')

        self.assertEqual(mod.wake_outputs(run=fake_run, swaymsg='/usr/bin/swaymsg'), 1)


if __name__ == '__main__':
    unittest.main()
