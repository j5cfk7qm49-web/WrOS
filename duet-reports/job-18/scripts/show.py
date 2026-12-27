"""Shows the running text of some pages. usage: show.py OUT engine:page ..."""
import sys
from page_text import lines_of, running_text
for a in sys.argv[2:]:
    e, p = a.split(":")
    h, t, n, m, u = running_text(lines_of(f"{sys.argv[1]}/{e}", p))
    print("=====", a, "\nHEAD", h, *("¶ " + x for x in t), "NOTES", *("* " + x for x in n), f"MARGIN {m}", f"GUESS {u}", sep="\n")
