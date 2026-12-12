# WrOS round 107, job B: Brain session 13, EPUB capture and source opening

You work alone in the git worktree `/home/claude/wt-b` on branch `neon/epub-capture-r107`, cut from
`sprint/pdf-reader` at `45425e2` (the PDF reader PR #249, under review). Commit there. Push
nothing, open no PR, touch no other worktree. Do not call any `mcp__hearthbot__` tool. Never put
credentials anywhere.

## Read first

`AGENTS.md`, `CLAUDE.md` (the help rule), then:

- The Brain design's "Reading and Review" section, EPUB bullet, and the session 13 row of "Build
  order": `docs/superpowers/specs/2026-12-11-brain-outliner-design.md` (on this base it may only
  exist on `sprint/brain-build`; if it is missing here, read it with
  `git -C /home/claude/wros show refs/remotes/origin/sprint/brain-build:docs/superpowers/specs/2026-12-11-brain-outliner-design.md`).
- "Source references for Brain" in `docs/superpowers/specs/2026-12-11-pdf-reader-and-library-design.md`.
- The EPUB design's "Place, bookmarks and search" in
  `docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md`.
- How the PDF reader already does capture: `crates/grimoire-brain/src/pdf_reference.rs`,
  `src/app/read/pdf/capture.rs`, and its Open source path from Outline. Mirror it.

## Your session

Session 13: "EPUB capture and source opening. Tests prove: point and span anchors survive reflow.
Ambiguous quotes and changed bytes require the source recovery flow. A saved capture can be opened
when the file returns."

- Add an EPUB source record beside the PDF one: same edition key + attachment SHA-256 envelope,
  its own versioned EPUB locator. A point reuses the reader's normalized spine href and
  width-independent `reading::Place`. A highlight is a bounded span in one spine item with two
  logical endpoints, a CFI where representable, and an exact quote and context. Bounded sizes,
  validation and a marker line in the note body like the PDF record. Its own module (e.g.
  `crates/grimoire-brain/src/epub_reference.rs`), and its index projection if the PDF one has one.
- One capture item per highlight or note, written with the existing linked-note write
  (`create_tagged_note_with_links`, `NoteCards` with an empty card list) in one durable edit, as
  the PDF capture does. Quoted text never creates cards. A save retry does not duplicate.
- In the EPUB reader (`src/app/read/epub.rs` and `src/app/read/reader*`), `Ctrl-K` offers
  **Save highlight to Brain** for a selection and **Add note to Brain...** for the current place,
  with a capture form like the PDF one; `Enter` confirms.
- **Open source** from the Brain item returns to the saved place. On exact bytes, validate and
  open. On changed bytes or a non-unique quote/context match in that spine item, show the saved
  quote and offer Contents or choosing a new target. Missing media leaves the note, quote and
  Library backlink readable and says which edition or bytes are needed. Never infer an attachment
  from its title or move an anchor to different bytes without approval.

Update the help in the same commits (CLAUDE.md's table: the reading topic, `24-every-key.md` if a
key changes, Ctrl-K action names), so the help tests stay green.

## Off limits

The lock, sign-in, installer, updater, anything run as root, `os/scripts/*`, the PDF helper process
and its sandbox (`src/pdf_reader/worker.rs`, `protocol.rs`, `sandbox.rs`), `flake.lock`, CI
workflows, new crates, `Cargo.lock` unless unavoidable (say why). Do not change the PDF record's
format or version. Keep edits to `src/app/outline.rs` to small hooks (another job is rewriting
Outline). No graph-model (`crates/grimoire-brain/src/graph/`) work. Saved data must never be lost
or silently rewritten, and the previous release must still read what this writes.

## Environment

Ubuntu 24.04, 4 CPUs shared with another job, no KVM (no VM tests). Use `cargo +1.100.1`
(installed), `CARGO_TARGET_DIR=/home/claude/target-b`, `CARGO_BUILD_JOBS=2`,
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. The app crate is `grimoire-tui` (root
package). Build deps are installed. PDF tests need the pinned PDFium; if it isn't available, say so
and run every other test. Run long commands with a generous timeout. Never pipe a check whose exit
code matters.

## Checks and delivery

Test each behaviour red then green. Before finishing run, without pipes:
`cargo +1.100.1 fmt --all`, `cargo +1.100.1 clippy -p grimoire-brain -p grimoire-tui --all-targets --locked -- -D warnings`,
`cargo +1.100.1 test -p grimoire-brain --locked`, `cargo +1.100.1 test -p grimoire-tui --locked`.
Write `/home/claude/round-107/report-b.md`: what you built, commits, test counts and results
(including any failure you could not fix, with the log tail), every file you touched, what is left
for later, and notes for the integrator. Your final message is a short summary of that report.
