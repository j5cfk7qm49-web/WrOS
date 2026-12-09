#!/usr/bin/env python3
"""Run the rc37 PDF text extraction bake-off and score against ground truth."""
import argparse
import json
import os
import re
import shutil
import subprocess
import time
from pathlib import Path

DEFAULT_FIXTURES = [
    "01-latex-single",
    "02-latex-twocolumn",
    "03-libreoffice-word",
    "04-zh-hans-cid",
    "05-zh-hant-vertical",
    "06-rotated-90",
]

ENGINES = ["pdfium", "pdfium_chars", "hayro", "pdf_oxide", "pdftotext"]


def levenshtein(a: str, b: str) -> int:
    if len(a) < len(b):
        a, b = b, a
    if not b:
        return len(a)
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        curr = [i] + [0] * len(b)
        for j, cb in enumerate(b, 1):
            cost = 0 if ca == cb else 1
            curr[j] = min(prev[j] + 1, curr[j - 1] + 1, prev[j - 1] + cost)
        prev = curr
    return prev[-1]


def norm_ws(s: str) -> str:
    s = s.replace("\r\n", "\n").replace("\r", "\n").replace("\x0c", "\n")
    return re.sub(r"\s+", " ", s).strip()


def run_rust_engine(binary: Path, engine: str, pdf_path: Path, out_txt: Path, runs: int = 5) -> dict:
    proc = subprocess.run(
        [str(binary), "extract", engine, str(pdf_path), str(out_txt), str(runs)],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(proc.stdout.strip().splitlines()[-1])


def run_pdftotext(pdftotext_bin: str, pdf_path: Path, out_txt: Path, runs: int = 5) -> dict:
    subprocess.run([pdftotext_bin, str(pdf_path), str(out_txt)], check=True)
    times_us = []
    peak_rss_kib = 0
    for _ in range(runs):
        t0 = time.perf_counter()
        p = subprocess.Popen(
            [pdftotext_bin, str(pdf_path), "-"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        p.communicate()
        times_us.append(int((time.perf_counter() - t0) * 1_000_000))
    for _ in range(3):
        pid = os.fork()
        if pid == 0:
            devnull = os.open(os.devnull, os.O_WRONLY)
            os.dup2(devnull, 1)
            os.dup2(devnull, 2)
            os.execv(pdftotext_bin, [pdftotext_bin, str(pdf_path), "-"])
        else:
            _, _status, rusage = os.wait4(pid, 0)
            if rusage.ru_maxrss > peak_rss_kib:
                peak_rss_kib = rusage.ru_maxrss
    times_us.sort()
    text = out_txt.read_text(encoding="utf-8", errors="replace")
    return {
        "engine": "pdftotext",
        "median_us": times_us[len(times_us) // 2],
        "times_us": times_us,
        "peak_rss_kib": peak_rss_kib,
        "char_count": len(text),
        "box_count": 0,
        "sample_box": "CLI only (use -bbox / -bbox-layout for word/line boxes)",
    }


def analyze_fixture(fixture: str, text: str, gt: str) -> dict:
    norm_ext = norm_ws(text)
    norm_gt = norm_ws(gt)
    dist_norm = levenshtein(norm_ext, norm_gt)
    cer_norm = dist_norm / len(norm_gt) if norm_gt else 0.0

    raw_ext = text.replace("\r\n", "\n").replace("\x0c", "").strip()
    raw_gt = gt.replace("\r\n", "\n").strip()
    dist_raw = levenshtein(raw_ext, raw_gt)
    cer_raw = dist_raw / len(raw_gt) if raw_gt else 0.0

    info = {
        "cer_norm": round(cer_norm, 4),
        "dist_norm": dist_norm,
        "gt_norm_len": len(norm_gt),
        "cer_raw": round(cer_raw, 4),
        "dist_raw": dist_raw,
    }

    if fixture == "01-latex-single":
        lig_words = ["Efficient", "offline", "workflows", "different", "profiles", "unified"]
        info["ligature_words_present"] = [w for w in lig_words if w in text]
        info["ligature_words_missing"] = [w for w in lig_words if w not in text]
        info["unicode_ligatures"] = [c for c in "\ufb00\ufb01\ufb02\ufb03\ufb04" if c in text]
        info["accents_present"] = [w for w in ["café", "résumé", "über", "niño"] if w in text]
        info["has_u0002"] = "\x02" in text
        info["has_soft_hyphen_u00ad"] = "\xad" in text
        info["microtypography_joined"] = "microtypography" in norm_ext
        info["narrow_joined"] = "narrow" in norm_ext

    elif fixture == "02-latex-twocolumn":
        idx_left_end = text.find("vertical height as the second column")
        idx_right_start = text.find("Right Column")
        idx_alpha = text.find("Alpha")
        idx_gamma = text.find("Gamma")
        info["columns_separated"] = (
            idx_left_end != -1 and idx_right_start != -1 and idx_left_end < idx_right_start
        )
        info["alpha_before_gamma"] = idx_alpha != -1 and idx_gamma != -1 and idx_alpha < idx_gamma

    elif fixture == "05-zh-hant-vertical":
        ext_cjk = re.sub(r"\s+", "", text)
        gt_cjk = re.sub(r"\s+", "", gt)
        info["cjk_exact_match"] = ext_cjk == gt_cjk
        info["cjk_cer"] = round(levenshtein(ext_cjk, gt_cjk) / len(gt_cjk), 4) if gt_cjk else 0.0
        info["ext_cjk_preview"] = ext_cjk[:60]

    return info


def main() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--fixtures",
        type=Path,
        default=repo_root / "docs/superpowers/specs/pdf-fixtures",
        help="Directory containing fixture PDFs and .txt ground truth.",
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
        default=Path("/tmp/pdf-bakeoff-extract"),
        help="Output directory for extracted text and results.json.",
    )
    parser.add_argument(
        "--pdftotext",
        default=shutil.which("pdftotext") or "pdftotext",
        help="Path to poppler pdftotext binary.",
    )
    parser.add_argument("--runs", type=int, default=5, help="Warm runs per engine/fixture.")
    parser.add_argument(
        "--only",
        nargs="+",
        default=DEFAULT_FIXTURES,
        help="Fixture base names to run (without extension).",
    )
    args = parser.parse_args()

    args.out.mkdir(parents=True, exist_ok=True)
    results = {}
    for engine in ENGINES:
        (args.out / engine).mkdir(parents=True, exist_ok=True)
        results[engine] = {}
        for fixture in args.only:
            pdf_path = args.fixtures / f"{fixture}.pdf"
            gt_path = args.fixtures / f"{fixture}.txt"
            out_txt = args.out / engine / f"{fixture}.txt"
            gt = gt_path.read_text(encoding="utf-8")

            if engine == "pdftotext":
                res = run_pdftotext(args.pdftotext, pdf_path, out_txt, runs=args.runs)
            else:
                res = run_rust_engine(args.bin, engine, pdf_path, out_txt, runs=args.runs)

            extracted = out_txt.read_text(encoding="utf-8", errors="replace")
            res["metrics"] = analyze_fixture(fixture, extracted, gt)
            results[engine][fixture] = res

    (args.out / "results.json").write_text(
        json.dumps(results, indent=2, ensure_ascii=False), encoding="utf-8"
    )

    print(
        f"{'Engine':<12} {'Fixture':<22} {'CER_norm':>8} {'CER_raw':>8} "
        f"{'Med_ms':>8} {'RSS_MiB':>8} {'Boxes':>6}"
    )
    for engine in ENGINES:
        for fixture in args.only:
            r = results[engine][fixture]
            m = r["metrics"]
            print(
                f"{engine:<12} {fixture:<22} {m['cer_norm']:>8.4f} {m['cer_raw']:>8.4f} "
                f"{r['median_us']/1000:>8.2f} {r['peak_rss_kib']/1024:>8.1f} {r['box_count']:>6}"
            )


if __name__ == "__main__":
    main()
