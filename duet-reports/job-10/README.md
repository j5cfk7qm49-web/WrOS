DUET REPORT 10

# The update engine: one shared file, and no Debian engine (#268)

Two draft pull requests, both to stay drafts until RC37 is out:

1. [#309](https://github.com/j5cfk7qm49-web/WrOS/pull/309) moves the shared code, unchanged, to `nixos/scripts/wros_update_common.py` and gives it tests in CI.
2. [#310](https://github.com/j5cfk7qm49-web/WrOS/pull/310), on top of it, deletes the Debian engine and four test files, and says what each deleted test checked and where that is tested now.

## Results

- 101 definitions moved, byte for byte the same in the source and in the two built packages.
- CI's tests reach 884 of the shared code's 885 lines. Before, they reached 523.
- 70 new tests for the shared code and 15 for the NixOS engine. All passed on the code as it was.
- #309: the whole Python and app suites pass. Clippy and the format check are clean. All Rust tests pass as a normal user. As root, which is how this machine runs `cargo`, 28 tests fail because root may read and write everything.
- #310: one test fails, `test_current_index_and_lesson_sequence_pass`. `docs/NIXOS_UPDATES.md` links to the deleted engine, and `docs/` isn't on the job's list.

## Question for the owner

**May the four places in `docs/` that name the deleted engine or its test list be changed in #310?** Without that its check stays red. My pick is yes, with the patch below. `tools/check-wros.py` passes with it.

## Looked wrong, left alone

1. The code for a kept keyring does nothing on NixOS: about 100 lines around `dpkg` versions could go.
2. `kept_version` can raise an error that `publish` doesn't catch when a manifest that only root can write is damaged.
3. A signed list that doesn't match its signature is called invalid. While GitHub Pages is being updated that can be true for a few minutes, and the Debian engine said "unreachable" then, so the writer tried again later.
4. The old Debian channel's address and two helpers that only the Debian engine called are still in the shared file.

`packaging/manifest.json`, line 76, and two rows in `nixos/PARITY.json` still name the deleted file. No program needs it there.

## Not checked

- No VM tests, since this machine has no `/dev/kvm`: `thin-update`, `update-goback`, `update-apply-fails`, `firmware-set`, `recovery-menu`.
- No update on a real laptop, and no real signing with `sign-thin.sh`.

## The patch for `docs/`

```diff
diff --git a/docs/CI.md b/docs/CI.md
index f6b46c4..c6d15e3 100644
--- a/docs/CI.md
+++ b/docs/CI.md
@@ -5,8 +5,8 @@ It evaluates every package and check, runs the Rust workspace tests in both audi
 (`tools/nix-gates.sh`), and builds the WrOS packages and installed system from the
 pinned flake. Each test run is a flake check (`rust-suite`, `rust-suite-no-audio`,
 `rust-driven-suite`, `app-suite`, `python-suite`), so `nix build` runs the same thing
-locally. [tools/nix-python-suite.py](../tools/nix-python-suite.py) lists the
-Debian-only Python tests NixOS does not run, each with its reason. The ISO runs in
+locally. [tools/nix-python-suite.py](../tools/nix-python-suite.py) runs every test in
+`os/tests`, and a skipped test fails the run. The ISO runs in
 local qualification. The Debian workflow (`ci.yml`, M7b in Debian 13) was
 retired in rc17, once Nix CI ran the same Rust and Python tests with the same counts; its
 runs up to rc17 remain in the repository's Actions history.
diff --git a/docs/NIXOS_QUALIFICATION.md b/docs/NIXOS_QUALIFICATION.md
index 2ce2616..74037a9 100644
--- a/docs/NIXOS_QUALIFICATION.md
+++ b/docs/NIXOS_QUALIFICATION.md
@@ -19,8 +19,8 @@ python3 os/tests/test_line_endings.py -v
 The Nix Python checks are `nix build .#checks.x86_64-linux.python-suite` (the
 NixOS-specific tests listed in [nixos/pkgs/default.nix](../nixos/pkgs/default.nix)) and
 `nix build .#checks.x86_64-linux.app-suite` (every test in `os/tests` against debug
-builds of the app and installer, except the Debian-only ones
-[tools/nix-python-suite.py](../tools/nix-python-suite.py) lists). Run the repository
+builds of the app and installer, run by
+[tools/nix-python-suite.py](../tools/nix-python-suite.py)). Run the repository
 gates with `nix develop -c bash tools/nix-gates.sh`.
 
 ## Step 2: Verify `flake.lock` and evaluate all flake outputs
diff --git a/docs/NIXOS_UPDATES.md b/docs/NIXOS_UPDATES.md
index ebd5f9a..64c951d 100644
--- a/docs/NIXOS_UPDATES.md
+++ b/docs/NIXOS_UPDATES.md
@@ -1,10 +1,10 @@
 # WrOS NixOS updates and atomic generation rollback (rc14 and later)
 
-This document describes how [`nixos/scripts/wros-update-engine.py`](../nixos/scripts/wros-update-engine.py) and [`nixos/modules/updates.nix`](../nixos/modules/updates.nix) implement offline and online updates on NixOS while preserving the OpenPGP trust model, append-only journal, probation rules, and CLI surface of [`os/scripts/wros-update-engine.py`](../os/scripts/wros-update-engine.py).
+This document describes how [`nixos/scripts/wros-update-engine.py`](../nixos/scripts/wros-update-engine.py) and [`nixos/modules/updates.nix`](../nixos/modules/updates.nix) implement offline and online updates on NixOS. The OpenPGP trust model, append-only journal, probation rules and commands come from the retired Debian engine.
 
 ## 1. Shared trust model & store-backed trust anchors (`U1`, `U6`, `U8`)
 
-`nixos/scripts/wros-update-engine.py` imports the signature verification, journal (`Store`), probation, and media-mounting implementation from `debian_engine.py` (installed from `os/scripts/wros-update-engine.py` with Nix store tool and keyring paths substituted by `nixos/pkgs/helpers.nix`, `U1`):
+`nixos/scripts/wros-update-engine.py` imports the signature verification, journal (`Store`), probation, and media-mounting implementation from [`nixos/scripts/wros_update_common.py`](../nixos/scripts/wros_update_common.py) beside it (`nixos/pkgs/helpers.nix` installs both and fills in the Nix store paths of the tools, `U1`):
 
 - **Store-backed trust anchors (`U6`)**: [`nixos/modules/updates.nix`](../nixos/modules/updates.nix) declares `options.wros.updates.trustDir` (defaulting to `wrosRoot + "/os/config/update-trust"`, and overridden only in `nixos/tests/update-goback.nix` to point at `nixos/tests/keys`). The declared files are `wros-archive-keyring.gpg` (`DEFAULT_KEYRING`) and `update-signers` (`DEFAULT_SIGNERS`, pinned 40-hex primary fingerprint `B9F5B97C9370239CC07B425F2CB426FC6D27CA65`). `environment.etc` installs activation-managed regular files under `/etc/wros/update-trust` with mode `0444`. `resolve_trust_anchor()` also supports symlinks into `/nix/store`, resolving them when present. Generation activation refreshes the declared trust files.
 - **Suite & validity constants (`U8`)**:
```
