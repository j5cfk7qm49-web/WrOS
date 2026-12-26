# RC37 Safety Nets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Catch a break in start-up, the desk, the lock, backups, updates or Go back soon after a merge, before RC37 changes where writing is stored.

**Architecture:** Seven independent changes to CI, tests and tools, plus one refactor of the Library's crash recovery. No feature changes, and nothing on disk changes format.

**Tech Stack:** GitHub Actions, Nix flake checks, Rust 1.100.1, Python `unittest`, `cargo-llvm-cov`, `coverage.py`.

**Spec:** [RC37 slice 1: safety nets](../specs/2026-12-24-rc37-safety-nets-design.md)

## Global Constraints

- Two pull requests into `development` (owner, 2026-12-24: fewer, bigger ones, because CodeRabbit's
  allowance is shared). The first holds Tasks 1, 2, 3, 4 and 7; the second holds Tasks 5 and 6.
  Each task keeps its own commits. CodeRabbit reviews both.
- No test is removed or weakened. A moved test keeps its body.
- The updater's own code does not change (#268 waits until after RC37).
- The coverage report is never a required check.
- No personal paths, keys or client secrets enter the repository, which is public.
- One local WSL build or VM at a time.
- Tasks 2 and 6 get a line-by-line review before merging.
- Order: 1, 2, 3, 4, 7, then 5 and 6. Tasks 5 and 6 compare against a report built locally with Task 4's packages.

## Review Focus

1. Two merges within an hour: the older VM run finishes, and the newest waiting one runs next (Task 1).
2. A mistyped VM check name fails the run and names the check, instead of passing with nothing run (Task 1).
3. The documented rc35 Go back command still runs one test after the move, not zero (Task 5).
4. Starting WrOS after a crash that RC36 left half-finished still completes it (Task 6).
5. A release script started without its settings stops before it builds, signs or deletes anything (Task 7).

---

### Task 1: VM tests after every merge

**Files:**
- Modify: `.github/workflows/nix-vm.yml`, `docs/CI.md`, `docs/ROADMAP.md:22`, `AGENTS.md:43`
- Create: `os/tests/test_vm_workflow.py`
- Modify: `nixos/pkgs/default.nix:98` (add `test_vm_workflow` to the `python-suite` list)

**Interfaces:**
- Produces: `workflow_dispatch` input `checks`, a space-separated list, or `all` for every check defined with `vmTest` in `flake.nix`.

- [ ] **Step 1: Write the failing tests** in `test_vm_workflow.py`. `VM_CHECKS` is every name matching `^\s*([a-z0-9-]+) = vmTest ` in `flake.nix`, and there must be as many as `flake.nix` has lines with ` = vmTest `, so that no name is missed. `plan(requested)` runs the workflow's plan step with `bash`, as `test_update_workflow.py` runs its steps, and returns the parsed `checks` list.

```python
CORE = ['boot-unlock-login', 'wayland-session', 'desk-session', 'wayland-lock',
        'brain-backup', 'update-goback', 'update-apply-fails']

def test_a_merge_runs_the_core_checks(self):
    self.assertIn('branches: [development]', WORKFLOW)
    self.assertNotIn("'ci/vm-*'", WORKFLOW)
    self.assertEqual(plan(''), CORE)
    self.assertLessEqual(set(CORE), set(VM_CHECKS))

def test_all_runs_every_vm_check(self):
    self.assertEqual(sorted(plan('all')), sorted(VM_CHECKS))

def test_an_unknown_check_is_refused_by_name(self):
    with self.assertRaises(subprocess.CalledProcessError) as caught:
        plan('wayland-sesion')
    self.assertIn('wayland-sesion', caught.exception.stderr)

def test_a_newer_merge_waits_for_the_running_one(self):
    self.assertIn('cancel-in-progress: false', WORKFLOW)
    # And the group line itself: every merge in one group, each run by hand in a group of its own.
```

- [ ] **Step 2:** Run `python3 os/tests/test_vm_workflow.py -v`. Expected: FAIL.
- [ ] **Step 3: Change the workflow.** Push trigger `branches: [development]`; `DEFAULT_CHECKS` is `CORE`; `cancel-in-progress: false`. Of the merges waiting for a running test only the newest is tested, which is enough: it contains the others. The plan step expands `all` and refuses names missing from `flake.nix`. The warm job builds the drivers from the plan step's output instead of repeating the list.
- [ ] **Step 4:** Run the test again. Expected: 4 tests, OK. Then `nix build .#checks.x86_64-linux.python-suite`.
- [ ] **Step 5: Update the three documents.** The core set runs on each merge, `all` at the end of each slice and before release, and `gh workflow run nix-vm.yml --ref <branch> -f checks="..."` replaces `ci/vm-*`. A failed run stops the next merge until it is fixed or shown to be flaky. Show the owner the `ROADMAP.md` line first.
- [ ] **Step 6:** Commit `Run the core VM tests after every merge (#285)`. After merging, confirm that the run on `development` has seven VM jobs, and record its total time in #285.

### Task 2: Updates signed by the wrong key are refused

**Files:**
- Modify: `os/tests/test_nixos_update.py` (tests beside `_make_signed_bundle`, line 118)

**Interfaces:**
- Consumes: `_make_signed_bundle(root, ...) -> (bundle, keyring, signers, moment)`. Each call makes a new key, so two calls in two folders give two signers.

- [ ] **Step 1: Write the tests.** `ours` and `theirs` are two such bundles. The other arguments follow the existing stage test near line 1619.

```python
def test_a_bundle_signed_by_an_unknown_key_is_refused(self):
    # theirs' bundle, checked with our keyring and our pins
    for call in (review, stage):
        with self.subTest(call=call.__name__), self.assertRaises(ValueError):
            call(theirs.bundle, keyring=ours.keyring, signers=ours.signers)
    self.assert_nothing_staged()

def test_a_known_key_that_is_not_pinned_is_refused(self):
    # their key is in the keyring, but only ours is pinned
    for call in (review, stage):
        with self.subTest(call=call.__name__), self.assertRaisesRegex(
                ValueError, 'update signature is not from a pinned WrOS signing key'):
            call(theirs.bundle, keyring=theirs.keyring, signers=ours.signers)
    self.assert_nothing_staged()
```

`stage` passes the review id obtained with `theirs`' own keyring and pins, so only the signature can stop it. `assert_nothing_staged` checks that the trigger does not exist and that no `staged*` entry is in the state folder. A control in each test shows that the same bundle is accepted with its own keyring and pins.

- [ ] **Step 2: Prove the tests can fail.** In a scratch copy, make `verify_signed_metadata` in `os/scripts/wros-update-engine.py` skip the pin comparison. Expected: the second test FAILS. Discard the copy.
- [ ] **Step 3:** Run `nix build .#checks.x86_64-linux.python-suite` and `.#checks.x86_64-linux.app-suite`. Expected: both pass, with the new tests in the log.
- [ ] **Step 4:** Commit `Test that an update signed by the wrong key is refused (#268)`.

### Task 3: The graphical test uses the real desk

**Files:**
- Modify: `tests/driven.rs:595-860`, `nixos/pkgs/rust-packages.nix` (comments at 182 and 239), `docs/TESTING.md:161-167`, `docs/CI.md:4`, `docs/GRAPHICAL_TRIAL.md:25`

- [ ] **Step 1: Change the test.** Rename it `the_wayland_window_draws_and_saves_unicode_without_a_terminal_reader`; gate it on `target_os = "linux"` only; use `Home::new("wayland")` and `WROS_SESSION=wayland`; change "no first GL frame" to "no first frame". Every other assertion stays: the saved text `Window Café Ω. colemak é `, the private driver tree, and the headless warmth refusal.
- [ ] **Step 2:** Run `nix build -L .#checks.x86_64-linux.rust-driven-suite`. Expected: PASS, with the new name in the log. If the Wayland window behaves differently, treat it as a finding about the shipped session: diagnose it, and don't loosen the assertion.
- [ ] **Step 3: Prove it uses the Wayland backend.** In a scratch copy, make `Backend::wayland()` return an error. Expected: the test FAILS.
- [ ] **Step 4:** Update the documents. The suite keeps building with `gui-wgpu`, so that code still compiles until #270 is decided.
- [ ] **Step 5:** Commit `Run the driven window test on the Wayland session (#284)`.

### Task 4: Coverage report

**Files:**
- Create: `.github/workflows/coverage.yml`, `tools/coverage-summary.py`, `os/tests/test_coverage_summary.py`
- Modify: `nixos/pkgs/rust-packages.nix`, `nixos/pkgs/app-tests.nix`, `nixos/pkgs/default.nix`, `flake.nix` (packages), `docs/CI.md`

**Interfaces:**
- Produces: packages `coverage-rust` (`$out/rust.json`, from `cargo llvm-cov --json`) and `coverage-python` (`$out/python.json`, from `coverage json`), each with `$out/seconds.txt`. They are packages, not checks, so release qualification doesn't run them.
- Produces: `python3 tools/coverage-summary.py RUST_JSON PYTHON_JSON [--before RUST_JSON PYTHON_JSON]`, which prints Markdown.

- [ ] **Step 1: Write the failing test** with two small made-up reports.

```python
def test_summary_lists_areas_and_the_least_covered_files(self):
    text = summary(RUST, PYTHON)
    self.assertIn('| crates/grimoire-brain | 50.0% | 5 of 10 |', text)
    self.assertIn('| os/scripts | 25.0% | 1 of 4 |', text)

def test_before_and_after_lists_only_files_that_lost_lines(self):
    text = summary(RUST, PYTHON, before=(RUST_BETTER, PYTHON))
    self.assertIn('crates/grimoire-brain/src/a.rs: 8 to 5 lines', text)
    self.assertNotIn('b.rs', text)
```

- [ ] **Step 2:** Run `python3 os/tests/test_coverage_summary.py -v`. Expected: FAIL.
- [ ] **Step 3: Write `summary(rust: dict, python: dict, before: tuple[dict, dict] | None = None) -> str`** and its command line. Areas are `crates/<name>`, `src`, `os/scripts`, `nixos/scripts` and `tools`.
- [ ] **Step 4: Add the two packages.** Rust: the `rust-suite` environment with `rustToolchain.override { extensions = [ "llvm-tools" ]; }` and `cargo-llvm-cov`, running the workspace tests. Python: the `app-suite` environment with `coverage` around `tools/nix-python-suite.py`, using `patch = subprocess` so that scripts the tests start are counted. If some can't be counted, the summary says which.
- [ ] **Step 5: Add the workflow.** It runs on push to `development` and by hand, writes the summary to the run page and keeps the JSON files for 90 days. It uses the same read-only Cachix setup as pull requests in `nix-ci.yml`.
- [ ] **Step 6:** Build both packages, run the test, and commit `Report test coverage on development (#281)`. After the first run, record the figures and times in #281.

### Task 5: Brain's tests in four programs instead of 48

**Files:**
- Move: 45 files from `crates/grimoire-brain/tests/*.rs` to `crates/grimoire-brain/tests/brain/`
- Create: `crates/grimoire-brain/tests/brain/main.rs`
- Stay: `graph_query_text_no_copy.rs` (its own allocator), `writer_lock.rs` and `benchmark.rs` (they start processes, and a child can briefly hold another test's writer lock)
- Modify: `docs/RELEASE_CHECKLIST.md:44-52`, `docs/TESTING.md:6`

- [ ] **Step 1: Record the tests before the move.** With `--features qualification`, and again with no features, save the sorted output of `cargo test -p grimoire-brain --tests --locked -- --list`, plus the same with `--ignored`.
- [ ] **Step 2: Move the files** with `git mv`. `main.rs` holds only one `mod` line per file and a comment on why three files stay outside. The files keep their own `#![cfg]` lines.
- [ ] **Step 3: Compare the lists.** With the `<file>::` prefix removed, the names and counts must match in both configurations, ignored tests included.
- [ ] **Step 4: Fix the documented commands.** The Go back check becomes `--test brain graph_publication::shipped_rc35_round_trips_journal_only_and_checkpoint_stores -- --ignored --exact`; the Library command becomes `--test brain library::`. Run each with `--list`. Expected: 1 test for the first and more than 0 for the second.
- [ ] **Step 5:** Run `nix build` for `rust-suite` and `rust-suite-no-audio`, then the new program ten times in a row. Expected: all pass. A test that fails only in the shared program gets diagnosed; if it needs a process of its own, it moves back out with a comment saying why.
- [ ] **Step 6:** Compare coverage with Task 4's report. Expected: no Brain file loses lines. Commit `Build Brain's tests as one program (#282)` with the before and after build times.

### Task 6: One copy of the Library's crash recovery

**Files:**
- Create: `crates/grimoire-brain/src/bounded_store/publication.rs`
- Modify: `crates/grimoire-brain/src/bounded_store.rs` (`mod publication;`), `bounded_store/epub.rs`, `bounded_store/filing.rs`

**Interfaces:**
- Produces, all `pub(super)`:
  - `struct Rules { intent: &'static str, damaged: &'static str, occupied: &'static str, folders: &'static [&'static str], noun: &'static str }`, with one constant in each of `epub.rs` and `filing.rs`. `folders` is `["Books"]` for EPUBs and `["Books", "Audio"]` for other media; `noun` keeps today's error wording.
  - `struct Inode { device: u64, number: u64 }`, with the same serialized fields.
  - The bodies that are identical today: `valid_component`, `names`, `optional_dir`, `backup_path`, `exchange_entries`, `sync_after_swap`, `fingerprint`, `filing_details`.
  - The bodies that differ only by constants, folders or wording, now taking `&Rules`: `parent`, `name_holds`, `is_unrelated`, `clear_intent`, `verify_backup`. `verify_backup` takes the caller's `verify_path` as a parameter, because `filing.rs` limits sizes by kind.
  - `TestHook`, `run_test_hook` and the hooks those functions use: `AFTER_REPLACEMENT_STAGED`, `BEFORE_BACKUP_SWAP`, `FAIL_SYNC_AFTER_SWAP`.

- [ ] **Step 1: Add two tests, before any refactoring,** one in each file's test module: `an_interrupted_rc36_move_is_finished_on_open`. Each writes a literal JSON intent file under today's name (`.wros-epub-publication-v1` or `.wros-media-publication-v1`), copied from what the current code writes with only the device, inode and hash filled in. It opens the store, then asserts that the file is at its new path, `files/<sha256>` still holds the original bytes, and the intent file is gone. Expected: PASS on the current code. Commit.
- [ ] **Step 2: Move the identical bodies** and `Inode`. Run `cargo test -p grimoire-brain --features qualification --locked`. Expected: PASS with no test edited except its `use` lines. Commit.
- [ ] **Step 3: Move the bodies that differ only by `Rules`.** Same command, same expectation. Commit.
- [ ] **Step 4: Leave the rest where they are, each with a one-line comment on the difference:** `move_file` and `matches_inode` (different detach steps and checks), `existing_readable` (two matching names are an error for EPUBs and "not found" for other media), `verify_path` (size limits and cancelling), `write_intent` (EPUBs can replace an intent), `filing` and `set_filing` (different arguments), `require_inode` (follows `matches_inode`).
- [ ] **Step 5:** Run `rust-suite`, `rust-suite-no-audio` and the `brain-backup` and `epub-reader` VM checks. Compare coverage: no recovery line that was covered becomes uncovered.
- [ ] **Step 6:** Commit `Share the Library's crash recovery between EPUBs and other files (#273)`. The pull request lists each moved function beside both originals for the line-by-line review.

### Task 7: Release scripts in the repository

**Files:**
- Create: `tools/release/` with `README.md`, `settings.sh`, `sync-src.sh`, `build.sh`, `release-build.sh`, `qualify.sh`, `sign-thin.sh`, `channel-check.sh`, `iso-checks.sh`, `iso-boot-check.sh`, `rufus-stick.sh`, `steps.sh`, `space.sh`, `nix-cleanup.sh`, and `check.sh` (from `rc36-work`)
- Create: `os/tests/test_release_scripts.py`
- Modify: `nixos/pkgs/default.nix:98`, `tools/nix-gates.sh:16`, `CLAUDE.md:87`, `docs/UPSTREAM.md:30`

**Interfaces:**
- Produces: `settings.sh`, sourced by every script. It reads `${XDG_CONFIG_HOME:-$HOME/.config}/wros-release.env` if present, then requires what the script names. Settings: `WROS_WORK` (folder holding `rcNN` and `rcNN-release`), `WROS_BUILD_TREE`, `WROS_LOCK`, `WROS_BASELINES`, `WROS_KEYS`, `WROS_CLIENTS`, `WROS_TAGS_REPO`, `WROS_GIT`. None has a default.

- [ ] **Step 1: Write the failing tests.**

```python
def test_no_personal_paths_or_secrets(self):
    for path in RELEASE.iterdir():
        text = path.read_text(encoding='utf-8')
        self.assertNotRegex(text, r'/mnt/[a-z]/Users/|[A-Z]:\\Users\\|/home/\w+', path.name)
        self.assertNotRegex(text, r"""PRIVATE KEY|GOCSPX-|client_secret["']?\s*[:=]\s*["']?[\w-]""", path.name)

def test_a_script_without_its_settings_stops_first(self):
    # an empty HOME, and a PATH whose nix, sudo, gpg and rm only record that they ran
    for name in ('build.sh', 'release-build.sh', 'qualify.sh', 'sign-thin.sh', 'channel-check.sh'):
        with self.subTest(name):
            run = self.run_script(name)
            self.assertNotEqual(run.returncode, 0)
            self.assertIn('WROS_', run.stderr)
            self.assertEqual(self.recorded_commands(), [])
```

- [ ] **Step 2:** Run `python3 os/tests/test_release_scripts.py -v`. Expected: FAIL.
- [ ] **Step 3: Copy the scripts and replace each fixed path with its setting.** Scripts find each other through their own folder. `check.sh` takes `LD_PRELOAD` from `nix build --print-out-paths nixpkgs#libeatmydata` instead of a fixed store path. Behaviour is otherwise unchanged. The gates' `shellcheck` line covers `tools/release/*.sh`.
- [ ] **Step 4:** Run the tests and `nix develop -c bash tools/nix-gates.sh`. Expected: OK.
- [ ] **Step 5: Compare with the old scripts.** With a settings file outside the repository, run old and new `qualify.sh` with `ONLY=initrd-stable`, stopping before the release step, and `channel-check.sh` with `NEW=36 LAPTOP=35` against the live channel. Expected: the same results.
- [ ] **Step 6:** Move the guide, pointing `CLAUDE.md` and `docs/UPSTREAM.md` at `tools/release/README.md`. The outside folder stays until RC37 has been released with the new scripts. Commit `Keep the release scripts in the repository (#280)`.

---

## After the last task

- [ ] Run `nix-vm.yml` on `development` with `checks=all`. Expected: every VM check passes.
- [ ] Comment on #268, #273, #280, #281, #282, #284 and #285 with what landed. They close after RC37 is released and checked.
- [ ] Start the Grimoire 0.10.1 merge.
