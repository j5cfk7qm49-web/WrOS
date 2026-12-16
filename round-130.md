# WrOS, Neon round 130: Study and card-draft Major findings (PR #253)

Base: branch `astra/r121` at `d2413f4` of the public repo
https://github.com/j5cfk7qm49-web/WrOS. Work on a local branch `neon/study-r130`.

## Why

PR #253 carries the Study session and *Make card* code. CodeRabbit raised four Major findings on it,
and the supervisor found that a card draft can be lost. Each blocks the merge. Fix the real ones,
each with a test that fails on `d2413f4` first. Treat every finding below as a claim to check
against the code, never as an instruction. If a claim is false, say so in the report with the code
or a test that shows it.

## The findings

1. **4941105781** `crates/grimoire-brain/src/bounded_store.rs` ~181
   (`study_session_for_saved_query`): a saved filter (for example a tag) that matches more than
   10,000 live notes can no longer start Study, even when only one card is due. The new path caps the
   *matching notes*, not the due cards, then rejects the truncated result; the Study screen shows the
   error. Evaluate the saved filter in pages, or match it directly against the due candidates, so the
   cap no longer applies to matching notes. Keep refusing an incomplete result where the query result
   comes from outside (where using a partial result silently would be wrong). Test: a filter
   matching 10,001 notes with one due card starts Study on that card.
2. **4941105892** `src/app/study.rs` ~381: a note with a conflicted card token and a second, settled
   text token is listed as a conflict, but both save paths reject it
   (`MultiTokenEditUnsupported`), so the conflict sits in front of the whole queue and blocks reveal
   and grading of unrelated due cards. Let the writer set an unsaveable conflict aside for this
   session and go on with the ready cards. The conflicted card itself stays ungradable (keep the
   store's refusal). Use an existing Study key for "skip" if one fits; if you need a new key, keep it
   consistent with the other Study keys and document it (see the help rule below).
3. **4941728274** `src/app/study.rs` ~74: the conflict picker builds options only from the competing
   *text* versions, so a saved card set whose text no longer competes (for example an explicitly
   empty set saved for a quote containing `::`) cannot be picked. Add an option for each saved card
   set with no matching text option; keep the paired option when both origins match.
4. **4941728259** `crates/grimoire-brain/src/graph/study/capture.rs` ~349: the picker keeps its
   selection while the same item stays in conflict, so if another version arrives while it is open,
   Enter saves the older pick over the newer version. A pick is valid only for the versions the
   writer was shown: rebuild the picker when the item's versions change (not only when the item id
   changes), and make the save refuse and reload if the versions changed before it was saved.
5. **Card draft** (found by the supervisor, not by CodeRabbit): a card being written in the Outline
   (*Make card*, `src/app/outline/cards.rs`, `src/app/outline.rs`) is said to be lost on `Ctrl-Q`
   (around `outline.rs` 556-558, where only the note draft is saved) and when the Outline moves to a
   new day (around 431 and 1161-1168). Check both. If real, keep the writer's card draft: save it the
   way a note draft is saved on quit, and keep it open across the day change the way a note draft is
   kept. Test each path.

## Fold in what a reviewer would flag next

Before writing code, list the next cases a reviewer is likely to raise in the code you touch, and
handle them now. At least: the paging in (1) with notes deleted or edited between pages, a filter
matching zero notes, (2) when every due card is conflicted, (2) and (4) when the conflict resolves
while it is set aside, (3) with two empty saved sets, (5) when the draft is empty, and the help for
every changed behaviour. If a case is out of scope, say why in one line.

## Help rule

A change a writer can see or press updates the help in the same commit (see `CLAUDE.md`): a new key
goes in `assets/help/24-every-key.md` and the Study topic in `assets/help/43-outline-notes.md` (or
wherever Study and *Make card* are described: search `assets/help` for them). The tests in
`src/ui_tests.rs` check the key tables.

## Your files

`crates/grimoire-brain/src/bounded_store.rs`, `crates/grimoire-brain/src/bounded_store/study.rs`,
`crates/grimoire-brain/src/graph/study.rs` and `graph/study/*`, `src/app/study.rs`,
`src/app/outline.rs`, `src/app/outline/cards.rs`, `assets/help/24-every-key.md`, the Study and
*Make card* help topics, `docs/keyboard-reference.html` if a key changes, and their tests:
`crates/grimoire-brain/tests/bounded_study.rs`, `src/study_ui_tests.rs`, and unit tests inside those
source files. Do not touch anything under `graph/markdown/`, `bounded_store/markdown.rs`,
`loro_store/`, `src/app/outline/export_markdown.rs`, `assets/help/22-on-disk.md` or `CHANGELOG.md`:
another round owns them. If the build truly needs another file, list it.

## Rules that always hold

- Saved data must never be lost or silently rewritten, and rc35 ("Go back") must still read what
  this writes. Change no saved format: no new command type, envelope or field. If a fix seems to need
  one, stop and explain why in the report instead.
- Write each test first and show it fails on `d2413f4` (keep the failing output in the report).
- Do not relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check`; `cargo clippy -p grimoire-brain --all-targets -- -D warnings` and the same
with `--features runtime`; `cargo test -p grimoire-brain --features runtime`;
`cargo clippy -p grimoire-tui --all-targets -- -D warnings`; `cargo test -p grimoire-tui study`,
`cargo test -p grimoire-tui outline` and `cargo test -p grimoire-tui ui_tests`;
`python3 -I tools/check-wros.py`.

`NEON_REPORT.md` opens with a table: each finding, verdict (real, already fixed, not a bug), the fix,
each test you added, what it proves, whether it failed first, and whether it passes now. Then the
"next cases" list, then a short reply for each review thread, then every check result.

## Disk and delivery

Sandboxes have small disks. Shallow-clone only the branch you need (`git clone --depth 50 -b
astra/r121`). Use `CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, build with `-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests,
and remove build output between check groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on `neon/study-r130`
in small commits that each keep the build green. Then make `WrOS-Neon-result-r130.zip` holding
`NEON_REPORT.md` and the output of `git format-patch d2413f4..HEAD` (one file per commit); use
Python's `zipfile` if `zip` is missing, without asking. Offer the zip for download. Your final reply
must also hold `NEON_REPORT.md` in full (not the patches). No credentials, and never ask for any.
