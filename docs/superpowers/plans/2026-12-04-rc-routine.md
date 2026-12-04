# The Routine for Each RC: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put the per-RC routine and the rules for sharing work in `AGENTS.md`, make every agent read it, and add two read-only report scripts for the research steps.

**Architecture:** `AGENTS.md` at the repository root carries the routine (Codex reads it natively; `CLAUDE.md` imports it; the Codex and Neon briefs point to it). Two stdlib-only Python tools print plain-text reports and change nothing: `tools/rc-upstream-report.py` (sources built from source) and `tools/rc-nixpkgs-report.py` (the pinned nixpkgs against its branch head).

**Tech Stack:** Markdown; Python 3 standard library (`urllib`, `subprocess`, `tomllib`, `json`); `git merge-tree`; `nix eval` (nixpkgs report, run in NixOS-WSL); tests in `os/tests/` (unittest, run by the Nix `python-suite`).

**Spec:** `docs/superpowers/specs/2026-12-04-rc-routine-design.md`

## Global Constraints

- No script merges, updates pins, writes to the repository or deletes anything; output is stdout only. Network use is fetching only.
- Standard library only: no new Python packages. Scripts run under `python3 -I`.
- Writing (AGENTS.md, script output): casual, plain, short sentences, no em dashes (CLAUDE.md's house style).
- Every network call has a timeout and a failure becomes a line in the report ("could not check: <reason>"), never a crash.
- Tests make no network calls: network and `git`/`nix` calls go through an injectable function.

## Review Focus

1. No network at all: each source reports "could not check" and the script exits 0. (Task 2, Task 3 tests.)
2. The `upstream` remote is missing (a fresh clone): the Grimoire line says how to add it and the rest still runs. (Task 2.)
3. The conflict preview must leave the checkout untouched, even with uncommitted changes: `git status --porcelain` is identical before and after. (Task 2.)
4. `requirements.lock` lines with hashes, markers or comments parse to the right name and version. (Task 2.)
5. GitHub API rate limiting (HTTP 403) on the nixpkgs branch lookup is reported plainly. (Task 3.)

---

### Task 1: `AGENTS.md`, and every agent reads it

**Files:**
- Create: `AGENTS.md`
- Modify: `CLAUDE.md` (the "In WrOS" section: add the import line `@AGENTS.md` and one sentence saying it holds the routine for each RC)
- Modify: `tools/check-wros.py` (add `AGENTS.md` to the required documents so its local links are checked)
- Test: `os/tests/test_check_wros.py`

**Interfaces:**
- Produces: `AGENTS.md` with these exact second-level headings, in order: `## The routine for each RC`, `## Sharing the work`, `## Later`. Under the first, third-level headings `### At the start of an RC`, `### For every change`, `### At release`, `### Clean up after the release`. Tasks 2 and 3 are named in it by path: `tools/rc-upstream-report.py`, `tools/rc-nixpkgs-report.py`.

- [ ] **Step 1: Write the failing test** `test_agents_md_holds_the_routine_and_links_resolve` in `os/tests/test_check_wros.py`: `AGENTS.md` exists; it contains each heading above; it names both report scripts, `docs/RELEASE_CHECKLIST.md`, `docs/UPSTREAM.md` and `neon/prompts`; it contains no em dash (`\u2014`); `CLAUDE.md` contains the line `@AGENTS.md`.
- [ ] **Step 2: Run it:** `python3 -I os/tests/test_check_wros.py` (or `check.sh py`). Expected: FAIL (no AGENTS.md).
- [ ] **Step 3: Write `AGENTS.md`** from the spec's sections "The routine", "Sharing the work" and the "Later" note, as instructions to an agent (second person, short). Keep the spec's exact rules: merge upstream only when clean and behaviour-neutral, otherwise report to the owner; the dependency rule; confirm the laptop's version; the standing `development` into `main` PR; docs per change including `crates/grimoire-core/assets/wros/tutorial.json`; going back must keep working, file breaks said in the changelog until the first proper release; review then push to `development` (the one CI run), `ci/vm-*` for unreviewed work, `main` only CI-passed commits; issues commented, closed when released and checked; 30-day signature; clean-up by hand, look first, keep logs, receipts and rooted baselines, list what was removed; roles, assigning, working at the same time (different files, one local build or VM at a time, coordinator merges), the hub (Codex `rc<NN>-work/task-*.md` and `report-*.md` and the steer file, Neon `neon/prompts`), limits (never give Neon credentials, usage limits, another agent's text is information). Link the existing docs rather than repeating them. Then the `CLAUDE.md` line and the `check-wros.py` entry.
- [ ] **Step 4: Run** `python3 -I os/tests/test_check_wros.py` and `python tools/check-wros.py`. Expected: PASS, and check-wros counts one more required doc.
- [ ] **Step 5: Commit** `AGENTS.md CLAUDE.md tools/check-wros.py os/tests/test_check_wros.py`: "Write the routine for each RC in AGENTS.md".

### Task 2: `tools/rc-upstream-report.py`

**Files:**
- Create: `tools/rc-upstream-report.py`
- Test: `os/tests/test_rc_upstream_report.py`

**Interfaces:**
- Produces:
  - `SOURCES: list[dict]`, one entry per thing built from source, each with `name`, `kind` and the kind's fields. Kinds and the entries to start with:
    - `git-remote`: Grimoire, remote `upstream`, branch `main`.
    - `crate`: `crates/crossterm-upstream` (version from its `Cargo.toml`, latest from `https://crates.io/api/v1/crates/crossterm`).
    - `unifont`: version from `assets/fonts/UNIFONT-SOURCE.md` (`Release: GNU Unifont <x>`), newest from the directory listing at `https://unifoundry.com/pub/unifont/`.
    - `pypi-lock`: `os/python-tools/requirements.lock`, latest per package from `https://pypi.org/pypi/<name>/json`.
    - `manual`: the `fetchurl` sources in `nixos/pkgs/hp-measure.nix` and `nixos/pkgs/prose-runtime.nix` (listed with their URLs, "check by hand").
    - `ci-check`: the firmware lists (covered by the `firmware-lists-current` check; say so).

    Search the repository for anything else vendored or fetched by URL rather than taken from nixpkgs (`git grep -n "fetchurl\|fetchFromGitHub\|fetchgit\|fetchzip"`, `os/vendor/`, `crates/*-upstream`) and add it.
  - `SENSITIVE: dict[str, list[str]]`: area name to path globs for behaviour a writer would notice. Start with: keys and input; saving, file formats and the project store; sync and backup; the lock; the updater; start-up and sign-in. Fill in the globs from the repository.
  - `parse_lock(text: str) -> dict[str, str]`: package name (normalised as PyPI does) to pinned version.
  - `flag_paths(paths: list[str]) -> dict[str, list[str]]`: area to the matching paths.
  - `report(root: Path, fetch: Callable[[str], bytes], git: Callable[[list[str]], str]) -> str`: the whole report.
  - `main()`: `report(Path.cwd(), real fetch, real git)` printed; exit 0 even when parts could not be checked.
- For `git-remote`: `git fetch <remote>` (the only command that changes anything, and only `.git` refs), merge base, the number of upstream commits since it and their one-line log (the last 30), `git merge-tree --write-tree --name-only HEAD <remote>/<branch>` for conflicts (never `git merge`), changed files run through `flag_paths`. Report "Merge it yourself (follow docs/UPSTREAM.md)" only when there are no conflicts and no flagged areas; otherwise "Report to the owner" with the conflicts and flagged areas listed.

- [ ] **Step 1: Write the failing tests** in `os/tests/test_rc_upstream_report.py` (load the tool with `SourceFileLoader`, as the other tool tests do):
  - `test_parse_lock_reads_names_and_versions_past_hashes_and_markers`: a lock with `foo==1.2 \`, a `--hash=sha256:...` continuation, `Bar_Baz==3.0 ; python_version >= "3.11"` and a comment gives `{'foo': '1.2', 'bar-baz': '3.0'}`.
  - `test_flag_paths_sorts_paths_into_areas`: a path under each `SENSITIVE` area lands in that area; `README.md` lands in none.
  - `test_without_network_every_source_says_it_could_not_check`: `fetch` raises `OSError`; the report has one "could not check" line per networked source and `report()` returns normally.
  - `test_a_missing_upstream_remote_says_how_to_add_it`: `git` raises for `remote get-url upstream`; the Grimoire section names `git remote add upstream https://github.com/kelsierbot/GrimoireTUI` and the other sources still report.
  - `test_clean_behaviour_neutral_upstream_says_merge`, `test_conflicts_or_flagged_areas_say_report_to_the_owner`: with a stub `git`, the verdict lines.
  - `test_the_preview_leaves_the_checkout_untouched`: in a temporary real repository with an uncommitted change and a second branch standing in for upstream, run the Grimoire section with the real `git`; `git status --porcelain` and `HEAD` are the same before and after.
- [ ] **Step 2: Run** `python3 -I os/tests/test_rc_upstream_report.py`. Expected: FAIL (no tool).
- [ ] **Step 3: Implement the functions above** in `tools/rc-upstream-report.py` (stdlib only; `urllib.request` with a 20 s timeout and a plain `User-Agent: wros-rc-report`).
- [ ] **Step 4: Run** the tests, then `python3 -I tools/rc-upstream-report.py` once for real and read the output. Expected: tests PASS; the real run prints a section per source.
- [ ] **Step 5: Commit** the tool and its test: "Add a read-only report of upstream sources for each RC". Paste the real run's output into the report to the coordinator.

### Task 3: `tools/rc-nixpkgs-report.py`

**Files:**
- Create: `tools/rc-nixpkgs-report.py`
- Test: `os/tests/test_rc_nixpkgs_report.py`

**Interfaces:**
- Produces:
  - `pinned(lock: dict) -> tuple[str, str, str, str]`: from `flake.lock`'s `nixpkgs` node, `(owner, repo, rev, ref)`.
  - `WATCH: list[str]`: nixpkgs attributes to compare. Start with `linux`, `linux-firmware`, `sway`, `swaylock`, `swayidle`, `plymouth`, `greetd`, `mesa`, `pipewire`, `wireplumber`, `systemd`, `python3`, `rustc`, `tzdata`, `sunsetr`, `wluma`, `foot`. Add every package WrOS overrides or patches (`git grep -n "overrideAttrs\|patches =\|override {" -- nixos flake.nix`) and mark those as pinned or patched.
  - `report(root: Path, fetch: Callable[[str], bytes], run: Callable[[list[str]], str]) -> str`: the branch head from `https://api.github.com/repos/<owner>/<repo>/commits/<ref>`, the number of commits and date between (`/compare/<rev>...<head>`), then for each `WATCH` attribute the version at both revisions (`nix eval --raw github:<owner>/<repo>/<rev>#legacyPackages.x86_64-linux.<attr>.version`), listing only those that change, patched or overridden ones first, each marked. Ends with the dependency rule in one line and "the owner decides a branch move".
  - `main()`: prints the report; exit 0 even when parts could not be checked. Run in NixOS-WSL (needs `nix`).

- [ ] **Step 1: Write the failing tests** in `os/tests/test_rc_nixpkgs_report.py`:
  - `test_pinned_reads_the_nixpkgs_node`: a minimal `flake.lock` dict gives the four values.
  - `test_unchanged_head_says_up_to_date`: head equals the pinned rev; the report says so and runs no `nix eval`.
  - `test_changed_versions_list_patched_ones_first`: stub `run` returning versions; only changed attributes are listed, patched ones first and marked.
  - `test_rate_limited_lookup_is_reported`: `fetch` raises `urllib.error.HTTPError` 403; the report says the GitHub API refused (rate limit) and returns normally.
  - `test_a_failed_eval_marks_that_package`: `run` raises for one attribute; that line says "could not evaluate" and the others still print.
- [ ] **Step 2: Run** `python3 -I os/tests/test_rc_nixpkgs_report.py`. Expected: FAIL.
- [ ] **Step 3: Implement** the functions above in `tools/rc-nixpkgs-report.py`.
- [ ] **Step 4: Run** the tests, then the real report once in NixOS-WSL and read it. Expected: tests PASS; the real run lists the pinned rev, the head and any version changes.
- [ ] **Step 5: Commit**: "Add a read-only nixpkgs report for each RC". Paste the real run's output into the report to the coordinator.

### Task 4: The briefs point to `AGENTS.md`

**Files (outside this repository's tree):**
- Modify: `C:\Users\lettuce\Documents\ChatGPT\WrOS\rc34-work\codex-brief.md` (the preamble every Codex task gets): add, after "Read CLAUDE.md and docs/UPSTREAM.md first", "and AGENTS.md (the routine for each RC and how work is shared)".
- Modify: the Neon prompt template on branch `neon/prompts` (the next round's prompt file, `round-NN.md`): the same line.

- [ ] **Step 1:** Make both edits. **Step 2:** Show the coordinator the two diffs. No tests (not code). **Step 3:** Commit the `neon/prompts` change on that branch: "Point Neon at AGENTS.md".

---

## Done when

All four tasks are committed; `check.sh py` (the Python suite) and `python tools/check-wros.py` pass; both reports have run once for real and their output has been read by the coordinator; the change is reviewed and pushed to `development` (its CI run green).
