# RC37 slice 1: safety nets

Approved by the owner on 2026-12-24. This is the first of RC37's six slices. Later slices change
where writing is stored, so the checks that protect it come first.

## Intent

RC37 moves the writer's books into a new store and merges Grimoire 0.10.1, which conflicts in about
93 files. Before either starts, a break in start-up, the desk, the lock, backups, updates or Go back
should show up within hours of a merge, not at release.

**Goals:** the riskiest checks run without anyone remembering to; known gaps in them are closed; the
Brain tests and the release steps are easier to work with.

**Non-goals:** new features, removing tests, and reworking the updater (#268), the Debian folder
(#269) or the Python terminal tests (#283). Those three wait until after RC37.

**It has failed if** a check is weaker afterwards, a merge is blocked by a report meant only to
inform, or the Library loses a file.

## What changes

The items go into `development` in two pull requests: items 1 to 4 and 7, then items 5 and 6.

1. **VM tests after every merge (#285).** A push to `development` runs a core set (of merges that wait for a running test, only the newest): `boot-unlock-login`,
   `wayland-session`, `desk-session`, `wayland-lock`, `brain-backup`, `update-goback` and
   `update-apply-fails`. The full set of 32 runs by hand at the end of each slice and before release.
   A run can be started for any branch with a list of checks, so `ci/vm-*` branches are no longer needed.
2. **Wrong-key updates are refused (part of #268).** Tests that run in `app-suite` sign a bundle with a
   key WrOS doesn't trust, and check that the NixOS updater refuses it at review and at staging. The
   updater's code does not change. Today only `os/tests/test_update.py` checks this, and CI skips it.
3. **The graphical test uses the real desk (#284).** The test in `tests/driven.rs` runs the Wayland
   session instead of the diagnostic wgpu window. It keeps its Colemak, compose and save checks.
4. **Coverage report (#281).** A CI job on `development` records which Rust and Python lines the tests
   reach and how long each suite takes. It is never a required check.
5. **Brain tests in fewer programs (#282).** The 48 files in `crates/grimoire-brain/tests` become
   modules of one test program. Test bodies move unchanged and the number of tests must match.
   Three files stay separate: `graph_query_text_no_copy.rs` replaces the memory allocator for its whole
   process, and `writer_lock.rs` and `benchmark.rs` start other processes. Merging overlapping tests is left for later, because slice 2 replaces part of what they cover.
6. **One copy of the Library's crash recovery (#273).** `bounded_store/epub.rs` and
   `bounded_store/filing.rs` share 22 function names, and at least 14 of those bodies are the same or
   nearly so. The shared steps move into one module. Functions that really differ keep their
   differences, each written down. Files on disk do not change. Review is line by line, and the
   existing crash tests pass unchanged before and after.
7. **Release scripts in the repository (#280).** The scripts and guide in the outside work folder move
   to `tools/release/`, taking their folders as settings. They contain no personal paths, keys or
   client secrets. `CLAUDE.md` and `docs/UPSTREAM.md` point to them.

Items 5 and 6 come after item 4, so coverage can be compared before and after. The Grimoire 0.10.1
merge follows this slice.

## Approaches considered

| Question | Chosen | Why not the others |
|---|---|---|
| When VM tests run | Core set on each merge, full set at slice ends | Nightly: GitHub reads schedules only from the default branch, `main`, so one would start, or change, only at a release. Full set on each merge: 32 machines for every change |
| Brain tests | Move unchanged | Merging duplicates now would spend effort on code slice 2 replaces |
| Crash recovery | Shared module | Leaving two copies means every fix is made twice. Rewriting it risks files for no gain |

## Limits

- A failed VM run reports after the merge, not before it. The next merge waits until it is fixed or
  shown to be a flaky test.
- The core set takes roughly an hour. That is an estimate from recent runs: about 23 minutes of
  preparation, then up to 47 for the longest test, side by side.
- These tests run on virtual machines. They don't replace the laptop checks.

## Left to the builder

The coverage tools and report format, and module names.
