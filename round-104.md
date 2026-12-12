# WrOS, Neon round 104: PDF page turns and tiles (review fixes for PR #249)

New branch `neon/pdffix-r104` from `sprint/pdf-reader` (fetch first; it is at `d172e9f0`). Deliver a
zip named `WrOS-Neon-result-r104`. If the zip command is missing, package with Python's zipfile.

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

### src/app/read/pdf.rs:828 (id 4897504551)
** Major** · **Stability & Availability** · **Heavy lift**

**Keep the PDF reader usable when page turns fill the worker queue.**

If a writer presses `]` nine times while a slow page is loading and the next nine pages are uncached, the navigation path sends nine jobs (`src/app/read/pdf.rs:876-877`, `src/app/read/pdf.rs:1343-1346`). The worker drains its eight-slot channel only between jobs (`src/app/read/pdf/worker.rs:94-95`, `src/app/read/pdf/worker.rs:144-172`). A full channel is treated as a worker exit, so the writer has to reopen the PDF.

Handle a full channel as backpressure. Retain the latest requested page and send it when the worker can accept it. Reserve session teardown for disconnection or a fatal worker error.
### src/app/read/pdf/page.rs:222 (id 4897504572)
** Major** · **Functional Correctness** · **Heavy lift**

**Do not spend the bitmap budget on pixels outside the viewport.**

At 4× zoom, a square page in a 1360×704 pixel pane panned to `(432, 432)` intersects 12 full 512×512 tiles (`src/app/read/pdf/page.rs:187-222`). The visible pixels need less than 4 MiB, but those tiles need 12 MiB. After eight tiles fill the 8 MiB budget, the allocator will not evict any of them because all eight intersect the pane (`src/app/read/pdf/page.rs:759-771`). The rest of the view remains blank until the writer changes the viewport.

Clip edge allocations to the visible region, or use a tile plan that fits the budget at ordinary viewport sizes and pan offsets. Keep the shared 8 MiB limit.

## Your files

`src/app/read/pdf.rs` (only the navigation and job-sending paths), `src/app/read/pdf/worker.rs`, `src/app/read/pdf/page.rs`, and their tests (`src/ui_tests/pdf.rs`, `tests/pdf_reader.rs` as needed).

## Tests

Add a test that sends more page turns than the channel holds while the worker is busy, and check that the reader stays open and ends on the latest page. Add a test that pans a 4x zoomed page so that edge tiles would exceed the 8 MiB budget, and check that every visible pixel gets drawn within the budget.

Saved data must never be lost or silently rewritten, and rc35 must still read what rc36 writes as
the CHANGELOG describes. Update the help in the same commit if a key or a message changes
(CLAUDE.md's rule).

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/wros-backup`,
the PDF helper process and its seccomp sandbox (`src/pdf_reader/worker.rs`, `protocol.rs`,
`sandbox.rs`), `flake.lock`, CI workflows, new crates.

## Checks and delivery

`cargo fmt --all`, `cargo clippy` for the packages you touched with `--all-targets --locked -- -D
warnings`, and their tests. A zip named `WrOS-Neon-result-r104` with `patches/` (`git
format-patch` from `d172e9f0`), `logs/` and `NEON_REPORT.md`: each finding (fixed, or wrong and
why), the tests you added and whether you saw them fail first, every file you touched, and notes
for the integrator. No credentials, nothing pushed.
