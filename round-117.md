# WrOS, Neon round 117: plan the app side of Brain sessions 14 to 16

Planning only: write no product code. Base: branch `sprint/brain-outliner` at `cd49943` of the public
repo https://github.com/j5cfk7qm49-web/WrOS.

## Context

Read `AGENTS.md`, `CLAUDE.md` and the approved design
`docs/superpowers/specs/2026-12-11-brain-outliner-design.md`, above all the "Build order" rows for
sessions 14 (study adapter and card capture), 15 (Markdown export and readable copy) and 16 (WrOS
export, isolated restore, authority boundary), and every section those rows depend on. The Brain crate
already has `graph/study`, `graph/markdown` and `graph/bundle`, but the app (`src/`) does not call
them yet. Another worker is fixing review findings inside those three modules right now, so their
details may move.

## What to write

`NEON_REPORT.md` with, for each of sessions 14, 15 and 16:

1. What the spec says the writer can do, in plain words, and which tests the spec asks for.
2. What the Brain crate already provides (functions and types, with file and line), what is missing
   there, and whether each spec test already exists.
3. How a terminal writer reaches it: the menu row, key and help page, following the existing
   patterns in `assets/help/24-every-key.md`, `27-the-menu.md` and the Outline and Study code. List
   every product or design question the spec leaves open as a question for the owner, with your
   suggested answer, rather than deciding it.
4. One worker brief (in the style of `round-111.md` on the `neon/prompts` branch): base, files owned,
   off limits, red tests first, checks. Make the three briefs' file sets disjoint from each other and
   say which shared files (such as `src/app/outline.rs` or `bounded_store.rs`) each would add only
   small hooks to.
5. Risks: anything that could lose or silently rewrite saved notes, or that rc35 could not read.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b <branch>`;
fetch more history only if the diff needs it). Use `CARGO_TARGET_DIR=/tmp/target`, build with `-j2`,
and delete test binaries you no longer need before building another crate. If `/tmp` is short, set
`TMPDIR=/dev/shm` for tests.

You are read-only on GitHub: do not push, comment or open PRs. Make no zip. Your final reply must hold everything, because only the reply text reaches the
supervisor: first `NEON_REPORT.md` in full, and no patches.
No credentials, and never ask for any.
