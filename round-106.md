# WrOS, Neon round 106: Library filing and review fixes (review fixes for PR #249)

New branch `neon/pdffix-r106` from `sprint/pdf-reader` (fetch first; it is at `d172e9f0`). Deliver a
zip named `WrOS-Neon-result-r106`. If the zip command is missing, package with Python's zipfile.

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

### crates/grimoire-brain/src/bounded_store/filing.rs:216 (id 4897508304)
** Major** · **Performance & Scalability** · **Heavy lift**

**Move full PDF verification off the desk thread.**

Opening an intact 256 MiB filed PDF hashes 512 MiB on the desk thread because `ensure_media_available` verifies both names of the same inode (`crates/grimoire-brain/src/bounded_store/filing.rs:214-216`). The reader has not started yet, so it cannot show loading progress or accept cancellation during those reads. The worker then hashes the backup again before opening it. Move the content checks into the cancellable open path. For two names on the same inode, hash the opened descriptor once. Keep verification before any repair link is published.
### crates/grimoire-brain/src/bounded_store/filing.rs:660 (id 4897508307)
** Major** · **Functional Correctness** · **Quick win**

**Keep edition details editable when legacy audio cannot be filed.**

An edition with a 257 MiB hash-only audio attachment cannot save even a publisher correction. The old import accepted the file, and the old metadata save did not read it. The new preview treats it as a candidate for optional filing, propagates the size rejection, and stops the edit before `save_edition` (`crates/grimoire-brain/src/bounded_store/filing.rs:657-660`, `src/app/read.rs:543-556`). Skip optional filing for legacy files above the new limit and leave their existing attachment references intact. Keep offering readable filing for eligible files.
### src/app/read/pdf/review.rs:1033 (id 4897508368)
** Major** · **Data Integrity & Integration** · **Quick win**

**Prevent an earlier catalogue choice from overwriting the latest choice.**

If the writer applies an Open Library work and then applies a Crossref result before the author lookup finishes, the Crossref details appear first. The earlier Open Library reply can then replace unedited fields. The `Ready` branch leaves the old receiver active (`src/app/read/pdf/review.rs:1026-1047`), and `ReviewLookup::tick` still accepts its query generation (`src/catalogue/review.rs:918-928`). Invalidate the previous resolution when a new candidate is accepted, including a synchronous `Ready` result. Keep the current rule that typed fields are never overwritten.
### src/app/overlays/import/inbox.rs:864 (id 4897512087)
** Major** · **Data Integrity & Integration** · **Quick win**

**Check the EPUB fingerprint on the descriptor used for staging.**

If another EPUB replaces the selected file after `verify_local_pin`, `stage_local` opens the replacement and compares it against its own metadata. The writer can then file different bytes under the original drop entry. The Save handler also records the replacement hash against that entry (`src/app/read/epub.rs:555-561,757-766`).

Pass the expected fingerprint from `src/app/overlays/import/inbox.rs:857-880` into the staging helper. Compare it with the opened file before copying. Keep the existing checks for changes during the copy.

Based on learnings, retain or revalidate the opened file instead of relying on an earlier pathname check.

## Your files

`crates/grimoire-brain/src/bounded_store/filing.rs` (and `crates/grimoire-brain/src/library/filing.rs` if needed), `src/app/read/pdf/review.rs`, `src/catalogue/review.rs`, `src/app/overlays/import/inbox.rs`, `src/app/read/epub.rs` (only the staging call), and their tests.

## Tests

Test each one red then green: opening a large filed PDF does not hash it on the desk thread and hashes one inode once; an edition with a legacy audio attachment over the limit can still save a publisher correction and keeps its attachment reference; a slow earlier catalogue reply can't overwrite a later choice (typed fields are still never overwritten); and an EPUB swapped after the pin check is rejected before any bytes are copied.

Saved data must never be lost or silently rewritten, and rc35 must still read what rc36 writes as
the CHANGELOG describes. Update the help in the same commit if a key or a message changes
(CLAUDE.md's rule).

Off limits: the lock, sign-in, installer, updater, anything run as root, `os/scripts/wros-backup`,
the PDF helper process and its seccomp sandbox (`src/pdf_reader/worker.rs`, `protocol.rs`,
`sandbox.rs`), `flake.lock`, CI workflows, new crates.

## Checks and delivery

`cargo fmt --all`, `cargo clippy` for the packages you touched with `--all-targets --locked -- -D
warnings`, and their tests. A zip named `WrOS-Neon-result-r106` with `patches/` (`git
format-patch` from `d172e9f0`), `logs/` and `NEON_REPORT.md`: each finding (fixed, or wrong and
why), the tests you added and whether you saw them fail first, every file you touched, and notes
for the integrator. No credentials, nothing pushed.
