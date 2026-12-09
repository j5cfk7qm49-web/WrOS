# WrOS, Neon round 63: why the side-by-side pair doesn't come back, and a PDF script fix

Round 62 is PR #227. Thank you; moving the guard into its own file was exactly right.

## Part A: the EPUB VM test's "Remember the arrangement" step (investigate first)

The EPUB VM test (`nixos/tests/epub-reader.nix` on `neon/epub-console`, tip `63da0ca3`;
pull it) now signs in, pairs, resizes, swaps, and locks and unlocks with the new lock screen. Then
it fails in `"Remember the arrangement independently for each project"`, every time (three runs):

```
find_action("New project") ... "Tidal Field Notes" ... wait_solo()   # passes
find_action("Grimoire")
wait_pair("splitv", .60, focus=0)  # fails: "no splitv siblings at 0.6 focus=0"
```

At the failure, sway's tree has Grimoire **alone and full-screen** (`fullscreen_mode` 1), with no
`wros.grimoire.companion` window. So, back on the first project, the pair (top-bottom, 60:40, saved
earlier in the test) was not restored.

`find_action` presses Ctrl-K, types the text, waits 0.25 s and presses Enter. Other projects show in
the palette as `Open the project <title>` (`src/palette.rs`, about line 588), and the first
project's folder is `/home/writer/Documents/Grimoire`.

Find out which of these it is, with evidence:
1. **The test picks the wrong palette row.** What `crate::books::title` gives for that project in
   this fixture, and what the palette's top match for `Grimoire` is when the open project is
   "Tidal Field Notes". Write a unit test with `palette::entries` and the palette's own filter
   that shows it.
2. **The product doesn't restore the pair.** Read the path: `Desk::tick` (`src/display/desk.rs`
   about 151-300), `pair::State::use_project`, `prepare_paired_view`, `restore_paired_epub`. Was
   the Grimoire project's arrangement actually saved before the switch (the test waits for the pair
   with `wait_pair`, but saving happens on `confirmation()` after the sway flight)? Does switching
   back reopen the companion?

Fix whichever it is:
- **Test problem:** fix the test step on `neon/epub-console`, for example typing the exact palette
  label. Don't weaken what it checks.
- **Small product bug in `src/display/desk.rs` or `src/app/pair.rs`:** fix it on a new branch
  `neon/pair-restore` from `rc36/epub` (pull it first), with a unit test.
- **Bigger product bug:** describe it with the evidence and stop.

## Part B: `tools/pdf-bakeoff/run_render_bakeoff.py:390`

Branch `neon/pdf-bakeoff-report` from `origin/development`. CodeRabbit found that if Hayro fails
before writing a raster, `run_rust_render()` records the error but the next line still loads the
missing file, so `FileNotFoundError` skips the robustness checks and `render_results.json` is never
saved. Check the render result first, skip the quality panel and comparison PNGs for a failed
render, keep the error, and finish the report. Add a small test or a dry run that shows it.

## Off limits

The lock screen (`crates/wros-greeter`, `crates/wros-wayland`, `nixos/scripts/wros-session-lock`,
`os/scripts/wros-lock`), `src/display/backend.rs`, `src/app/read/`, `Cargo.lock`. Codex is changing
the lock and the backend.

## Checks

For Rust changes: their tests, clippy `-D warnings` on the workspace, then `gates`. For test
changes: `python3 -m py_compile` on the extracted test script. For Part B: the script's own test or
a dry run.

## Return

`git format-patch` per branch (from `63da0ca3`, from `rc36/epub`'s tip, and from `development`'s
tip), and `WrOS-Neon-result-r63.zip` with the patches, `NEON_REPORT.md` (the cause with evidence,
each change) and the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
