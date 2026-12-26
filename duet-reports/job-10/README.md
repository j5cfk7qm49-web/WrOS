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
- #310: `docs/NIXOS_UPDATES.md` linked to the deleted engine, so the documentation gate failed at first. That is fixed, see below.

## The owner's answer about `docs/`

**"Yes, fix the docs", on 26 December.** The four places that named the deleted engine or its test list have new words in #310: `docs/NIXOS_UPDATES.md`, lines 3 and 7, `docs/CI.md`, line 8, and `docs/NIXOS_QUALIFICATION.md`, line 23. Nothing else in `docs/` changed. `tools/check-wros.py` passes.

## Looked wrong, left alone

1. The code for a kept keyring does nothing on NixOS: about 100 lines around `dpkg` versions could go.
2. `kept_version` can raise an error that `publish` doesn't catch when a manifest that only root can write is damaged.
3. A signed list that doesn't match its signature is called invalid. While GitHub Pages is being updated that can be true for a few minutes, and the Debian engine said "unreachable" then, so the writer tried again later.
4. The old Debian channel's address and two helpers that only the Debian engine called are still in the shared file.

`packaging/manifest.json`, line 76, and two rows in `nixos/PARITY.json` still name the deleted file. No program needs it there.

## Not checked

- No VM tests, since this machine has no `/dev/kvm`: `thin-update`, `update-goback`, `update-apply-fails`, `firmware-set`, `recovery-menu`.
- No update on a real laptop, and no real signing with `sign-thin.sh`.
