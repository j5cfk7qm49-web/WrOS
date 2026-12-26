"""Actual unprivileged binary/PTY pin controls and source custody.

No host keymaps, system services, network, real novel, or physical disks touched.
The shared harness answers only the startup terminal cursor-position query.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_secondary_pty import BINARY, TerminalProcess


def fixture(base):
    project, home = base / 'demo', base / 'home'
    home.mkdir()
    env = os.environ | {
        'HOME': str(home), 'XDG_DATA_HOME': str(home / 'data'),
        'XDG_CONFIG_HOME': str(home / 'config'),
    }
    subprocess.run(
        [str(BINARY), 'writingdeck', 'tutorial-demo', str(project)],
        env=env, capture_output=True, text=True, check=True, timeout=15,
    )
    source = project / 'notes/pin-source.md'
    source.write_text("---\ntitle: Pin Source\nunknown: 'raw: value' # unchanged\n---\n\n## Anchor\n" + ''.join(f'Original reference paragraph {i}.\n' for i in range(60)))
    primary = next(p for p in (project / 'manuscript').rglob('*.md') if 'The Brass Key' in p.read_text())
    return project, home, source, primary


def settle(terminal, condition, description):
    """rc13: moving through the pins (PageDown, Home) stays in memory and is
    written when the Pinboard is left. Leave it, wait for the file, reopen it
    on the same card."""
    terminal.send(b'\x1b')
    terminal.until(condition, description)
    terminal.send(b'\x0bPinboard\r')
    terminal.screen_shows('Pinboard ·')


@unittest.skipUnless(BINARY.is_file(), 'build the no-audio binary first')
@unittest.skipIf(os.geteuid() == 0, 'interactive writing application must not run as root')
class PinsPTY(unittest.TestCase):
    def test_a_paste_over_the_pinboard_runs_no_commands(self):
        with tempfile.TemporaryDirectory(prefix='wros-pins-pty-') as temporary:
            project, home, _, _ = fixture(Path(temporary))
            path = project / '.grimoire/writingdeck/pins.json'

            def state():
                return json.loads(path.read_text())

            terminal = TerminalProcess(project, home, 80, 24)
            try:
                terminal.shows('The Brass Key')
                terminal.send(b'\x0bPinboard\r')  # Ctrl-K, actual palette, Enter
                terminal.send(b'nPin Source\r')
                terminal.until(lambda: path.is_file() and len(state()['pins']) == 1, 'persistent first reference')
                terminal.send(b'h\x1b[6~')  # capture real heading + terminal PageDown
                settle(terminal, lambda: state()['pins'][0]['scroll'] == 3, 'anchored card scrolling')
                terminal.send(b'\x1b[H')  # actual terminal Home, not an app method
                settle(terminal, lambda: state()['pins'][0]['scroll'] == 0, 'return to unique heading anchor')
                before_paste = state()
                terminal.paste('dauJKhqfbn Commands must not run from pasted prose.')
                # Ratatui emits differential runs, not whole title words.
                # A subsequent real scroll is the processing barrier; if
                # pasted commands ran, this card/collection would change.
                terminal.send(b'\x1b[6~')
                settle(terminal, lambda: state()['pins'][0]['scroll'] == 3, 'paste ignored before next real scroll')
                after_barrier = state()
                after_barrier['pins'][0]['scroll'] = 0
                self.assertEqual(after_barrier, before_paste)
                terminal.send(b'\x1b[H')
                settle(terminal, lambda: state()['pins'][0]['scroll'] == 0, 'restore anchor after paste barrier')
                terminal.send(b'\x11')
                terminal.until(lambda: terminal.process.poll() is not None, 'normal saved quit')
                self.assertEqual(terminal.process.returncode, 0)
            finally:
                terminal.close()

    def test_corrupt_metadata_is_reported_and_never_reset_by_actual_picker(self):
        with tempfile.TemporaryDirectory(prefix='wros-pins-bad-pty-') as temporary:
            project, home, source, primary = fixture(Path(temporary))
            original_source, original_primary = source.read_bytes(), primary.read_bytes()
            path = project / '.grimoire/writingdeck/pins.json'
            path.parent.mkdir(parents=True, exist_ok=True)
            original = b'{"version":999,"future_data":"must survive"}\n'
            path.write_bytes(original)
            terminal = TerminalProcess(project, home, 80, 24)
            try:
                terminal.shows('The Brass Key')
                terminal.send(b'\x0bPinboard\r')
                terminal.shows('Pins metadata preserved')
                terminal.send(b'nPin Source\r')
                # Graceful quit is the causal processing barrier for the
                # preceding picker attempt, not a raw differential-title match.
                terminal.send(b'\x11')
                terminal.until(lambda: terminal.process.poll() is not None, 'normal quit after refused metadata overwrite')
                self.assertEqual(terminal.process.returncode, 0)
                self.assertEqual(path.read_bytes(), original)
                self.assertEqual(source.read_bytes(), original_source)
                self.assertEqual(primary.read_bytes(), original_primary)
            finally:
                terminal.close()


if __name__ == '__main__':
    unittest.main()
