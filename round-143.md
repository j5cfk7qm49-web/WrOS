# WrOS, Neon round 143: bug sweep, Writing desk screens: menu and help routing, productivity, Spark, checks, dashboard, visualizer, voice, spelling, mobile page

Base: branch `development` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `8288b57c`
or later. Work on a local branch `neon/sweep-r143`.

## What and why

Before the rc36 release the owner wants every part of WrOS read for bugs, line by line, including
problems that will come later if the code is left as it is. Three other Neon rounds are doing the
same for other parts right now, and Codex is sweeping the system code (updater, lock, sync, saving).
This round owns the files listed under "Your files". You read them, **and you fix what you find**,
each fix with a test that fails first. Codex will later review your fixes and read your files again.

Do it in this order:

1. **Fix the known bugs** listed under "Known bugs in your files" (an earlier read found them). For
   each: confirm it against the code first. Fix it if it is real. If it is already fixed, not a
   bug, or needs a file outside your list, don't change anything for it; say which and why.
2. **Read every file in your list in full, line by line**, top to bottom, including its inline tests.
   Not a pattern search. For each code path ask what a writer does, what happens on an error, on
   cancel or Esc, with an empty, huge, damaged or hostile file, with odd text (right-to-left, combining
   marks, emoji, very long lines), at the edges of the screen (80x24 and large), and as a writer's
   data grows over years.
3. **Fix each new bug you find** in your files, the same way: failing test first, then the smallest
   fix. Number your findings `N143-001`, `N143-002`, ...

### What counts

- **Major:** a bug a writer would hit in normal use, or one that loses or corrupts work, crashes or
  hangs the app, writes a file the app or the previous version can't read, or leaks a secret.
- **Minor:** a real bug that is less likely or less harmful: a wrong message, a wrong count, a key
  that does nothing in one state, a slow path, a misleading help sentence.
- **Future risk:** code that works today but will break as data grows (something quadratic or
  unbounded in notes, marks, pages, books or years), as clocks or dates move, or when an
  assumption (one process, a size, a count) stops holding. Name what changes, roughly when or at
  what size it bites, and what the writer would then see.
- **Evidence:** keep a finding only if you can name the code path and an input that triggers it,
  and write the test that shows it. Style, naming and speculative hardening don't count. A short
  list with evidence beats a long one without.

### What you may not fix (report it instead)

Report, with your evidence and a suggested fix, but don't change, anything that needs:

- a file outside your list (including the big shared `src/app.rs`, `src/ui_tests.rs`, `src/main.rs`,
  `assets/help/24-every-key.md` and `23-settings.md`);
- a saved-format change of any kind (what is written to disk, its fields or layout);
- a new or changed key, menu row or setting;
- a product or design choice the owner should make.

## Your files

- `apps/mobile/src/index.html`
- `assets/help/27-the-menu.md`
- `src/app/checks.rs`
- `src/app/overlays/help.rs`
- `src/app/overlays/menu.rs`
- `src/app/overlays/player.rs`
- `src/app/overlays/spelling.rs`
- `src/app/productivity/accounting.rs`
- `src/app/productivity/draw.rs`
- `src/app/productivity/input.rs`
- `src/app/productivity/mod.rs`
- `src/app/productivity/rows.rs`
- `src/app/productivity/settings.rs`
- `src/app/productivity/state.rs`
- `src/app/prose_dashboard.rs`
- `src/app/read/epub_capture.rs`
- `src/app/spark.rs`
- `src/app/workflow.rs`
- `src/gauges.rs`
- `src/scenery.rs`
- `src/visualizer.rs`
- `src/viz_view.rs`
- `src/voice.rs`
- `assets/help/06-spelling.md`
- `assets/help/13-sprints-and-targets.md`
- `assets/help/14-the-pomodoro.md`
- `assets/help/15-the-visualizer.md`
- `assets/help/17-music.md`
- `assets/help/33-productivity.md`
- `assets/help/34-story-spark.md`
- `assets/help/35-writing-checks.md`
- `assets/help/37-prose-dashboard.md`

Tests go inline in these files (their own `#[cfg(test)]` modules) or in the test files listed. Help
changes go only in the help topics listed, written as `CLAUDE.md` says (casual, warm, plain, no em
dashes): any change a writer can see updates its help topic in the same commit.

## Known bugs in your files

### CR251-007 · Minor · `src/app/read/epub_capture.rs`, `assets/help/27-the-menu.md`

src/app/read/epub_capture.rs:295 · edit_epub_source / help_context — With Edit Brain note open on Outline, F1 does not open read-an-epub. help_context routes to that topic only on the Read desk. The Shift-E form lives on Outline, so F1 opens the topic for the current focus instead, which does not explain the note, quote, or Shift-R retarget.

*Suggested fix:* Open EPUB help from the Outline edit form. Add a help_context branch for an open epub_edit form that returns "read-an-epub".

*Suggested test:* src/app/read/epub_capture.rs · rc36_cr251_007 — Open EPUB help from the Outline edit form. Exercise with Edit Brain note open on Outline, F1 does not open read-an-epub.

### CR249-020 · Minor · `assets/help/27-the-menu.md`

assets/help/27-the-menu.md · document or test block — “While in read” includes an open PDF or EPUB, but the action rejects both and says “Return to Library before reviewing drops.”. Say “from Library in read.” Also say that WrOS checks the Drive folder only when Google Drive is connected.

*Suggested fix:* Tell writers to return to Library before reviewing drops. Say “from Library in read.” Also say that WrOS checks the Drive folder only when Google Drive is connected.

*Suggested test:* Manual check rc36_cr249_020 in assets/help/27-the-menu.md against the live action — Tell writers to return to Library before reviewing drops.

### CR253-007 · Minor · `src/app/overlays/help.rs`, `assets/help/27-the-menu.md`

src/app/overlays/help.rs:36 · help_context — If a writer opens this prompt from Connections and presses F1, WrOS opens Connections help. The prompt preserves the underlying panel, and help_context checks that panel before selecting Outline notes.

*Suggested fix:* Check the export modal before Connections in help_context.

*Suggested test:* src/app/overlays/help.rs · rc36_cr253_007 — Show export help when the export prompt is active. Exercise if a writer opens this prompt from Connections and presses F1, WrOS opens Connections help.

### CR253-021 · Minor · `assets/help/27-the-menu.md`

assets/help/27-the-menu.md · File menu — Writers in Read no longer find Compile to Markdown or MLA 9 paper details… in File, but assets/help/27-the-menu.md:27-29 still lists both without that exception. Tell readers to use Ctrl-K or switch views.

*Suggested fix:* Document Read omissions for Compile and MLA, Ctrl-K alternatives and side Outline export.

*Suggested test:* Manual check rc36_cr253_021 in assets/help/27-the-menu.md against the live action — Update the File menu help for Read.

### RB249-001 · Minor · `src/app/overlays/help.rs`, `assets/help/27-the-menu.md`

src/app/overlays/help.rs:36 · help_context — Pressing F1 in Cite this page… opens Read an EPUB. The PDF preview uses the same Page::Quote variant as EPUB, and this match sends both previews to the EPUB topic.

*Suggested fix:* Open PDF help from the PDF citation and quote previews. Route PDF previews to read-a-pdf, which is now registered at src/help.rs:35-35.

*Suggested test:* src/app/overlays/help.rs · rc36_rb249_001 — Open PDF help from the PDF citation and quote previews. Exercise pressing F1 in Cite this page… opens Read an EPUB.

### RB249-002 · Minor · `src/app/overlays/menu.rs`, `assets/help/27-the-menu.md`

src/app/overlays/menu.rs:7 · about_row — When a writer selects Quote into draft… while reading a PDF, the status line says the command previews an EPUB passage and contextual help opens Read an EPUB. The updated reference already describes both formats.

*Suggested fix:* Describe the PDF quote action in the View menu. Use a format-neutral description and choose the help topic for the open reader.

*Suggested test:* src/app/overlays/menu.rs · rc36_rb249_002 — Describe the PDF quote action in the View menu. Exercise when a writer selects Quote into draft… while reading a PDF, the status line says the command previews an EPUB passage and contextual help opens Read an EPUB.


## Rules that always hold

- Read `CLAUDE.md` and `AGENTS.md` first. Shared upstream files get minimal fixes only, never
  restructuring (`docs/UPSTREAM.md`).
- Never relax or delete existing tests.
- Off limits always: the lock screen, sign-in, installer, updater, anything run as root,
  `os/scripts/*`, `nixos/*`, `flake.lock`, CI workflows, new crates, `Cargo.lock`.

## Checks

`cargo fmt --all --check` (check only); `cargo clippy -p grimoire-tui --all-targets -- -D warnings`;
`cargo test -p grimoire-tui --bin grimoire` (the whole bin, it holds the help tests);
`python3 -I tools/check-wros.py`.

## Report

`NEON_REPORT.md` opens with three tables:

1. **Coverage:** every file in your list, its line count, and whether you read it in full (say so
   plainly if you didn't finish one).
2. **Known bugs:** id, verdict (fixed, already fixed, not a bug, needs outside file), the fix in a
   line, the test, failed first on the base (yes/no), passes now.
3. **New findings:** id, Major/Minor/Future risk, `file:line`, the input that triggers it, what the
   writer sees, fixed or reported only, the test.

Then the reported-only items with their evidence and suggested fix, then every check result.

## Disk and delivery

Shallow-clone only the branch you need (`git clone --depth 50 -b development`). Use
`CARGO_TARGET_DIR=/tmp/target`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, build with
`-j2`. If `/tmp` is short, set `TMPDIR=/dev/shm` for tests, and remove build output between check
groups.

You are read-only on GitHub: do not push, comment or open PRs. Commit locally on
`neon/sweep-r143`, one commit per fix (its test with it), each keeping the build green. Then make
`WrOS-Neon-result-r143.zip` holding `NEON_REPORT.md` and the output of
`git format-patch development..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
