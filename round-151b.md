# WrOS, Neon round 151b: carry on with the reader and library queue

Your round 151 is applied and pushed, thanks: all seven drop-inbox fixes, including the compile fix.
**Start from the current `origin/neon/sweep-r150`** (it now holds your round 151 commits).

Carry on down the same brief, `round-151.md` on this branch, from where you stopped:
- `A08-drops`: `MAJ-C-003`, `CR249-051`, `CR249-058`, `RB249-004`, `CR249-067`, `CR249-035`
- `C02-help-routing`: `RB249-001`, `RB249-002`, `CR251-007`, `CR253-007`, `CR253-021`, `CR249-020`

Leave `A01-epub-links` and `A07-filing` alone: another Neon session has them now.

**Saved formats:** do not add, remove or rename fields in any file WrOS saves. If a fix needs that,
stop on that finding and say so in the report. (Your CR249-053 receipt fields are waiting on the owner.)

Everything else follows `round-151.md` and `queue.md`: take as much as you can, package with
Python's `zipfile` as `WrOS-Neon-result-r151b.zip`, with
`git format-patch origin/neon/sweep-r150..HEAD`, target dir `/tmp/target-r151b`.
