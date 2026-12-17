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
  - **Loro keeps history and can trim it.** Trimming really forgets: the deleted marker is gone from
    the trimmed file.
  - **A device that went offline before the trim point can't merge in afterwards** ("required
    history was trimmed"). A device that synced *after* the trim point merges in fine: a second
    device synced on day 580, ten days after the trim, wrote 20 sentences offline, and all 20 merged
    into the trimmed file. (Separate `history` step, `results-2026-12-17-history.jsonl`.)
  - **Named versions don't survive a trim.** A version marked on day 300 opens from the full file but
    not from the trimmed one ("you cannot switch a document to a version before the shallow
    history's start version"). Kept as its own snapshot instead, that version opened correctly and
    took 268 KB (the manuscript as it was on day 300). So named versions need their own stored
    snapshot, outside the trimmed history.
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

\* I didn't check how durably LadybugDB or Grafeo commit, so their write times may not be
like-for-like with SQLite's (which syncs to disk in this test).

What this means:

- **SQLite is fastest or close on every query and uses the least memory by far.** The one thing it
  doesn't do natively, path finding, takes 0.6 ms as a few lines of app code.
- **LadybugDB works and its queries are fast enough,** but it needs 435 MB of memory to load the notes
  (the HP Stream has 4 GB for everything), nearly 3 times SQLite's disk space, and real packaging
  work: its Rust crate downloads a prebuilt library by default; building from source needed OpenSSL,
  a fix for its bundled Thrift on GCC 16, and rearranging headers; full-text search is a separate
  C++ add-on that otherwise downloads from the vendor's server.
- **Grafeo is pure Rust and fast at simple lookups,** but loads everything into memory (0.7 s open,
  170 MB), and its shortest-path query ran past its 30-second limit on at least one pair (the test stops a
  query at its first error; the other engines found a path for 7 of the 20 pairs). That may be how I
  wrote the query, but it didn't finish.

## Recommendation

**Loro for the writing, SQLite (with FTS5) as the read model for everything you search and link.**
That is the shape Brain already has since rc25 (paged Loro with a SQLite projection,
`docs/evidence/rc25-brain-alternatives.md`), and both are already WrOS dependencies (the lock has
Loro 1.20.0 and rusqlite 0.43.0; this test used 1.21.1 and 0.44.0), so the big update adds no new
engine. Writing would move into the same design.

- Use Loro's history for the 30-day edit history, and **keep each named version as its own
  snapshot** (about the size of the manuscript at that point), since trimming removes older versions.
- **Trimming and devices: your call.** You decided edit history is kept 30 days, then trimmed for
  good. This test shows what that means for a device that's been offline longer than 30 days:
  - **Trim on schedule regardless (what you decided).** A device that was offline more than 30 days
    can't merge its offline work; it comes back as a conflict copy you sort out by hand.
  - **Wait for known devices.** Trim only past the point every device WrOS knows about has synced.
    Merges always work, but one device left in a drawer holds history (and deleted text) on all the
    others until it syncs or you remove it.
  - **Both:** wait for devices up to a limit (say 90 days), then trim anyway.
  I'd lean to the third, but this is a privacy and convenience trade, so it's yours.
- Keep SQLite a rebuildable index, never the only copy, so it never needs merging.
- **Don't adopt LadybugDB or Grafeo.** Neither does anything WrOS needs that SQLite doesn't do
  faster, smaller and with less memory, and both cost far more memory on a 4 GB laptop.

## Still unknown

- What *Forget history* means across devices: trimming on one device while another still holds the
  full history. The other device would keep the deleted text until it trims too, and may send old
  history back when they sync. Needs its own test before the design is final.
- Real timings on the HP Stream's CPU and eMMC (run this test there).
- Whether a different form of Grafeo's path query finishes.
- How Loro behaves at five or ten manuscripts open at once, and with images.
- SQLite with paragraph rows instead of chapter rows (only matters if SQLite were the truth).

## Sources

- Code and results: this folder (`src/text.rs`, `src/graph.rs`, `run.sh`, `results-*.jsonl`) on
  branch `research/storage-bakeoff`.
- Engines: Loro 1.21.1, Yrs 0.28.2, Automerge 0.12.0, rusqlite 0.44.0 (bundled SQLite), lbug 0.23.1,
  Grafeo 0.6.3, all from crates.io; LadybugDB built from its v0.23.1 tag
  (https://github.com/LadybugDB/ladybug) with the `extension` submodule at
  3e6d45bba993dbcb0a2b80921b9fa5f544b44bb6.
- LadybugDB packaging: the `lbug` crate's `build.rs` (0.23.1) uses `LBUG_LIBRARY_DIR` and
  `LBUG_INCLUDE_DIR` when set, otherwise tries `scripts/download_lbug.sh` for a prebuilt library and
  falls back to building from source. Its `include/lbug_rs.h` includes `lbug.h` and `lbug.hpp`
  together, as the release package lays them out. The full-text add-on otherwise comes from
  `INSTALL fts`, which downloads from https://extension.ladybugdb.com/.
- Loro trimming: `ExportMode::shallow_snapshot` and `ExportMode::state_only` in loro-internal 1.21.1;
  the two error messages quoted above are Loro's own.
- Yrs saves: `Doc::observe_update_v1` in yrs 0.28.2, which gives each transaction's own update.
- HP Stream: `docs/HARDWARE_CHECKLIST.md` (Celeron N4000, 4 GB) and rc25's on-laptop Brain results,
  `docs/evidence/rc25-brain-alternatives.md`.

## Trimming across devices and snapshot sizes (2026-12-17, `run.sh history-sync`)

Results: `results-2026-12-17-history-sync.jsonl`, `snapshot-sizes-2026-12-17.txt`. Same 600-day script,
run with 5 deletions a day (normal) and 12 (revision-heavy).

- **Trimmed device meets a full one** (A trimmed at day 570, B kept everything): both directions
  import with nothing pending, and each has the other's new sentences. A stays trimmed after taking B's
  full snapshot (it does not regain deleted text), and B still holds deleted text. Trimming is per
  device: a full device never un-trims a trimmed one, but it keeps its own old text.
- **Two devices trimmed at different points** (570 and 580): both directions merge, texts equal.
- **Sizes at day 600** (bytes, raw / zstd -19):

| | normal (165k words) | revision-heavy (105k words) |
|---|---|---|
| plain text | 1,040,066 / 168,085 | 663,081 / 110,961 |
| Loro state-only snapshot | 537,633 / 369,876 | 348,444 / 241,481 |
| Loro full history | 1,341,357 / 871,552 | 1,237,720 / 824,565 |
| Loro trimmed at day 570 | 1,089,542 | 724,617 |

- A daily snapshot of only the chapters touched that day averages 40% (normal) to 58% (heavy) of a
  whole-manuscript snapshot.
- Full history stays small even for the heavy reviser: 1.24 MB against 0.72 MB trimmed.
- Snapshots are cheapest as compressed plain text (about 170 KB for a full novel), not as Loro
  state snapshots (370 KB compressed).
