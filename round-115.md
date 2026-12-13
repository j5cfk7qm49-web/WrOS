# WrOS, Neon round 115: independent review of Brain session 11 (round 108): connections, schema and the query editor

You are a second reviewer. Another worker built this; you check it. Base: branch `neon/brain-s11-r108` at
`1e97157` of the public repo https://github.com/j5cfk7qm49-web/WrOS. Work on a local branch
`neon/review-r115`.

## Context

Read `AGENTS.md`, `CLAUDE.md`, and `round-108.md` on the `neon/prompts` branch (the brief it was built from), its report `neon-r108/NEON_REPORT.md`, and the design `docs/superpowers/specs/2026-12-11-brain-outliner-design.md` (session 11). The change under review is `git diff ef8d222..56a3be2`
(the base `ef8d222` is in the same branch history; `56a3be2` is the last code commit, `1e97157` only adds the report).

## What to do

Look for real defects in that change: wrong behaviour, data loss or silent rewrite of saved notes,
something rc35 ("Go back") can no longer read, a crash or panic on input a writer can produce, a key
that does something other than its help says, a race, or an unbounded loop or allocation on the
input thread. Skip style, naming and refactors.

For each defect: write a test that fails on `1e97157`, then the smallest fix that makes it pass,
inside the files the change already touches. If the fix would need other files, a format change or a
design decision, describe it and stop for that one. Finding nothing is a fine result: then say which
paths you checked and how.

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/*`,
`flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check`; `cargo clippy -p grimoire-brain --all-targets -- -D warnings`;
`cargo test -p grimoire-brain`; then the Outline tests in `cargo test -p grimoire-tui --bin grimoire outline` and `ui_tests`. Known sandbox-only failures in the app tests: lexicon, prose,
unreadable-file tests when running as root, `colour_process` and `compositor_warmth` tests that need
host tools. Report every other failure.

`NEON_REPORT.md` opens with a table: defect, how bad (data / wrong behaviour / minor), the test, whether
it failed first, fixed or not. Then what you checked and found sound.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b <branch>`;
fetch more history only if the diff needs it). Use `CARGO_TARGET_DIR=/tmp/target`, build with `-j2`,
and delete test binaries you no longer need before building another crate. If `/tmp` is short, set
`TMPDIR=/dev/shm` for tests.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on the branch named
above. Make no zip. Your final reply must hold everything, because only the reply text reaches the
supervisor: first `NEON_REPORT.md` in full, then the output of `git format-patch --stdout <base>..HEAD`
in one fenced `diff` block (split it into several numbered blocks if it is long, and say how many).
No credentials, and never ask for any.
