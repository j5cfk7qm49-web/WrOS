# WrOS continuous integration

Four workflows run in [GitHub Actions](../.github/workflows): software checks, VM tests,
coverage and publishing. [TESTING](TESTING.md) says what each test proves.

## Software checks

[Nix CI](../.github/workflows/nix-ci.yml) runs on every pull request and every push to
`development`. It evaluates every package and check, builds the WrOS packages and the
installed system, and runs:

- the Rust tests with and without audio (`rust-suite`, `rust-suite-no-audio`)
- the app driven in a terminal and in its window (`rust-driven-suite`)
- the Python tests (`python-suite`, `app-suite`)
- two firmware checks (`firmware-lists-current`, `firmware-sets`)
- the repository gates (`tools/nix-gates.sh`)

All but the gates are checks in `flake.nix`, so `nix build` runs the same thing on your computer.
[tools/nix-python-suite.py](../tools/nix-python-suite.py) names the Debian-only Python
tests that it leaves out, each with its reason. A skipped test fails the run. The ISO is
built during [qualification](NIXOS_QUALIFICATION.md), not here.

## VM tests

[Nix VM](../.github/workflows/nix-vm.yml) runs the tests that boot WrOS in a virtual
machine, each on its own runner. Every push to `development` runs a core set:
`boot-unlock-login`, `wayland-session`, `desk-session`, `wayland-lock`,
`brain-backup`, `update-goback` and `update-apply-fails`. The result comes after the
merge, so the next merge waits until a failure is fixed or shown to be flaky. When two
merges come close together, the first run finishes before the second starts.

Any branch can run others by name, or every VM test in `flake.nix` with `all`:

```sh
gh workflow run nix-vm.yml --ref my-branch -f checks="import-book epub-reader"
gh workflow run nix-vm.yml --ref development -f checks=all
```

Run `all` at the end of each part of a big release candidate, and before release. A name
that `flake.nix` doesn't have fails the run. Virtual machines don't replace the checks on
a real laptop.

## Coverage

[Coverage](../.github/workflows/coverage.yml) measures which lines the Rust workspace
tests and the Python suite reach, on every push to `development`. It informs and never
blocks a merge. The run's page shows the summary, and its artifacts keep the reports for
90 days. After moving or merging tests, build the reports before and after, then compare
them to see whether any file has fewer lines reached:

```sh
nix build .#coverage-rust --out-link cov-rust
nix build .#coverage-python --out-link cov-python
python3 tools/coverage-summary.py cov-rust/rust.json cov-python/python.json --before old-rust/rust.json old-python/python.json
```

Only the counts are compared, so a file that lost one line and gained another looks
unchanged. The driven app tests and the VM tests aren't counted.

## Publishing

[Release updates](../.github/workflows/release-updates.yml) publishes a signed update.
It runs when a release is tagged or by hand, never for a merge, and looks once a week at
whether the published update is about to expire. See [NIXOS_UPDATES](NIXOS_UPDATES.md) and
[RELEASE_CHECKLIST](RELEASE_CHECKLIST.md).

## Earlier workflows

WrOS has no Windows, macOS or Debian workflow. Grimoire's own release workflows are kept
in [upstream-workflows](upstream-workflows/README.md), where GitHub doesn't run them. The
[old CI page](archive/CI_HISTORY.md) has the rest.
