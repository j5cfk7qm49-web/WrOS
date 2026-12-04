# WrOS, Neon round 24: fsrs 7 for Study

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `neon/base-r24` (development plus your rounds 22
and 23, applied as you sent them):

```sh
git clone --branch neon/base-r24 --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros24
cd wros24 && git log -1 --format=%H   # must print a4a89bfaaf7cefaedcddbbf39f33a93caa0b3d87
```

Read `CLAUDE.md`, `AGENTS.md` and `docs/UPSTREAM.md` first. Codex checks your work, then Claude
reviews it. `Cargo.toml` and `Cargo.lock` changes are allowed for `fsrs` only. Off limits:
`flake.*`, `nixos/`, `crates/crossterm-upstream/`, and Brain's storage format beyond what this task
needs.

## 1. The owner's decision (2026-12-04)

From your round 18 facts, the owner chose **"Take fsrs 7"**: FSRS-7 schedules for every card from
rc36, accepting a one-time shift in due dates (your example: four Good answers went from 2, 14, 47,
132 days to 5, 23, 61, 154 days). **Go back** to rc35 replays the same review log with 6.6.2 and shows
the old dates; that is accepted.

## 2. Do

1. **Bump** `fsrs` `=6.6.2` to `=7.0.0` in `crates/grimoire-brain/Cargo.toml` and `Cargo.lock`
   (`python3 tools/upstream-crates.py --check` must still pass; list every transitive change).
2. **Code:** `crates/grimoire-brain/src/review.rs` builds `MemoryState { stability, difficulty }`
   (around line 301); FSRS-7 adds `stability_fast`. Carry it through `Schedule` and the replay, using
   FSRS-7's own default parameters. Find every place schedule state is stored or sent (Brain's
   journal, snapshots, sync, backups, the app's Study and Review panes). If any stored record gains a
   field, make it optional (`#[serde(default)]`) so **rc35 still reads what rc36 writes and rc36 reads
   what rc35 wrote**. Prefer recomputing from the review log over storing new state.
3. **Tests:** replay determinism on FSRS-7 (the same log gives the same dates twice); rc35-written
   records open on rc36 and the reverse (a fixture written with the old shape, and one with the new
   shape read by the old struct definition if you can express it); update the existing review tests
   deliberately and list every changed expectation, old and new, with a few full histories so the
   owner can see the shift.
4. **Help and CHANGELOG:** the Study/Review help topic if it describes intervals; CHANGELOG under
   `## 0.1.0~rc36`: "Study uses FSRS-7. Due dates move once when you update; going back to rc35 shows
   the old dates."

## 3. Checks

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, all
`grimoire-brain` tests (default, `--features runtime`, and the `qualification` tests that run in
reasonable time), and the app's Study and Review tests, unpiped.

## What to return

`WrOS-Neon-result-r24.zip` offered as a download here (patches including `Cargo.lock`,
`NEON_TESTS.txt`, `NEON_REPORT.md` with the stored-state findings, the compatibility choice, and
every changed expectation). Also paste NEON_REPORT.md in the chat.
