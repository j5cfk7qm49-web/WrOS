"""Read pages with Tesseract's fast, standard and best models, one thread each.

usage: run_tesseract.py TESSERACT TESSDATA_ROOT PAGES OUT JOBS [set ...] [--only=prefix,prefix] [--sauvola]
Writes OUT/tess-<set>/<page>.txt, .tsv and .json (seconds, CPU seconds, peak memory).
--sauvola lets Tesseract judge dark and light in each part of the page, not once for the whole page.
Use JOBS=1 on an idle machine when the seconds matter.
"""
import json, os, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

args = [a for a in sys.argv[1:] if not a.startswith("--")]
sauvola = "--sauvola" in sys.argv
only = next((a.split("=")[1].split(",") for a in sys.argv if a.startswith("--only=")), [""])
tess, data, pages, out, jobs, *sets = args


def language(name):
    """Which model a person would pick for this page. Tesseract has to be told."""
    if name.startswith("zh"):
        if "vert" in name:
            return "chi_tra_vert", "5"
        if "trad" in name:
            return "chi_tra", "3"
        return ("chi_sim+eng" if "latin" in name else "chi_sim"), "3"
    if "schneidewin" in name:
        return "deu", "3"
    return {"en": "eng", "de": "Fraktur", "la": "lat", "fr": "lat"}[name[:2]], "3"


def read(job):
    kind, page = job
    lang, psm = language(page.stem)
    base = Path(out) / f"tess-{kind}{'-s' if sauvola else ''}" / page.stem
    base.parent.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, OMP_THREAD_LIMIT="1", OMP_NUM_THREADS="1")
    start = time.time()
    p = subprocess.Popen(
        [tess, str(page), str(base), "--tessdata-dir", f"{data}/{kind}", "-l", lang, "--psm", psm,
         "-c", "tessedit_create_txt=1", "-c", "tessedit_create_tsv=1"]
        + (["-c", "thresholding_method=2"] if sauvola else []),
        env=env, stderr=subprocess.DEVNULL)
    _, code, use = os.wait4(p.pid, 0)
    p.returncode = code
    base.with_suffix(".json").write_text(json.dumps(
        {"seconds": time.time() - start, "cpu": use.ru_utime + use.ru_stime, "peak_mb": use.ru_maxrss / 1024, "exit": code}))
    return f"{kind} {page.stem} {time.time() - start:.1f}"


work = [(k, p) for k in (sets or ["fast", "std", "best"]) for p in sorted([p for p in Path(pages).iterdir() if p.suffix in (".png", ".jpg")])
        if any(p.stem.startswith(o) for o in only)]
with ThreadPoolExecutor(int(jobs)) as pool:
    for line in pool.map(read, work):
        print(line, flush=True)
