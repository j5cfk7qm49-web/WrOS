#!/usr/bin/env python3
"""Run the rc37 PDF page rendering, quality, and damaged-PDF robustness bake-off."""
import argparse
import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

DEFAULT_FIXTURES = [
    "01-latex-single",
    "02-latex-twocolumn",
    "03-libreoffice-word",
    "04-zh-hans-cid",
    "05-zh-hant-vertical",
    "06-rotated-90",
]

COMPARE_FIXTURES = (
    "01-latex-single",
    "04-zh-hans-cid",
    "05-zh-hant-vertical",
    "06-rotated-90",
)


def prepare_private_out_dir(out_arg: Path | None, prefix: str) -> Path:
    """Return a private 0700 output directory owned by the current user."""
    if out_arg is None:
        return Path(tempfile.mkdtemp(prefix=prefix))

    try:
        st = os.lstat(out_arg)
    except FileNotFoundError:
        os.makedirs(out_arg, mode=0o700, exist_ok=False)
        os.chmod(out_arg, 0o700)
        return out_arg

    if stat.S_ISLNK(st.st_mode):
        raise SystemExit(f"refusing output path {out_arg}: symlink")
    if not stat.S_ISDIR(st.st_mode):
        raise SystemExit(f"refusing output path {out_arg}: not a directory")
    if st.st_uid != os.getuid():
        raise SystemExit(f"refusing output path {out_arg}: not owned by current user")
    if (st.st_mode & 0o077) != 0:
        raise SystemExit(
            f"refusing output path {out_arg}: mode {stat.S_IMODE(st.st_mode):04o} is accessible to group/other (require 0700)"
        )
    return out_arg


def run_rust_render(
    binary: Path, engine: str, mode: str, width: int, pdf_path: Path, out_path: Path, runs: int = 5
) -> dict:
    proc = subprocess.run(
        [str(binary), "render", engine, mode, str(width), str(pdf_path), str(out_path), str(runs)],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        return {
            "engine": engine,
            "mode": mode,
            "width": width,
            "height": 0,
            "bpp": 1 if mode == "gray" else 4,
            "stride": 0,
            "buf_bytes": 0,
            "pixel_bytes": 0,
            "median_us": 0,
            "times_us": [],
            "peak_rss_kib": 0,
            "error": (
                f"CRASH rc={proc.returncode} (signal {-proc.returncode})"
                if proc.returncode < 0
                else f"ERROR rc={proc.returncode}: {proc.stderr.strip()[:120]}"
            ),
        }
    return json.loads(proc.stdout.strip().splitlines()[-1])


def measure_cli(binary: Path, cmd: list[str], runs: int = 5) -> dict:
    """Measure a CLI command via the minimal pdf-bakeoff launcher to avoid Python/NumPy RSS bleed."""
    proc = subprocess.run(
        [str(binary), "measure-cli", str(runs), "--", *cmd],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(proc.stdout.strip().splitlines()[-1])


def run_pdftoppm(
    binary: Path,
    pdftoppm_bin: str,
    mode: str,
    width: int,
    pdf_path: Path,
    out_prefix: Path,
    runs: int = 5,
) -> dict:
    if "rotated" in pdf_path.name:
        scale_args = ["-scale-to", str(width)]
    else:
        scale_args = ["-scale-to-x", str(width), "-scale-to-y", "-1"]
    args = [pdftoppm_bin, "-f", "1", "-l", "1", "-singlefile"] + scale_args
    if mode == "gray":
        args.append("-gray")
        ext = ".pgm"
        bpp = 1
    else:
        ext = ".ppm"
        bpp = 3
    out_file = Path(str(out_prefix) + ext)

    subprocess.run(args + [str(pdf_path), str(out_prefix)], check=True)
    measured = measure_cli(binary, args + [str(pdf_path)], runs=runs)

    img = Image.open(out_file)
    w, h = img.size
    pixel_bytes = w * h * bpp
    file_bytes = out_file.stat().st_size
    return {
        "engine": "pdftoppm",
        "mode": mode,
        "width": w,
        "height": h,
        "bpp": bpp,
        "stride": w * bpp,
        "buf_bytes": file_bytes,
        "pixel_bytes": pixel_bytes,
        "median_us": measured["median_us"],
        "times_us": measured["times_us"],
        "peak_rss_kib": measured["peak_rss_kib"],
    }


def run_pdfium_cold_render(
    binary: Path, width: int, pdf_path: Path, runs: int = 5
) -> dict:
    """Measure PDFium RGBA cold-start per fresh process (excludes raster write via `-`)."""
    measured = measure_cli(
        binary,
        [str(binary), "render", "pdfium", "rgba", str(width), str(pdf_path), "-", "0"],
        runs=runs,
    )
    return {
        "engine": "pdfium_cold",
        "mode": "rgba",
        "width": width,
        "height": 0,
        "bpp": 4,
        "stride": 0,
        "buf_bytes": 0,
        "pixel_bytes": 0,
        "median_us": measured["median_us"],
        "times_us": measured["times_us"],
        "peak_rss_kib": measured["peak_rss_kib"],
    }


def load_gray_array(out_dir: Path, engine: str, fixture: str, width: int, info: dict) -> np.ndarray:
    if engine == "pdftoppm":
        p = out_dir / "pdftoppm" / f"{fixture}-{width}-gray.pgm"
        return np.asarray(Image.open(p).convert("L"), dtype=np.uint8)
    if engine in ("pdfium", "hayro"):
        p = out_dir / engine / f"{fixture}-{width}-rgba.raw"
        raw = p.read_bytes()
        img = Image.frombytes("RGBA", (info["width"], info["height"]), raw).convert("L")
        return np.asarray(img, dtype=np.uint8)
    raise ValueError(engine)


def render_ok(info: dict) -> bool:
    return "error" not in info and info.get("width", 0) > 0 and info.get("height", 0) > 0


def evaluate_quality(
    out_dir: Path,
    comp_dir: Path,
    render_results: dict,
    fixtures: list[str] = DEFAULT_FIXTURES,
) -> dict:
    quality = {}
    for fixture in fixtures:
        comp_png = comp_dir / f"compare-{fixture}.png"
        if fixture in COMPARE_FIXTURES:
            comp_png.unlink(missing_ok=True)

        key = f"{fixture}@1366"
        ref_info = render_results[key]["pdftoppm_gray"]
        if not render_ok(ref_info):
            err = ref_info.get("error", "reference render produced no raster")
            quality[fixture] = {
                "error": err,
                "pdfium": {"error": err},
                "hayro": {"error": err},
            }
            continue

        ref = load_gray_array(out_dir, "pdftoppm", fixture, 1366, ref_info)
        quality[fixture] = {"ref_shape": list(ref.shape)}
        loaded = {}
        for name, result_key in [("pdfium", "pdfium_rgba"), ("hayro", "hayro_rgba")]:
            info = render_results[key][result_key]
            if not render_ok(info):
                quality[fixture][name] = {
                    "error": info.get("error", "render produced no raster"),
                }
                continue
            arr = load_gray_array(out_dir, name, fixture, 1366, info)
            loaded[name] = arr
            mh = min(ref.shape[0], arr.shape[0])
            mw = min(ref.shape[1], arr.shape[1])
            diff = np.abs(ref[:mh, :mw].astype(np.int16) - arr[:mh, :mw].astype(np.int16))
            mad = float(np.mean(diff))
            gt32 = float(np.mean(diff > 32) * 100.0)
            quality[fixture][name] = {
                "shape": list(arr.shape),
                "size_match": list(arr.shape) == list(ref.shape),
                "mean_abs_diff": round(mad, 4),
                "pct_diff_gt_32": round(gt32, 4),
            }

        if fixture in COMPARE_FIXTURES and "pdfium" in loaded and "hayro" in loaded:
            make_comparison_png(ref, loaded["pdfium"], loaded["hayro"], comp_png)
    return quality


def format_quality_row(fixture: str, q: dict) -> str:
    rs = (
        f"{q['ref_shape'][1]}x{q['ref_shape'][0]}"
        if "ref_shape" in q
        else "ERROR"
    )

    def fmt(entry: dict) -> str:
        if "error" in entry:
            return f"{'ERROR':>10} {'-':>10}"
        return f"{entry['mean_abs_diff']:>10.3f} {entry['pct_diff_gt_32']:>9.3f}%"

    return f"{fixture:<22} {rs:<11} {fmt(q['pdfium'])} {fmt(q['hayro'])}"


def make_comparison_png(
    ref_arr: np.ndarray, pdfium_arr: np.ndarray, hayro_arr: np.ndarray, out_png: Path
) -> None:
    header_h = 36
    sep_w = 4
    h = max(ref_arr.shape[0], pdfium_arr.shape[0], hayro_arr.shape[0])
    w1, w2, w3 = ref_arr.shape[1], pdfium_arr.shape[1], hayro_arr.shape[1]
    total_w = w1 + sep_w + w2 + sep_w + w3
    canvas = Image.new("RGB", (total_w, header_h + h), (220, 220, 220))
    draw = ImageDraw.Draw(canvas)

    panels = [
        (0, f"pdftoppm (ref) {w1}x{ref_arr.shape[0]}", ref_arr),
        (w1 + sep_w, f"PDFium (RGBA->gray) {w2}x{pdfium_arr.shape[0]}", pdfium_arr),
        (w1 + sep_w + w2 + sep_w, f"hayro (RGBA->gray) {w3}x{hayro_arr.shape[0]}", hayro_arr),
    ]
    for x, label, arr in panels:
        draw.rectangle([x, 0, x + arr.shape[1] - 1, header_h - 1], fill=(35, 35, 35))
        draw.text((x + 12, 10), label, fill=(255, 255, 255))
        im = Image.fromarray(arr, mode="L").convert("RGB")
        canvas.paste(im, (x, header_h))

    canvas.save(out_png, optimize=True)


def create_damaged_pdfs(fixtures_dir: Path, damaged_dir: Path) -> None:
    """Synthesize the three damaged PDFs on the fly from 01-latex-single.pdf."""
    damaged_dir.mkdir(parents=True, exist_ok=True)
    orig = (fixtures_dir / "01-latex-single.pdf").read_bytes()

    # 1. Truncated to half its byte length
    (damaged_dir / "01-truncated-half.pdf").write_bytes(orig[: len(orig) // 2])

    # 2. Corrupted startxref offset (same byte length, wrong offset)
    m = re.search(rb"startxref\n(\d+)\n", orig)
    if not m:
        raise RuntimeError("could not locate startxref in 01-latex-single.pdf")
    bad_offset = b"099999".rjust(len(m.group(1)), b"0")[: len(m.group(1))]
    bad_xref = orig[: m.start(1)] + bad_offset + orig[m.end(1) :]
    (damaged_dir / "01-broken-xref.pdf").write_bytes(bad_xref)

    # 3. Page /Contents object (3 0 obj) overwritten with spaces, keeping other offsets intact
    obj3_start = orig.find(b"3 0 obj\n")
    if obj3_start < 0:
        raise RuntimeError("could not locate 3 0 obj in 01-latex-single.pdf")
    obj3_end = orig.find(b"endobj", obj3_start) + len(b"endobj")
    no_contents = orig[:obj3_start] + (b" " * (obj3_end - obj3_start)) + orig[obj3_end:]
    (damaged_dir / "01-deleted-contents.pdf").write_bytes(no_contents)


def run_robustness(
    binary: Path, pdftoppm_bin: str, fixtures_dir: Path, out_dir: Path
) -> dict:
    damaged_dir = out_dir / "damaged"
    create_damaged_pdfs(fixtures_dir, damaged_dir)
    cases = ["01-truncated-half", "01-broken-xref", "01-deleted-contents"]
    rob = {}
    for case in cases:
        pdf_path = damaged_dir / f"{case}.pdf"
        rob[case] = {}
        for engine in ["pdfium", "hayro", "pdftoppm"]:
            tmp_out = out_dir / "damaged-out" / f"{case}-{engine}"
            tmp_out.parent.mkdir(parents=True, exist_ok=True)
            if engine in ("pdfium", "hayro"):
                out_file = Path(str(tmp_out) + ".raw")
                cmd = [str(binary), "render", engine, "rgba", "1366", str(pdf_path), str(out_file), "0"]
            else:
                out_file = Path(str(tmp_out) + ".pgm")
                cmd = [
                    pdftoppm_bin,
                    "-f",
                    "1",
                    "-l",
                    "1",
                    "-singlefile",
                    "-gray",
                    "-scale-to-x",
                    "1366",
                    "-scale-to-y",
                    "-1",
                    str(pdf_path),
                    str(tmp_out),
                ]

            if out_file.exists():
                out_file.unlink()

            t0 = time.perf_counter()
            try:
                p = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
                elapsed_ms = round((time.perf_counter() - t0) * 1000, 1)
                rc = p.returncode
                stderr_snip = (p.stderr or "").strip().splitlines()[:3]
                stdout_snip = (p.stdout or "").strip().splitlines()[:2]
                if rc < 0:
                    outcome = f"crash (signal {-rc})"
                elif rc != 0:
                    if "panicked at" in (p.stderr or ""):
                        outcome = f"crash (Rust panic, rc={rc})"
                    else:
                        outcome = "clean error"
                else:
                    if out_file.exists() and out_file.stat().st_size > 0:
                        if engine in ("hayro", "pdfium"):
                            meta = json.loads(p.stdout.strip().splitlines()[-1])
                            arr = np.asarray(
                                Image.frombytes(
                                    "RGBA", (meta["width"], meta["height"]), out_file.read_bytes()
                                ).convert("L")
                            )
                        else:
                            arr = np.asarray(Image.open(out_file).convert("L"))
                        non_white = float(np.mean(arr < 250) * 100.0)
                        outcome = (
                            "partial render (blank white)"
                            if non_white < 0.01
                            else f"partial render ({non_white:.2f}% dark px)"
                        )
                    else:
                        outcome = "clean error (no output)"
                rob[case][engine] = {
                    "outcome": outcome,
                    "returncode": rc,
                    "elapsed_ms": elapsed_ms,
                    "stderr": " | ".join(stderr_snip),
                    "stdout": " | ".join(stdout_snip),
                }
            except subprocess.TimeoutExpired:
                rob[case][engine] = {
                    "outcome": "hang (>10s timeout)",
                    "returncode": None,
                    "elapsed_ms": 10000.0,
                    "stderr": "timeout",
                    "stdout": "",
                }
    return rob


def main() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--fixtures",
        type=Path,
        default=repo_root / "docs/superpowers/specs/pdf-fixtures",
        help="Directory containing fixture PDFs.",
    )
    parser.add_argument(
        "--bin",
        type=Path,
        default=Path(__file__).resolve().parent / "target/release/pdf-bakeoff",
        help="Path to the compiled pdf-bakeoff binary.",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=None,
        help="Private (0700) output directory; defaults to a fresh mkdtemp directory.",
    )
    parser.add_argument(
        "--pdftoppm",
        default=shutil.which("pdftoppm") or "pdftoppm",
        help="Path to poppler pdftoppm binary.",
    )
    parser.add_argument("--runs", type=int, default=5, help="Warm runs per engine/fixture.")
    args = parser.parse_args()

    out_dir = prepare_private_out_dir(args.out, "pdf-bakeoff-render-")
    comp_dir = out_dir / "comparisons"
    for d in [out_dir / "pdfium", out_dir / "hayro", out_dir / "pdftoppm", comp_dir]:
        d.mkdir(parents=True, exist_ok=True)

    render_results = {}
    jobs = [(f, 1366) for f in DEFAULT_FIXTURES] + [("01-latex-single", 2732)]

    for fixture, width in jobs:
        key = f"{fixture}@{width}"
        render_results[key] = {}
        pdf_path = args.fixtures / f"{fixture}.pdf"

        for mode in ["gray", "rgba"]:
            ext = ".pgm" if mode == "gray" else ".raw"
            out_path = out_dir / "pdfium" / f"{fixture}-{width}-{mode}{ext}"
            render_results[key][f"pdfium_{mode}"] = run_rust_render(
                args.bin, "pdfium", mode, width, pdf_path, out_path, runs=args.runs
            )

        cold_res = run_pdfium_cold_render(args.bin, width, pdf_path, runs=args.runs)
        if "width" in render_results[key]["pdfium_rgba"]:
            cold_res["width"] = render_results[key]["pdfium_rgba"]["width"]
            cold_res["height"] = render_results[key]["pdfium_rgba"]["height"]
            cold_res["stride"] = render_results[key]["pdfium_rgba"]["stride"]
            cold_res["buf_bytes"] = render_results[key]["pdfium_rgba"]["buf_bytes"]
            cold_res["pixel_bytes"] = render_results[key]["pdfium_rgba"]["pixel_bytes"]
        render_results[key]["pdfium_rgba_cold"] = cold_res

        out_path = out_dir / "hayro" / f"{fixture}-{width}-rgba.raw"
        render_results[key]["hayro_rgba"] = run_rust_render(
            args.bin, "hayro", "rgba", width, pdf_path, out_path, runs=args.runs
        )

        for mode in ["gray", "rgb"]:
            out_prefix = out_dir / "pdftoppm" / f"{fixture}-{width}-{mode}"
            render_results[key][f"pdftoppm_{mode}"] = run_pdftoppm(
                args.bin, args.pdftoppm, mode, width, pdf_path, out_prefix, runs=args.runs
            )

    quality = evaluate_quality(out_dir, comp_dir, render_results)

    robustness = run_robustness(args.bin, args.pdftoppm, args.fixtures, out_dir)

    full = {
        "render": render_results,
        "quality": quality,
        "robustness": robustness,
    }
    (out_dir / "render_results.json").write_text(json.dumps(full, indent=2), encoding="utf-8")

    print("=== SECTION 1: RENDER ===")
    print(f"{'Case':<26} {'Engine/Mode':<16} {'WxH':<11} {'Med_ms':>8} {'RSS_MiB':>8} {'PxBytes':>10}")
    for key, entries in render_results.items():
        for em, r in entries.items():
            if "error" in r:
                print(f"{key:<26} {em:<16} {r['error']}")
            else:
                print(
                    f"{key:<26} {em:<16} {r['width']}x{r['height']:<6} "
                    f"{r['median_us']/1000:>8.2f} {r['peak_rss_kib']/1024:>8.1f} {r['pixel_bytes']:>10}"
                )

    print("\n=== SECTION 2: QUALITY vs pdftoppm (1366px gray) ===")
    print(
        f"{'Fixture':<22} {'RefShape':<11} {'PDFium_MAD':>10} {'PDFium>32%':>10} "
        f"{'Hayro_MAD':>10} {'Hayro>32%':>10}"
    )
    for f, q in quality.items():
        print(format_quality_row(f, q))

    print("\n=== SECTION 3: ROBUSTNESS (10s timeout) ===")
    for case, engines in robustness.items():
        for eng, info in engines.items():
            print(
                f"{case:<22} {eng:<10} {info['outcome']:<34} "
                f"rc={info['returncode']} ({info['elapsed_ms']}ms) {info['stderr'][:80]}"
            )
    print(f"\nOutput directory: {out_dir}")


if __name__ == "__main__":
    main()
