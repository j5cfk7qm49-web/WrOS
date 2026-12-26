#!/usr/bin/env python3
"""Run every Python test in os/tests for the NixOS build.

A new test file runs by default. A skipped test fails the run, so a missing tool
is never mistaken for a pass.

Usage: python3 tools/nix-python-suite.py
"""
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TESTS = ROOT / 'os/tests'


def flatten(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from flatten(item)
        else:
            yield item


def main():
    sys.path.insert(0, str(TESTS))
    loaded = unittest.defaultTestLoader.discover(str(TESTS), pattern='test_*.py', top_level_dir=str(TESTS))
    tests = list(flatten(loaded))
    print(f'{len(tests)} tests', flush=True)
    # durations: the log ends with the slowest tests, so a slow one is seen when it lands.
    result = unittest.TextTestRunner(verbosity=2, durations=30).run(unittest.TestSuite(tests))
    if result.skipped:
        print(f'FAILED: {len(result.skipped)} tests skipped; provide what they need', file=sys.stderr)
        for test, why in result.skipped:
            print(f'  {test.id()}: {why}', file=sys.stderr)
        return 1
    return 0 if result.wasSuccessful() else 1


if __name__ == '__main__':
    sys.exit(main())
