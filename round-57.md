# WrOS, Neon round 57: the console reader in the VM test, and EPUB filing in the backup test

Round 56 is on PR #222 and all five threads are answered with your text. Thank you; the positive
control in the spawn test is exactly right.

Two parts from the EPUB design audit (gaps 7 and 2). Branch `neon/epub-console` from
`ci/vm-epub10` at `933b7aed` (rc36/epub plus the side-by-side drag fix).

## A. The text console reader (`nixos/tests/epub-reader.nix`, last subtest)

Design requirements 4.11-4.13 and 11.12: on the plain text console (no Wayland), the reader is
fully usable. Extend the subtest "Fit the fixed picture page and retain the text alternative on a
console":

1. a picture shows its caption and its own text alternative (distinct from the caption), and no
   picture worker is started (check that no `wros-epub-picture` process ran);
2. F1 opens the read help; the menu opens; a note opens and Back returns to the passage;
3. read -> Write: type a sentence, then go back to read; both the draft text and the reading place
   survive;
4. a fixture chapter with mixed Hebrew, Latin, digits, punctuation, CJK and combining marks: take a
   screenshot and record, in the report, what the console shows (order, width, missing glyphs).
   Assert only what is certain (the Latin words appear, the console doesn't crash). The rest is
   evidence for the owner.

The console font is Unifont in this VM; screenshots are in the test's out dir. You can't run the VM
here, so: write the steps carefully, check the Python with `python3 -m py_compile` on an extracted
copy, and keep each wait bounded. I'll run it on CI and send you the log.

## B. EPUB filing in the native backup test (`os/tests/test_native_brain_backup.py`)

The audit found no EPUB assertion there. Add a test that backs up a Commonplace with an imported
EPUB, restores it, and checks: the `files/<sha256>` entry is restored with the same bytes; the
readable `Books/<Author>/<Title>.epub` link is restored when the private map is present; the
restored readable name is the same inode as the content entry. If the map is absent, assert what
happens today (the content entry opens; no readable name is invented) and say so in the report.
Python only; use the fixtures the existing tests use.

## Off limits

`src/`, `crates/`, `tests/`, `Cargo.lock`, `nixos/` files other than `nixos/tests/epub-reader.nix`,
`os/scripts/`, and the other subtests in `epub-reader.nix` (the lock step there is about to change).

## Checks

`py_compile` for the extracted test script, `python3 -m unittest os/tests/test_native_brain_backup.py`,
then `gates`.

## Return

`git format-patch 933b7aed`, and `WrOS-Neon-result-r57.zip` with the patches, `NEON_REPORT.md` and
the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
