# WrOS, Neon round 143, part 3: help, Workflow and read aloud

Round 143 is merged into `development` (pull request 259). Astra (a separate reviewer) read Neon's round 143 files line by line and found the Majors below. They go on `neon/sweep-r144`, cut from `development`. **Start from the current `origin/neon/sweep-r144`**:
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

Your files: `src/app/overlays/help.rs`, `src/app/workflow.rs`, `src/voice.rs`, their tests, and the help topics for help, Workflow and reading aloud. Nothing else. Two other Neon sessions are working on the same branch at the same time (the export overlay, and the EPUB reader in `src/app/read`), so stay inside your files. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings`, your new tests and the existing tests of
the modules you touched. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r143c.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, failure before the fix, result after, as actually run) and
`git format-patch origin/neon/sweep-r144..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NREV-143-001 · Major · real

src/app/overlays/help.rs:145 question_opens_help exempts MusicServerForm but allows Help on ChangePassword, WifiConnect and BackupForm. In Settings > Change password, type abc?tail into the current password box. The question mark is valid (system_views.rs:277). main.rs:1742 opens Help before on_password_form_key, then on_help_key and draw_topics display tail unmasked as search text. This is local screen disclosure.

Give editable secret fields the question mark and retain F1 for explicit help. Audit the other Settings text fields through the same dispatch.

Send actual key events including Shift-? and a synthetic suffix to each masked form. Assert the form remains active with the full value and no rendered suffix. Test F1 independently.

### NREV-143-003 · Major · real

src/app/workflow.rs:525 reload_workflow restores store.state.selected without checking the visible lifecycle. Create A then B, archive B, press r on Active. The persisted selection is still B, so Active lists A but previews B. Delete now trashes B and p promotes B instead of an active reference.

Revalidate the selection against scratch_ids after reload and before commands. Clear it on empty lists.

Archive the latest created note, reload on Active and assert preview, selection and Delete all refer to A. Also reload on empty Active and assert no hidden action.

### NREV-143-004 · Major · real

src/voice.rs:385–476 one_at_a_time ignores stdin write errors and treats any child exit as successful speech. With eSpeak installed but exiting nonzero, Read manuscript aloud advances silently through every sentence and scene. tick_reading in src/app/overlays/reading.rs:294 receives Done and opens the next scene. nixos/modules/base.nix:80–82 identifies this as the WrOS engine.

Propagate write, wait and unsuccessful exit errors through Event::Failed. Reap failed children and keep intentional pause, jump and stop separate.

Use a local fake espeak-ng that consumes stdin and exits 1. Request two sentences plus a queued scene. Expect Failed before the second sentence, no Done and the original scene still open.

