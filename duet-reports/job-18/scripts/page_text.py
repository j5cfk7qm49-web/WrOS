"""Turn a reader's lines and boxes into running text. No dictionary, no model: only places and sizes.

usage: page_text.py OUT/engine page      prints the head, the text, the notes and what was unsure
"""
import csv, json, re, sys
from dataclasses import dataclass, field
from pathlib import Path
from statistics import median

HAN = re.compile(r"[\u3400-\u9fff\u3000-\u303f\uff00-\uffef]")


@dataclass
class Line:
    text: str
    x0: float
    y0: float
    x1: float
    y1: float
    words: list = field(default_factory=list)  # (text, x0, y0, x1, y1), where the reader gives them
    own: tuple = ()

    @property
    def h(self): return self.y1 - self.y0
    @property
    def w(self): return self.x1 - self.x0
    @property
    def size(self):
        return self.h


def lines_of(folder, page):
    tsv = Path(folder) / f"{page}.tsv"
    if tsv.exists():
        found = {}
        for r in csv.DictReader(tsv.open(), delimiter="\t", quoting=csv.QUOTE_NONE):
            if r["level"] == "5" and r["text"].strip():
                k = tuple(int(r[c]) for c in ("block_num", "par_num", "line_num"))
                x, y, w, h = (float(r[c]) for c in ("left", "top", "width", "height"))
                found.setdefault(k, []).append((r["text"], x, y, x + w, y + h))
        out = []
        for k, ws in found.items():
            text = " ".join(w[0] for w in ws)
            text = re.sub(r"(?<=[\u3000-\u9fff\uff00-\uffef]) (?=[\u3000-\u9fff\uff00-\uffef])", "", text)
            out.append(Line(text, min(w[1] for w in ws), min(w[2] for w in ws), max(w[3] for w in ws), max(w[4] for w in ws), ws, k))
        return out
    j = json.loads((Path(folder) / f"{page}.json").read_text())
    return [Line(t, min(p[0] for p in b), min(p[1] for p in b), max(p[0] for p in b), max(p[1] for p in b))
            for t, b in zip(j["texts"], j["boxes"])]


def upright(lines):
    """Text set from top to bottom gives tall, narrow boxes."""
    long = [l for l in lines if len(l.text) > 3]
    return bool(long) and sum(l.h > 1.5 * l.w for l in long) > len(long) / 2


def gaps(spans):
    out, end = [], None
    for a, b in sorted(spans):
        if end is not None and a > end:
            out.append((end, a))
        end = b if end is None else max(end, b)
    return out


def gutter(lines, unit=0):
    """An empty strip from top to bottom with at least three lines on both sides."""
    if len(lines) < 6:
        return None
    unit = median(l.h for l in lines)
    good = []
    for a, b in gaps([(l.x0, l.x1) for l in lines]):
        left = [l for l in lines if l.x1 <= a]
        right = [l for l in lines if l.x0 >= b]
        if b - a > 0.5 * unit and min(len(left), len(right)) >= 3:
            tall = min(max(l.y1 for l in s) - min(l.y0 for l in s) for s in (left, right))
            if tall > 2.3 * unit and min(median(l.w for l in s) for s in (left, right)) > 5 * unit:
                good.append((b - a, a, b))
    return max(good) if good else None


def split(lines, unit):
    """Cuts a page into pieces that each read from top to bottom."""
    g = gutter(lines, unit)
    if g:
        return split([l for l in lines if l.x1 <= g[1]], unit) + split([l for l in lines if l.x0 >= g[2]], unit)
    # Something may cross the columns above or below: find the tallest stretch that has two columns.
    cuts = [(0, 0)] + gaps([(l.y0 + 0.2 * l.h, l.y1 - 0.2 * l.h) for l in lines]) + [(1e9, 1e9)]
    if len(lines) > 6:
        for size in range(len(cuts) - 1, 2, -1):
            for i in range(len(cuts) - size):
                top, end = cuts[i][1], cuts[i + size][0]
                some = [l for l in lines if l.y0 + 0.2 * l.h >= top and l.y1 - 0.2 * l.h <= end]
                if len(some) < len(lines) and gutter(some, unit):
                    above = [l for l in lines if l.y1 - 0.2 * l.h <= cuts[i][0]]
                    below = [l for l in lines if l.y0 + 0.2 * l.h >= cuts[i + size][1]]
                    return [x for s in (above, some, below) if s for x in split(s, unit)]
    return [lines]


def rows(lines):
    """Pieces of one printed line that the reader found apart are put together again."""
    out = []
    for l in sorted(lines, key=lambda l: (l.y0 + l.y1) / 2):
        mid = (l.y0 + l.y1) / 2
        if out and out[-1][0].y0 < mid < out[-1][0].y1 and all(l.x0 >= o.x1 - 0.5 * l.h or l.x1 <= o.x0 + 0.5 * l.h for o in out[-1]):
            out[-1].append(l)
        else:
            out.append([l])
    done = []
    for r in out:
        r.sort(key=lambda l: l.x0)
        done.append(Line(" ".join(l.text for l in r), min(l.x0 for l in r), min(l.y0 for l in r), max(l.x1 for l in r),
                         max(l.y1 for l in r), [w for l in r for w in l.words]) if len(r) > 1 else r[0])
    return done


def cut_at_wide_spaces(lines):
    """Tesseract sometimes reads across two columns. Where the words stand far apart, the line is cut;
    rows() puts it together again if there turns out to be no second column."""
    out = []
    for l in lines:
        part = []
        for w in sorted(l.words, key=lambda w: w[1]):
            if part and w[1] - max(p[3] for p in part) > 0.9 * l.h:
                out.append(part)
                part = []
            part.append(w)
        out.append(part or l)
    return [Line(" ".join(w[0] for w in p), min(w[1] for w in p), min(w[2] for w in p), max(w[3] for w in p),
                 max(w[4] for w in p), p) if isinstance(p, list) else p for p in out]


def margin(lines):
    """Short words beside the text are notes in the margin. Returns them and the rest."""
    long = [l for l in lines if len(l.text) > 35]
    if len(long) < 8:
        return [], lines
    left, right = sorted(l.x0 for l in long)[len(long) // 5], sorted(l.x1 for l in long)[-(len(long) // 5) - 1]
    top, bottom = min(l.y0 for l in long), max(l.y1 for l in long)
    side = [l for l in lines if top < l.y0 and l.y1 < bottom and l.w < 0.25 * (right - left)
            and (l.x1 < left - 0.2 * l.h or l.x0 > right + 0.2 * l.h)]
    return side, [l for l in lines if not any(l is k for k in side)]


def pieces(lines):
    if upright(lines):
        return [sorted(lines, key=lambda l: (-round((l.x0 + l.x1) / 2 / max(1, median(k.w for k in lines))), l.y0))]
    unit = median(l.h for l in lines)
    return [rows(p) for p in split(lines, unit) if p]


def reading_order(lines):
    if not lines or lines[0].own:
        return lines
    return [l for p in pieces(lines) for l in p]


ROMAN = r"[ivxlcdm]+"
NOTE = re.compile(r"^\s*(\d{1,3}|[*†‡§¹²³⁴⁵⁶⁷⁸⁹⁰①-⑳]+|[®°™'’‘*]{1,2}\d?)[\s.)]*(?=\S)")


def notes_start(lines):
    """Notes at the foot are set smaller and closer together, after a little space.
    All three have to be true. Returns the height at which they start, or None."""
    some = sorted((l for l in lines if len(l.text) >= 12), key=lambda l: l.y0)
    step = {}
    for l in some:
        under = [k.y0 - l.y0 for k in some if k.y0 > l.y0 + 0.5 * l.h and min(k.x1, l.x1) - max(k.x0, l.x0) > 0.5 * min(k.w, l.w)]
        if under:
            step[id(l)] = min(under)
    best = None
    for i in range(4, len(some)):
        above, below = some[:i], some[i:]
        size = median(l.h for l in below) / median(l.h for l in above)
        up, down = [step[id(l)] for l in above[:-1] if id(l) in step], [step[id(l)] for l in below if id(l) in step]
        close = median(down) / median(up) if len(down) > 1 and up else 0.8
        room = (below[0].y0 - max(l.y0 for l in above)) / median(up) if up else 0
        if size < 0.95 and close < 0.9 and room > 1.08 and size + close < 1.8:
            if best is None or size * close / room < best[0]:
                best = (size * close / room, below[0], max(l.y1 for l in above))
    if best is None:
        return None
    # A short first note, such as "1 See p. 9.", stands above the first long one.
    first = best[1].y0
    for l in sorted(lines, key=lambda l: -l.y0):
        if l.y0 < first and NOTE.match(l.text) and l.y0 > best[2] - 0.3 * l.h:
            first = l.y0
    return first - 0.3 * best[1].h


def is_head(first, second, body, top):
    """The first line of a page is its head if it stands apart, or carries the page number."""
    number = re.search(rf"(^|\s)(\d+|{ROMAN})\W*$|^\W*(\d+|{ROMAN})(\s|\W*$)", first.text, re.I)
    capitals = sum(c.isupper() for c in first.text) > 0.6 * max(1, sum(c.isalpha() for c in first.text))
    return bool(number) and (capitals or len(first.text) < 12 or bool(HAN.search(first.text))) and first.y1 < top + 4 * body


def join(lines):
    """Joins lines to paragraphs. Returns the paragraphs and the words whose hyphen was a guess."""
    if not lines:
        return [], []
    left = sorted(l.x0 for l in lines)[len(lines) // 4]
    right = sorted(l.x1 for l in lines)[-(len(lines) // 4) - 1]
    size = median(l.h for l in lines)
    paragraphs, unsure, last = [], [], None
    for l in lines:
        text = l.text.strip()
        new = last is None or (l.x0 > left + 0.6 * size and last.x0 <= left + 0.6 * size + 1) or last.x1 < right - 2.5 * size \
            or l.y0 - last.y1 > 0.9 * size
        if last is not None and re.search(r"[A-Za-zÀ-ɏſ]-$", paragraphs[-1]) and text[:1].islower():
            new = False
        if new:
            paragraphs.append(text)
        elif re.search(r"[A-Za-zÀ-ɏſ]-$", paragraphs[-1]) and text[:1].islower():
            start = re.search(r"\S+$", paragraphs[-1])[0]
            unsure.append(start + text.split()[0])
            paragraphs[-1] = paragraphs[-1][:-1] + text
        else:
            han = HAN.match(paragraphs[-1][-1:]) and HAN.match(text[:1])
            paragraphs[-1] += ("" if han else " ") + text
        last = l
    return paragraphs, unsure


def running_text(lines):
    """Returns the head, the paragraphs, the notes, the margin and the hyphens that were a guess."""
    if not lines:
        return [], [], [], [], []
    if upright(lines):
        order = pieces(lines)[0]
        top = median(l.y0 for l in order)
        out = []
        for l in order:
            if out and l.y0 < top + 0.8 * l.w and out[-1][1]:
                out[-1][0] += l.text
            else:
                out.append([l.text, True])
            out[-1][1] = l.y1 > 0.9 * max(k.y1 for k in order)
        return [], [o[0] for o in out], [], [], []
    if lines[0].words and not HAN.search("".join(l.text for l in lines)):
        lines = cut_at_wide_spaces(lines)
    side, lines = margin(lines)
    parts = pieces(lines)
    flat = [l for p in parts for l in p]
    body = median(l.h for l in flat)
    head = []
    if len(flat) > 2 and is_head(flat[0], flat[1], body, min(l.y0 for l in flat)):
        head = [flat[0].text]
        parts[0] = parts[0][1:]
    start = notes_start([l for p in parts for l in p])
    notes = []
    if start is not None:
        notes = [[l for l in p if l.y0 >= start] for p in parts]
        parts = [[l for l in p if l.y0 < start] for p in parts]
    text, small, unsure = [], [], []
    for group, out in ((parts, text), (notes, small)):
        open_end = False
        for p in group:
            paragraphs, guess = join(p)
            unsure += guess
            # A column that stops in the middle of a sentence goes on in the next one.
            if out and paragraphs and open_end:
                joined, guess = join([Line(out[-1], 0, 0, 100, 10), Line(paragraphs[0], 0, 11, 100, 21)])
                unsure += guess
                out[-1:] = joined
                paragraphs = paragraphs[1:]
            out += paragraphs
            open_end = bool(out) and not re.search(r"[.!?:;。！？：][\"'”’)」』]*$", out[-1])
    return head, text, small, [l.text for l in side], unsure


if __name__ == "__main__":
    for name, part in zip(("HEAD", "TEXT", "NOTES", "MARGIN", "GUESSED HYPHENS"), running_text(lines_of(sys.argv[1], sys.argv[2]))):
        print(f"--- {name}", *part, sep="\n")
