"""Compare what a reader wrote with the true text.

usage: score.py TRUTH OUT [engine ...]
Prints errors per hundred characters in reading order, and the share of words
(for Chinese, characters) found wherever they stand on the page.
"""
import csv, json, re, sys, unicodedata
from collections import Counter
from pathlib import Path
from rapidfuzz.distance import Levenshtein
from page_text import cut_at_wide_spaces, lines_of, margin, pieces


def plain(text):
    """Leaves out choices that are not mistakes: long s, old umlauts, raised numbers, kinds of quote and dash."""
    text = text.replace("\u0364", "\u0308")
    text = unicodedata.normalize("NFKC", text)
    for a, b in {"‘’‚‛′`´": "'", "“”„«»": '"', "—–‐‑−": "-", "，": ",", "。": "。"}.items():
        text = re.sub(f"[{re.escape(a)}]", b, text)
    text = re.sub(r"\s+", " ", text)
    text = re.sub(r" ?([;:?!,.'\"()]) ?", r"\1", text)
    if re.search(r"[\u4e00-\u9fff]", text):
        text = re.sub(r"(?<=[^\x00-\x7f]) | (?=[^\x00-\x7f])", "", text)
    return text.strip()


def words(text, han):
    if han:
        return Counter(re.findall(r"[\u4e00-\u9fff]", text))
    return Counter(re.findall(r"\w+", text))


def truth_text(path):
    return "\n".join(l for l in path.read_text().split("\n") if not re.fullmatch(r"\[\w+\]", l))


def truth_choices(path):
    """Notes in the margin have no fixed place, so try them before, in place and last."""
    parts = re.split(r"^\[(\w+)\]$", path.read_text(), flags=re.M)[1:]
    zones = list(zip(parts[::2], parts[1::2])) or [("body", path.read_text())]
    side = [t for z, t in zones if z == "side"]
    rest = [t for z, t in zones if z != "side"]
    return {"\n".join(side + rest), "\n".join(rest + side), truth_text(path)}


if __name__ == "__main__":
    truth, out, *engines = sys.argv[1:]
    engines = engines or sorted(p.name for p in Path(out).iterdir() if p.is_dir())
    rows = []
    for t in sorted(Path(truth).glob("*.txt")):
        row = {"page": t.stem}
        for e in engines:
            f = Path(out) / e / (t.stem + ".json")
            if not f.exists():
                continue
            lines = lines_of(Path(out) / e, t.stem)
            # The reader's own order, and the order of page_text.py: the better one counts.
            cut = cut_at_wide_spaces(lines) if lines and lines[0].words and not t.stem.startswith("zh") else lines
            orders = [lines] + ([[l for p in pieces(margin(cut)[1]) + [margin(cut)[0]] for l in p]] if lines else [])
            got = [plain("\n".join(l.text for l in o)) for o in orders]
            best = min(100 * Levenshtein.distance(plain(c), g) / len(plain(c)) for c in truth_choices(t) for g in got)
            han = t.stem.startswith("zh")
            a, b = words(plain(truth_text(t)), han), words(got[0], han)
            m = json.loads(f.read_text())
            row[e] = (best, 100 * sum((a & b).values()) / max(1, sum(a.values())), m["cpu"], m["peak_mb"])
        rows.append(row)
    print("page".ljust(30) + "".join(e.rjust(22) for e in engines))
    for r in rows:
        print(r["page"].ljust(30) + "".join(("%6.2f %5.1f%% %6.1fs" % r[e][:3]).rjust(22) if e in r else " " * 22 for e in engines))
    for name, pick in (("real pages", lambda p: not p.startswith("zh")), ("made Chinese pages", lambda p: p.startswith("zh"))):
        some = [r for r in rows if pick(r["page"])]
        for what, i in (("errors, mean", 0), ("errors, median", 0), ("words found", 1), ("seconds", 2), ("peak MB", 3)):
            line = f"{name}: {what}".ljust(30)
            for e in engines:
                v = sorted(r[e][i] for r in some if e in r)
                line += (("%.2f" % (v[len(v) // 2] if "median" in what else max(v) if "peak" in what else sum(v) / len(v))) if v else "").rjust(22)
            print(line)
