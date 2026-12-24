"""Offline extraction tests. Never invoke a real engine."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import run_bakeoff as runner


class OutputSafety(unittest.TestCase):
    def test_only_never_replaces_transcript(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            fixtures = root / "pdfium"
            fixtures.mkdir()
            reference = fixtures / "sample.txt"
            reference.write_text("original")
            (fixtures / "sample.pdf").write_bytes(b"pdf")
            out = root / "out"
            out.mkdir(mode=0o700)

            def extract(*args, **kwargs):
                args[-1].write_text("different")
                return dict(median_us=1, peak_rss_kib=2, box_count=0)

            def run(stem, directory=out):
                with patch("sys.argv", ["bench", "--fixtures", str(fixtures), "--only",
                                        stem, "--out", str(directory)]):
                    runner.main()

            with patch.object(runner, "run_rust_engine", side_effect=extract) as engine, \
                    patch.object(runner, "run_pdftotext", side_effect=extract), \
                    patch.object(runner, "run_pdfium_cold", side_effect=extract):
                for stem in (str(fixtures / "sample"), "../sample", "a/b", "", ".", ".."):
                    with self.assertRaises(SystemExit):
                        run(stem)
                with self.assertRaises(SystemExit):
                    run("sample", root)
                cold = out / "pdfium_chars_cold"
                cold.symlink_to(fixtures, target_is_directory=True)
                with self.assertRaises(SystemExit):
                    run("sample")
                cold.unlink()
                cold.mkdir()
                linked = cold / "sample.txt"
                linked.symlink_to(reference)
                with self.assertRaises(SystemExit):
                    run("sample")
                linked.unlink()
                os.link(reference, linked)
                with self.assertRaises(SystemExit):
                    run("sample")
                linked.unlink()
                engine.assert_not_called()
                run("sample")
                self.assertTrue(engine.called)
                self.assertEqual(reference.read_text(), "original")


if __name__ == "__main__":
    unittest.main()
