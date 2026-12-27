"""Can Tesseract's own confidence choose between its two ways of judging dark and light?

usage: second_try.py TRUTH OUT fast|std     Always reads both ways, keeps the one that is surer of more letters.
"""
import csv, sys
from pathlib import Path
from page_text import cut_at_wide_spaces, lines_of, margin, pieces
from score import plain, truth_choices
from rapidfuzz.distance import Levenshtein


def sure(tsv):
    rows = [r for r in csv.DictReader(tsv.open(), delimiter="\t", quoting=csv.QUOTE_NONE) if r["level"] == "5" and r["text"].strip()]
    letters = sum(len(r["text"]) for r in rows)
    good = sum(len(r["text"]) for r in rows if float(r["conf"]) >= 60)
    mean = sum(float(r["conf"]) * len(r["text"]) for r in rows) / max(1, letters)
    return good - 2 * (letters - good), mean, letters


def errors(folder, t):
    lines = lines_of(folder, t.stem)
    if not lines:
        return 100.0
    cut = cut_at_wide_spaces(lines) if not t.stem.startswith("zh") else lines
    orders = [lines, [l for p in pieces(margin(cut)[1]) + [margin(cut)[0]] for l in p]]
    return min(100 * Levenshtein.distance(plain(c), plain("\n".join(l.text for l in o))) / len(plain(c)) for c in truth_choices(t) for o in orders)


truth, out, kind = sys.argv[1:]
total = {"plain": [], "sauvola": [], "chosen": [], "ideal": []}
for t in sorted(Path(truth).glob("*.txt")):
    a, b = Path(out) / f"tess-{kind}", Path(out) / f"tess-{kind}-s"
    sa, sb = sure(a / f"{t.stem}.tsv"), sure(b / f"{t.stem}.tsv")
    ea, eb = errors(a, t), errors(b, t)
    pick = eb if sb[0] > sa[0] * 1.02 + 5 else ea
    for k, v in zip(total, (ea, eb, pick, min(ea, eb))):
        total[k].append((t.stem.startswith("zh"), v))
    print(f"{t.stem:30} plain {ea:6.2f} (sure {sa[1]:3.0f}, {sa[2]} letters)   in parts {eb:6.2f} (sure {sb[1]:3.0f}, {sb[2]})   chosen {pick:6.2f}")
for han, name in ((False, "real pages"), (True, "made Chinese pages")):
    print(name, {k: round(sum(v for h, v in x if h == han) / sum(h == han for h, _ in x), 2) for k, x in total.items()})
