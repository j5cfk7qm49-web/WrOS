# Storage test for the merged editor update: results

Run 2026-12-17 in NixOS-WSL on the coordinator's PC, pinned to two CPU cores (`taskset -c 0,1`),
one process per step. Raw results: `results-2026-12-17.jsonl` beside this report. An earlier run is discarded
(it measured an older binary after a failed build, and its queries weren't equivalent; see the
commit history on this branch).

**Read every timing as relative, not absolute.** The HP Stream's CPU (Celeron N4000) is several
times slower than this PC's and its encrypted eMMC far slower than this SSD. Disk and memory sizes
carry over; milliseconds don't. For scale: rc25's Brain store on the HP Stream itself, with 50,000
notes, opened in 414 ms and searched in 43 ms at p95 (`docs/evidence/rc25-brain-alternatives.md`).
A run of this test on the laptop is still to do.

## What was tested

- **Writing (the truth):** a 150,000-word manuscript (164,816 words, 30 chapters) typed word by word
  over 600 days: 17,402 commits, 5 deletions a day. A marker sentence is typed on day 100 and
  deleted on day 101, to see whether deleted text survives. At day 560 a second device goes
  offline and writes 20 sentences, then merges back. History is trimmed at day 570.
  Engines: Loro 1.21.1, Yrs 0.28.2 (with and without garbage collection), Automerge 0.12.0,
  and SQLite as the truth (one row per chapter, a history table).
- **Notes (the query side):** 50,000 linked notes, 200,000 typed links (30% to 500 hub notes),
  500 tags, a 20,000-word vocabulary of rarer words. Engines: SQLite 3 with FTS5 (rusqlite 0.44,
  bundled), LadybugDB 0.23.1 with its full-text add-on built from source, Grafeo 0.6.3 with its
  BM25 text index. All three return the same rows for every query, checked.

## Writing: results

| | Loro | Yrs, GC | Yrs, keep | Automerge | SQLite |
|---|---|---|---|---|---|
| File, full history | 1.34 MB | 1.18 MB | 1.50 MB | **0.39 MB** | 9.4 MB |
| File, trimmed at day 570 | 1.09 MB | no trimming | no trimming | no trimming | 1.48 MB |
| Open the manuscript | 6.6 ms | 11 ms | 12 ms | **703 ms** | **1 ms** |
| Memory to open | 22 MB | 22 MB | 24 MB | **182 MB** | 17 MB |
| Save one sentence (median) | 2.8 ms | 2.9 ms | 3.0 ms | 3.3 ms | 3.2 ms |
| Bytes written per sentence | 184 | **106** | **106** | 227 | **61,553** |
| Offline device merges back | yes, all 20 | yes, all 20 | yes, all 20 | yes, all 20 | **no**: conflict copy |
| ... after trimming | **no** | n/a | n/a | n/a | no |
| Deleted marker still in the file | yes (history) | **no** | yes | (compressed, can't tell) | yes |
| ... after trimming | **no** | n/a | n/a | n/a | no |

What this means:

- **Automerge is out** for the HP Stream: 0.7 s and 182 MB just to open one manuscript, on a fast
  PC. Its file is the smallest, but opening is what a writer waits for.
- **SQLite as the truth can't merge.** A second device's offline work becomes a conflict copy, and
  each sentence rewrites its whole chapter row (61 KB written per sentence; paragraph rows would cut
  that, but merging still wouldn't exist).
- **Loro and Yrs are close.** Both open in about 10 ms, save in about 3 ms, write 100 to 200 bytes per
  sentence, and merge offline work cleanly.
  - **Loro keeps history and can trim it,** which is what the 30-day history and named versions need.
    Trimming really forgets: the deleted marker is gone from the trimmed file.
  - **The catch, found by this test:** once Loro has trimmed past a point, a device that went offline
    *before* that point can no longer merge in ("required history was trimmed"). For WrOS this means
    trimming at 30 days must wait until every known device has synced past the trim point, or a
    device that comes back after more than 30 offline days gets a conflict copy instead of a merge.
  - **Yrs with GC forgets deleted text immediately** and still merges, but keeps no history at all.
    Versions would have to be separate snapshots WrOS manages itself.

## Notes: results

| | SQLite + FTS5 | LadybugDB | Grafeo |
|---|---|---|---|
| Load 50,000 notes | **1.0 s** | 5.4 s | 5.2 s |
| Memory while loading | **54 MB** | **435 MB** | 216 MB |
| On disk | 48 MB | 137 MB | 52 MB |
| Open | **0.5 ms** | 22 ms | **692 ms** |
| Memory when querying | **18 MB** | 92 MB | 170 MB |
| Backlinks (median) | **0.04 ms** | 0.6 ms | 6.8 ms |
| Two hops out | **0.03 ms** | 1.6 ms | 0.05 ms |
| Tag + type + status filter | **1.5 ms** | 5.3 ms | 3.4 ms |
| Shortest path, up to 4 links | **0.6 ms** (in the app) | 1.2 ms | **timed out (30 s)** |
| Full-text search | 0.06 ms | 1.3 ms | 0.01 ms |
| New note + 4 links, saved | 3.2 ms | 5.8 ms | 0.25 ms* |

\* Grafeo's write isn't synced to disk the same way; not a like-for-like number.

What this means:

- **SQLite is fastest or close on every query and uses the least memory by far.** The one thing it
  doesn't do natively, path finding, takes 0.6 ms as a few lines of app code.
- **LadybugDB works and its queries are fast enough,** but it needs 435 MB of memory to load the notes
  (the HP Stream has 4 GB for everything), nearly 3 times SQLite's disk space, and real packaging
  work: its Rust crate downloads a prebuilt library by default; building from source needed OpenSSL,
  a fix for its bundled Thrift on GCC 16, and rearranging headers; full-text search is a separate
  C++ add-on that otherwise downloads from the vendor's server.
- **Grafeo is pure Rust and fast at simple lookups,** but loads everything into memory (0.7 s open,
  170 MB), and its shortest-path query ran past its 30-second limit whenever no path existed
  (13 of 20 pairs). That may be how I wrote the query, but it didn't finish.

## Recommendation

**Loro for the writing, SQLite (with FTS5) as the read model for everything you search and link.**
That is the shape Brain already has since rc25 (paged Loro with a SQLite projection,
`docs/evidence/rc25-brain-alternatives.md`), and both are already WrOS dependencies (the lock has
Loro 1.20.0 and rusqlite 0.43.0; this test used 1.21.1 and 0.44.0), so the big update adds no new
engine. Writing would move into the same design.

- Use Loro's history for the 30-day edit history and named versions, with one rule from this test:
  **only trim past a point once every known device has synced past it.**
- Keep SQLite a rebuildable index, never the only copy, so it never needs merging.
- **Don't adopt LadybugDB or Grafeo.** Neither does anything WrOS needs that SQLite doesn't do
  faster, smaller and with less memory, and both cost far more memory on a 4 GB laptop.

## Still unknown

- Real timings on the HP Stream's CPU and eMMC (run this test there).
- Whether a different form of Grafeo's path query finishes.
- How Loro behaves at five or ten manuscripts open at once, and with images.
- SQLite with paragraph rows instead of chapter rows (only matters if SQLite were the truth).
