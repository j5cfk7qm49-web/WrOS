#!/usr/bin/env python3
"""Run the rc37 PDF text extraction bake-off and score against ground truth."""
import argparse
import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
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


def measure_cli(binary: Path, cmd: list[str], runs: int = 5) -> dict:
    """Measure a CLI command via the minimal pdf-bakeoff launcher to avoid Python RSS bleed."""
    proc = subprocess.run(
        [str(binary), "measure-cli", str(runs), "--", *cmd],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(proc.stdout.strip().splitlines()[-1])


def run_pdftotext(
    binary: Path, pdftotext_bin: str, pdf_path: Path, out_txt: Path, runs: int = 5
) -> dict:
    subprocess.run([pdftotext_bin, str(pdf_path), str(out_txt)], check=True)
    measured = measure_cli(binary, [pdftotext_bin, str(pdf_path), "-"], runs=runs)
    text = out_txt.read_text(encoding="utf-8", errors="replace")
    return {
        "engine": "pdftotext",
        "median_us": measured["median_us"],
        "times_us": measured["times_us"],
        "peak_rss_kib": measured["peak_rss_kib"],
        "char_count": len(text),
        "box_count": 0,
        "sample_box": "CLI only (use -bbox / -bbox-layout for word/line boxes)",
    }


def run_pdfium_cold(binary: Path, pdf_path: Path, out_txt: Path, runs: int = 5) -> dict:
    """Measure PDFium text.chars() cold-start per fresh process (includes process start-up and libpdfium load)."""
    measured = measure_cli(
        binary,
        [str(binary), "extract", "pdfium_chars", str(pdf_path), str(out_txt), "0"],
        runs=runs,
    )
    return {
        "engine": "pdfium_chars_cold",
        "median_us": measured["median_us"],
        "times_us": measured["times_us"],
        "peak_rss_kib": measured["peak_rss_kib"],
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
        default=None,
        help="Private (0700) output directory; defaults to a fresh mkdtemp directory.",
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
        help="Fixture base names only, without directory or extension.",
    )
    args = parser.parse_args()

    for stem in args.only:
        if stem in ("", ".", "..") or "/" in stem or "\\" in stem:
            parser.error("--only requires single fixture basenames")
    references = [(args.fixtures / f"{stem}.{ext}").stat()
                  for stem in args.only for ext in ("pdf", "txt")]
    out_dir = prepare_private_out_dir(args.out, "pdf-bakeoff-extract-")
    outputs = [out_dir / "results.json"]
    for engine in [*ENGINES, "pdfium_chars_cold"]:
        folder = out_dir / engine
        if folder.is_symlink() or (folder.exists() and not folder.is_dir()):
            parser.error("unsafe engine directory")
        outputs.extend(folder / f"{stem}.txt" for stem in args.only)
    for path in outputs:
        try:
            info = path.lstat()
        except FileNotFoundError:
            continue
        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
                or any(os.path.samestat(info, ref) for ref in references)):
            parser.error("output must be a separate, unlinked file")

    results = {}
    for engine in ENGINES:
        (out_dir / engine).mkdir(parents=True, exist_ok=True)
        results[engine] = {}
        for fixture in args.only:
            pdf_path = args.fixtures / f"{fixture}.pdf"
            gt_path = args.fixtures / f"{fixture}.txt"
            out_txt = out_dir / engine / f"{fixture}.txt"
            gt = gt_path.read_text(encoding="utf-8")

            if engine == "pdftotext":
                res = run_pdftotext(args.bin, args.pdftotext, pdf_path, out_txt, runs=args.runs)
            else:
                res = run_rust_engine(args.bin, engine, pdf_path, out_txt, runs=args.runs)

            extracted = out_txt.read_text(encoding="utf-8", errors="replace")
            res["metrics"] = analyze_fixture(fixture, extracted, gt)
            results[engine][fixture] = res

    (out_dir / "pdfium_chars_cold").mkdir(parents=True, exist_ok=True)
    results["pdfium_chars_cold"] = {}
    for fixture in args.only:
        pdf_path = args.fixtures / f"{fixture}.pdf"
        out_txt = out_dir / "pdfium_chars_cold" / f"{fixture}.txt"
        results["pdfium_chars_cold"][fixture] = run_pdfium_cold(
            args.bin, pdf_path, out_txt, runs=args.runs
        )

    (out_dir / "results.json").write_text(
        json.dumps(results, indent=2, ensure_ascii=False), encoding="utf-8"
    )

    print(
        f"{'Engine':<18} {'Fixture':<22} {'CER_norm':>8} {'CER_raw':>8} "
        f"{'Med_ms':>8} {'RSS_MiB':>8} {'Boxes':>6}"
    )
    for engine in ENGINES:
        for fixture in args.only:
            r = results[engine][fixture]
            m = r["metrics"]
            print(
                f"{engine:<18} {fixture:<22} {m['cer_norm']:>8.4f} {m['cer_raw']:>8.4f} "
                f"{r['median_us']/1000:>8.2f} {r['peak_rss_kib']/1024:>8.1f} {r['box_count']:>6}"
            )
    for fixture in args.only:
        r = results["pdfium_chars_cold"][fixture]
        print(
            f"{'pdfium_chars_cold':<18} {fixture:<22} {'-':>8} {'-':>8} "
            f"{r['median_us']/1000:>8.2f} {r['peak_rss_kib']/1024:>8.1f} {'-':>6}"
        )
    print(f"Output directory: {out_dir}")


if __name__ == "__main__":
    main()
