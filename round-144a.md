# WrOS, Neon round 144, part a: the export sample and the TK warning

Rounds 140 and 143 are merged into `development` (pull request 259). Astra (a separate reviewer)
kept reading Neon's areas line by line and found the Majors below, so they're a new round on a new
branch, `neon/sweep-r144`, cut from `development`. **Start from the current
`origin/neon/sweep-r144`**:
`git fetch origin neon/sweep-r144 && git checkout -B neon/sweep-r144 origin/neon/sweep-r144`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- **Show the test failing first:** run each new test before your fix and put the failure line in
  the report.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).

Your files: `src/app/overlays/readers.rs`, the export confirmation in `src/app.rs` (around lines 520-530 and 3500-3550 only), their tests, and `assets/help/05-*.md` and `assets/help/18-*.md`. Nothing else. Another Neon session is fixing the EPUB note form and highlights (`src/app/read/*`, `src/display/desk.rs`) on the
same branch at the same time, so stay inside your files. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests and the existing tests of
the modules you touched. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r144a.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r144..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NREV-140-003 · Major · real

src/app/overlays/readers.rs:199–207 on_export_key compares the current input with sample_default on every keystroke. Choose first chapters and type 32. The typed 3 matches the default, so 2 replaces it. Both preflight and export use Scope::first(2) via src/app.rs:527,3502. A range of 1-32 similarly becomes just chapter 2. This contradicts help 18.

Track whether the default is untouched and replace it only on the first input after switching modes.

Drive How much with Right, 3, 2 and check the exported sample includes chapter 32. Also check range 1-32 and 100000 words.

### NREV-140-004 · Major · real

src/app/overlays/readers.rs:622–660 draw_export and fit_rows. At 80×24 with 12 parts, leave the cursor on Word and press x with a public TK. Even after removing spacers there are 25 rows before the warning and at most 21 body slots. The viewport stays at the cursor. No warning appears, even at the Export button where the viewport ends at that button. src/app.rs:3524,3537–46 treats the invisible warning as confirmation on the next x. The writer can send a draft with unresolved markers despite help 05.

Reserve a visible warning and confirmation line whenever tks is set, independently of list scrolling.

Render 12 parts and one TK at 80×24. Press x from Word and separately from the button. Assert the first press visibly warns and writes nothing before confirmation.

