"""How well the running text comes out, on the pages with a true text.

usage: score_text.py TRUTH OUT engine ...
For every page: errors per hundred characters of the text without head, notes and margin;
paragraphs that start where they should; words cut at the line end that were joined; head and notes found.
"""
import re, sys
from difflib import SequenceMatcher
from pathlib import Path
from rapidfuzz import fuzz
from rapidfuzz.distance import Levenshtein
from page_text import lines_of, running_text
from score import plain


def zones(path):
    parts = re.split(r"^\[(\w+)\]$", path.read_text(), flags=re.M)[1:]
    out = {}
    for z, t in zip(parts[::2], parts[1::2]):
        out.setdefault(z, []).extend(p.strip() for p in re.split(r"\n\s*\n", t.strip()) if p.strip())
    return out


def joined(p):
    return re.sub(r"(?<=[^\W\d_])-\n(?=[^\W\d_])", "", p).replace("\n", " ")


if __name__ == "__main__":
    truth, out, *engines = sys.argv[1:]
    for e in engines:
        total = dict(par=0, par_ok=0, extra=0, hy=0, hy_ok=0, head=0, head_ok=0, head_bad=0, note=0, note_ok=0, note_bad=0)
        for t in sorted(Path(truth).glob("*.txt")):
            z = zones(t)
            if not z or not (Path(out) / e / (t.stem + ".json")).exists():
                continue
            head, text, notes, side, unsure = running_text(lines_of(Path(out) / e, t.stem))
            want = [joined(p) for p in z["body"]]
            err = 100 * Levenshtein.distance(plain("\n".join(want)), plain("\n".join(text))) / len(plain("\n".join(want)))
            starts = [plain(p)[:25] for p in text]
            ok = sum(any(fuzz.ratio(plain(w)[:25], s) > 70 for s in starts) for w in want)
            cut = [m for p in z["body"] + z.get("notes", []) for m in re.findall(r"([^\W\d_]+)-\n([^\W\d_]+)", p)]
            whole = plain("\n".join(text + notes)).lower()
            hy = sum(plain(a + b).lower() in whole for a, b in cut)
            head_ok = bool(z.get("head") and head and fuzz.ratio(plain(z["head"][0]).lower(), plain(head[0]).lower()) > 60)
            nw = plain("\n".join(joined(p) for p in z.get("notes", [])))
            notes_ok = bool(nw) and fuzz.ratio(nw, plain("\n".join(notes))) > 75
            total["par"] += len(want); total["par_ok"] += ok; total["extra"] += max(0, len(text) - ok)
            total["hy"] += len(cut); total["hy_ok"] += hy
            total["head"] += "head" in z; total["head_ok"] += head_ok; total["head_bad"] += bool(head) and not head_ok
            total["note"] += bool(nw); total["note_ok"] += notes_ok; total["note_bad"] += bool(notes) and not notes_ok
            print(f"{e:10} {t.stem:30} errors {err:6.2f}  paragraphs {ok}/{len(want)} (+{len(text)-ok})  cut words {hy}/{len(cut)}"
                  f"  head {'-' if 'head' not in z and not head else 'ok' if head_ok else 'WRONG'}  notes {'-' if not nw and not notes else 'ok' if notes_ok else 'WRONG'}")
        print(e, total, "\n")
