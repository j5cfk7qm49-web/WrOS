#!/usr/bin/env python3
"""Tests for tools/pdf-bakeoff/run_render_bakeoff.py."""
import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "run_render_bakeoff.py"
DEFAULT_FIXTURES = [
    "01-latex-single",
    "02-latex-twocolumn",
    "03-libreoffice-word",
    "04-zh-hans-cid",
    "05-zh-hant-vertical",
    "06-rotated-90",
]

MINIMAL_PDF = (
    b"%PDF-1.4\n"
    b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"
    b"2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n"
    b"3 0 obj\n<< /Length 2 >>\nstream\nBT\nendstream\nendobj\n"
    b"xref\n0 4\n0000000000 65535 f \n"
    b"trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n123\n%%EOF\n"
)

FAKE_BIN = """#!/usr/bin/env python3
import json, sys
from pathlib import Path

cmd = sys.argv[1]
if cmd == "render":
    _, _, engine, mode, width, pdf_path, out_path, runs = sys.argv[:8]
    w, h = 4, 4
    if engine == "hayro" and "01-latex-single.pdf" in pdf_path:
        sys.stderr.write("hayro simulated render failure\\n")
        sys.exit(1)
    if out_path != "-":
        if mode == "gray":
            Path(out_path).write_bytes(b"P5\\n4 4\\n255\\n" + bytes([200] * (w * h)))
        else:
            Path(out_path).write_bytes(bytes([200, 200, 200, 255] * (w * h)))
    bpp = 1 if mode == "gray" else 4
    print(json.dumps({
        "engine": engine,
        "mode": mode,
        "width": w,
        "height": h,
        "bpp": bpp,
        "stride": w * bpp,
        "buf_bytes": w * h * bpp,
        "pixel_bytes": w * h * bpp,
        "median_us": 1000,
        "times_us": [1000],
        "peak_rss_kib": 1024,
    }))
elif cmd == "measure-cli":
    print(json.dumps({
        "median_us": 1000,
        "times_us": [1000],
        "peak_rss_kib": 1024,
    }))
else:
    sys.exit(2)
"""

FAKE_PDFTOPPM = """#!/usr/bin/env python3
import sys
from pathlib import Path

args = sys.argv[1:]
is_gray = "-gray" in args
out_prefix = args[-1]
if out_prefix.endswith(".pdf"):
    sys.exit(0)
if is_gray:
    Path(out_prefix + ".pgm").write_bytes(b"P5\\n4 4\\n255\\n" + bytes([200] * 16))
else:
    Path(out_prefix + ".ppm").write_bytes(b"P6\\n4 4\\n255\\n" + bytes([200] * 48))
"""


def write_exec(path: Path, body: str) -> Path:
    path.write_text(body, encoding="utf-8")
    os.chmod(path, stat.S_IRWXU)
    return path


class FailedRenderReportTest(unittest.TestCase):
    def test_failed_hayro_render_skips_quality_and_png_and_finishes_report(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            fixtures = tmp / "fixtures"
            fixtures.mkdir()
            for name in DEFAULT_FIXTURES:
                (fixtures / f"{name}.pdf").write_bytes(MINIMAL_PDF)

            fake_bin = write_exec(tmp / "fake-pdf-bakeoff", FAKE_BIN)
            fake_pdftoppm = write_exec(tmp / "fake-pdftoppm", FAKE_PDFTOPPM)
            out_dir = tmp / "out"
            out_dir.mkdir(mode=0o700)
            os.chmod(out_dir, 0o700)
            comp_dir = out_dir / "comparisons"
            comp_dir.mkdir()
            stale_png = comp_dir / "compare-01-latex-single.png"
            stale_png.write_bytes(b"stale comparison png")

            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--fixtures",
                    str(fixtures),
                    "--bin",
                    str(fake_bin),
                    "--pdftoppm",
                    str(fake_pdftoppm),
                    "--out",
                    str(out_dir),
                    "--runs",
                    "1",
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 0, f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}")

            results_path = out_dir / "render_results.json"
            self.assertTrue(results_path.is_file(), "render_results.json must be saved")
            data = json.loads(results_path.read_text(encoding="utf-8"))

            # Render error is preserved.
            hayro_render = data["render"]["01-latex-single@1366"]["hayro_rgba"]
            self.assertIn("error", hayro_render)
            self.assertIn("hayro simulated render failure", hayro_render["error"])

            # Quality keeps the error for hayro and still computes PDFium's metrics.
            q01 = data["quality"]["01-latex-single"]
            self.assertIn("error", q01["hayro"])
            self.assertEqual(q01["pdfium"]["mean_abs_diff"], 0.0)

            # Comparison PNG is skipped for the failed fixture, written for a healthy one.
            self.assertFalse((out_dir / "comparisons" / "compare-01-latex-single.png").exists())
            self.assertTrue((out_dir / "comparisons" / "compare-04-zh-hans-cid.png").is_file())

            # Robustness checks still ran and were saved.
            self.assertEqual(
                sorted(data["robustness"].keys()),
                ["01-broken-xref", "01-deleted-contents", "01-truncated-half"],
            )
            self.assertIn("=== SECTION 3: ROBUSTNESS", proc.stdout)

    def test_failed_reference_render_removes_stale_comparison_png(self) -> None:
        sys.path.insert(0, str(SCRIPT.parent))
        import run_render_bakeoff

        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            comp_dir = tmp / "comparisons"
            comp_dir.mkdir()
            stale_png = comp_dir / "compare-01-latex-single.png"
            stale_png.write_bytes(b"stale comparison png")

            render_results = {
                "01-latex-single@1366": {
                    "pdftoppm_gray": {"error": "reference render failed"},
                    "pdfium_rgba": {"width": 4, "height": 4},
                    "hayro_rgba": {"width": 4, "height": 4},
                }
            }
            quality = run_render_bakeoff.evaluate_quality(
                tmp, comp_dir, render_results, fixtures=["01-latex-single"]
            )
            self.assertIn("error", quality["01-latex-single"])
            self.assertFalse(stale_png.exists())


if __name__ == "__main__":
    unittest.main()
