# WrOS continuous integration

WrOS's software workflow is [Nix CI](../.github/workflows/nix-ci.yml).
It evaluates every package and check, runs the Rust workspace tests in both audio configurations, the driven app tests (in a terminal, and in the Wayland writing window under headless sway), the full Python app suite and the repository gates
(`tools/nix-gates.sh`), and builds the WrOS packages and installed system from the
pinned flake. Each test run is a flake check (`rust-suite`, `rust-suite-no-audio`,
`rust-driven-suite`, `app-suite`, `python-suite`), so `nix build` runs the same thing
locally. [tools/nix-python-suite.py](../tools/nix-python-suite.py) lists the
Debian-only Python tests NixOS does not run, each with its reason. The ISO runs in
local qualification. The Debian workflow (`ci.yml`, M7b in Debian 13) was
retired in rc17, once Nix CI ran the same Rust and Python tests with the same counts; its
runs up to rc17 remain in the repository's Actions history.

## VM tests

[Nix VM](../.github/workflows/nix-vm.yml) runs the tests that boot WrOS in a virtual
machine, each on its own runner. Every push to `development` runs a core set (of pushes that wait for a
running one, only the newest: it contains the others):
`boot-unlock-login`, `wayland-session`, `desk-session`, `wayland-lock`,
`brain-backup`, `update-goback` and `update-apply-fails`. The result comes after the
merge, so the next merge waits until a failure is fixed or shown to be flaky. When two
merges come close together, the first run finishes before the second starts.

Any branch can run others by name, or every VM test in `flake.nix` with `all`:

```sh
gh workflow run nix-vm.yml --ref my-branch -f checks="import-book epub-reader"
gh workflow run nix-vm.yml --ref development -f checks=all
```

One job first builds the systems inside the tests' virtual machines and caches them. A
disk image isn't cached, so each test that needs one makes its own.

Run `all` at the end of each part of a big release candidate, and before release. A name
that `flake.nix` doesn't have fails the run. Virtual machines don't replace the checks on
a real laptop.

## Coverage

[Coverage](../.github/workflows/coverage.yml) measures which lines the Rust workspace
tests and the Python suite reach, on every push to `development`. It informs and never
blocks a merge. The run's page shows the summary, and its artifacts keep the reports for
90 days. When moving or merging tests, build the reports before the change:

```sh
nix build .#coverage-rust --out-link old-rust
nix build .#coverage-python --out-link old-python
```

Build them again after it, and compare them to see whether any file has fewer lines reached:

```sh
nix build .#coverage-rust --out-link cov-rust
nix build .#coverage-python --out-link cov-python
python3 tools/coverage-summary.py cov-rust/rust.json cov-python/python.json --before old-rust/rust.json old-python/python.json
```

Only the counts are compared, so a file that lost one line and gained another looks
unchanged. The driven app tests and the VM tests aren't counted.

The NixOS installer uses `nixos/scripts/wros-install-session`, `wros-installer-backend`
and `wros-install-core`. The [NixOS qualification guide](NIXOS_QUALIFICATION.md)
covers the current installer checks. The Debian installer component build
and its results are recorded in the [installer backend archive](archive/INSTALLER_BACKEND.md).

The retained terminal-library gate checks all original upstream file hashes,
the explicit local patch and offline recovery of the originals. Actual
multi-read input, Unicode, unchanged descriptor flags and confirmation
typeahead are covered separately by the reader/installer PTY regressions.

The [matching kernel/initrd recipe](archive/LIVE_INSTALLER_IMAGE.md) describes
the historical Debian ISO and its installer backend checks.

Windows and macOS jobs are removed. The imported Grimoire application release,
package and installer workflows are retained as attributed source references in
[upstream-workflows](upstream-workflows/README.md), outside GitHub's executable
workflow directory. Their application installers are not WrOS installers.

Past macOS/Windows results remain historical evidence for their tested commits.
They are not WrOS acceptance requirements. Debian software CI also does not
replace the separate disposable guest tests for boot, PAM, keyboard recovery and
installation, or the later authorized physical hardware qualification. Signed
NixOS update bundles, channel publication and authenticated recovery are
implemented. Run the candidate's local qualification and record hardware results
separately. Do not infer ISO-signing or Secure Boot qualification from
update-bundle signatures. No upstream application publisher substitutes for WrOS
release qualification.
