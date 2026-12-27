"""The table of the report. usage: groups.py TRUTH OUT engine ... (engine may be a path of its own: OUT2/pp-v5)"""
import json, sys
from pathlib import Path
from rapidfuzz.distance import Levenshtein
from page_text import cut_at_wide_spaces, lines_of, margin, pieces
from score import plain, truth_choices

GROUPS = {
    "clean print, Latin letters": ["de-06", "en-01", "en-05", "en-07", "en-10", "en-12", "en-14", "en-25", "la-05"],
    "Fraktur 1784": ["de-01", "de-05"],
    "bad: ink through, faded": ["en-18", "en-19"],
    "phone photo, bent lines": ["en-16"],
    "Chinese, clean": ["zh-01", "zh-03", "zh-04", "zh-05", "zh-08"],
    "Chinese, bad": ["zh-02", "zh-06"],
    "Chinese, like a woodblock": ["zh-07"],
}


def errors(folder, t):
    lines = lines_of(folder, t.stem)
    if not lines:
        return 100.0
    cut = cut_at_wide_spaces(lines) if lines[0].words and not t.stem.startswith("zh") else lines
    orders = [lines, [l for p in pieces(margin(cut)[1]) + [margin(cut)[0]] for l in p]]
    return min(100 * Levenshtein.distance(plain(c), plain("\n".join(l.text for l in o))) / len(plain(c))
               for c in truth_choices(t) for o in orders)


if __name__ == "__main__":
    truth, out, *engines = sys.argv[1:]
    print("".ljust(28), *(e.rjust(14) for e in engines))
    for name, pages in GROUPS.items():
        cells = []
        for e in engines:
            folder = Path(e) if "/" in e else Path(out) / e
            got = [(errors(folder, t), json.loads((folder / f"{t.stem}.json").read_text())) for p in pages for t in Path(truth).glob(p + "*.txt")]
            cells.append(f"{sum(g[0] for g in got)/len(got):6.1f} {sum(g[1]['cpu'] for g in got)/len(got):5.1f}s")
        print(name.ljust(28), *(c.rjust(14) for c in cells))
    print("highest memory, MB".ljust(28), *(f"{max(json.loads(f.read_text())['peak_mb'] for f in (Path(e) if '/' in e else Path(out)/e).glob('*.json')):.0f}".rjust(14) for e in engines))
