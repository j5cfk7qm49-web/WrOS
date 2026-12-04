# WrOS, Neon round 20: which open issues are already fixed (report only)

## 0. Tools and source

Same sandbox as round 18. Use your round-19 clone (base `e1db4ae2`, branch `neon/base-r19`), and
`git fetch --tags origin` so the release tags `v0.1.0-rc30` … `v0.1.0-rc35` are there. Read
`CLAUDE.md`, `AGENTS.md` and `docs/ROADMAP.md` first. **Report only: change no files, return no
patches.** Codex checks your report, then Claude acts on it.

## 1. Why

Issues stay open after their fix ships, and then work gets planned twice (round 19 was #183, which
your round 1 had already done in `9cc79320`, shipped in rc34). AGENTS.md says an issue is closed
only after release and the owner's check on the laptop, so Claude needs to know which open issues
are fixed, in which release, and what the owner should check.

## 2. Do

For every open issue on https://github.com/j5cfk7qm49-web/WrOS/issues (read them through the
public web pages or the GitHub API without a token; never sign in or use a key):
1. Find the commits that address it (`git log --all --grep '#NNN'`, the issue's comments, and the
   code it names; a fix may not mention the number, as `9cc79320` didn't).
2. Say which release first contains each fix (`git tag --contains <commit>`, the first
   `v0.1.0-rcNN`), or "only on development", or "not fixed".
3. Compare what the issue asks for with what the code does now, point by point: done, partly done
   (what's missing), or not done.
4. Give the laptop check the owner would do to confirm it, in one short line.

## What to return

`WrOS-Neon-result-r20.zip` with one file, `NEON_REPORT.md`: a table with one row per open issue
(number, title, status, fixing commits, first release, what's missing, the owner's check), then a
short list of issues you think can be closed once the owner checks, and any you think are
duplicates. Offer it as a download in this chat.
