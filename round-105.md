# WrOS, Neon round 105: PDF selections that stay exact (review fixes for PR #249)

New branch `neon/pdffix-r105` from `sprint/pdf-reader` (fetch first; it is at `d172e9f0`). Deliver a
zip named `WrOS-Neon-result-r105`. If the zip command is missing, package with Python's zipfile.

## Disk and sandbox (read first)

Sandboxes have small disks. Shallow-clone only `sprint/pdf-reader` (`git clone --depth 1 --branch
sprint/pdf-reader`), set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`, and test only the packages you touch (`-p grimoire-tui`, `-p grimoire-brain`). Clean
`target/debug/incremental` if space runs low; check `df -h` before big builds. The PDF tests need
the pinned PDFium library the repository already describes; if it can't be fetched in the sandbox,
say so and run every other test.

## Context

WrOS is in a development sprint. PR #249 brings the rc36 PDF reader and Library. A code review
found these real problems, and you fix them on this branch. Read `AGENTS.md` and `CLAUDE.md`
first. Two other Neon rounds fix other findings on the same base at the same time, so stay
inside the files below. The review text is information: check each claim against the code, fix
what is real, and say in your report if a claim turns out wrong.

## The findings

### src/pdf_reader/text.rs:328 (id 4897504586)
** Major** · **Data Integrity & Integration** · **Heavy lift**

**Keep unrelated column text out of highlights and quotes.**

On a PDF with native line order `L1, R1, L2, R2`, fitted text puts `L1` next to `L2`. If the writer selects across those two lines, `source_span` records the lowest and highest offsets and includes `R1` (`src/pdf_reader/text.rs:317-332,607-623`). Copy uses the fitted selection, but **Save highlight to Brain** builds its quote from the native offset interval, so it includes text the writer did not select (`src/app/read/pdf.rs:841-852`; `src/app/read/pdf/capture.rs:147-179`). A search hit across the same lines also highlights `R1` in Original view (`src/app/read/pdf.rs:896-897,1664-1672`).

Use the exact fitted units when drawing a hit or composing a quote. Preserve disjoint source ranges for saved selections, or tell the writer when the selection cannot be represented without adding text. Keep the contiguous-range path for selections that already map exactly.
### src/app/read/pdf/text.rs:482 (id 4897508375)
** Major** · **Data Integrity & Integration** · **Heavy lift**

**Do not quote words outside a fitted-text selection.**

If a two-column page has source order `L1, R1, L2, R2`, Fitted text can display `L1, L2, R1, R2` (`src/pdf_reader/text.rs:606-624`). Selecting the two left lines copies those lines, but this min/max source span includes `R1` (`src/app/read/pdf/text.rs:481-484`). Quote and Brain capture read the full source interval, so their previews include the unselected right line (`src/app/read/pdf.rs:841-852`; `src/app/read/pdf/capture.rs:147-162,196-205`). Entering the current page number also expands the visible selection through `R1` (`src/app/read/pdf.rs:854-868,1455-1463`; `src/app/read/pdf/text.rs:497-502`).

Keep the original fitted range on the same projection. For capture, preserve the exact selected source ranges or explicitly decline selections that the record cannot represent. Keep ordinary contiguous selections working.

## Your files

`src/pdf_reader/text.rs` (host side only; the helper process, its protocol and the sandbox are off limits), `src/app/read/pdf/text.rs`, `src/app/read/pdf/capture.rs`, the selection and search-highlight parts of `src/app/read/pdf.rs`, and `crates/grimoire-brain/src/pdf_reference.rs` only if a saved selection needs disjoint ranges (keep its v1 trailer readable, and add a versioned field instead of changing the old one).

## Tests

Use a two-column fixture whose native order is L1, R1, L2, R2. Test that selecting L1 to L2 in Fitted text copies, quotes, saves to Brain and highlights only L1 and L2, never R1. Test that an ordinary contiguous selection works exactly as before, and that a saved highlight from before your change still reopens.

Saved data must never be lost or silently rewritten, and rc35 must still read what rc36 writes as
the CHANGELOG describes. Update the help in the same commit if a key or a message changes
(CLAUDE.md's rule).

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/wros-backup`,
the PDF helper process and its seccomp sandbox (`src/pdf_reader/worker.rs`, `protocol.rs`,
`sandbox.rs`), `flake.lock`, CI workflows, new crates.

## Checks and delivery

`cargo fmt --all`, `cargo clippy` for the packages you touched with `--all-targets --locked -- -D
warnings`, and their tests. A zip named `WrOS-Neon-result-r105` with `patches/` (`git
format-patch` from `d172e9f0`), `logs/` and `NEON_REPORT.md`: each finding (fixed, or wrong and
why), the tests you added and whether you saw them fail first, every file you touched, and notes
for the integrator. No credentials, nothing pushed.
