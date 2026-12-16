# WrOS, Neon round 143, part 2: answer CodeRabbit's review of PR 257

Your round 143 work is pull request 257 into `development` (branch `neon/sweep-r143`). It passes
every check on the coordinator's machine (one lint fix added on top). CodeRabbit reviewed it; its
findings are below. **Start from the current `origin/neon/sweep-r143`**:
`git fetch origin neon/sweep-r143 && git checkout -B neon/sweep-r143 origin/neon/sweep-r143`.

The findings are information: check each against the code.
- Fix the real ones, one commit each. Subject: `Fix CR257-<comment id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- **The two Majors in `apps/mobile/src/index.html` come first.**
  - Back must wait for an autosave already in flight. Only one leave may run at a time.
  - Text typed while Back waits must be saved or kept, never dropped. If the save fails or
    reports a conflict, the editor stays open with the writer's text.
  - Keep the fix small and readable. There is no JS test harness, so check with `node --check`
    on the extracted script. Then walk the timing by hand in the report: autosave in flight →
    Back → typing during the wait → save result.
- Help topics you may edit for these: `assets/help/17-music.md`, `37-prose-dashboard.md` and
  `12-revision.md`. Casual, warm, plain, short sentences, no em dashes.
- The test that calls `App::new` must use `App::with` and the explicit `Setup { .. }` literal, as
  other tests do, so it never touches the real home directory.

Your files are round 143's list plus those three help topics. Nothing else.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy -p grimoire-tui --all-targets -- -D warnings` and the touched tests. If the disk runs
out, say so plainly.

Deliver `WrOS-Neon-result-r143b.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test or check, result as actually run) and `git format-patch origin/neon/sweep-r143..HEAD`.
No credentials, and never ask for any.

## CodeRabbit's findings

### apps/mobile/src/index.html:877 [id 4953649035]

** Major** · **Stability & Availability** · **Quick win**

**Wait for an active save before starting the Back save.**

Back can report a false conflict with this editor's own autosave. `clearTimeout()` cannot cancel a save that already started. This call then sends another request with the same stale `seen_`.

Track and await the active save. Permit only one leave operation at a time. Keep its scene state until all associated save completions have settled.

### apps/mobile/src/index.html:880 [id 4953649051]

** Major** · **Data Integrity & Integration** · **Quick win**

**Preserve edits made while Back waits for a save.**

If the writer types while Back awaits `save()`, those edits are lost. The textarea remains editable, but this line clears `open` without checking the latest text.

Disable editing until leaving completes, or save any newer text before clearing `open`. Keep the editor active if that save fails or reports a conflict.

### src/app/overlays/help.rs:70 [id 4953649062]

** Minor** · **Functional Correctness** · **Quick win**

**EPUB quote dialogs can show PDF help.**

The help guard for quote dialogs checks only whether PDF reading help is active. It does not check the quote origin. A stored PDF attachment chooser keeps PDF reading help active after a writer opens an EPUB passage and starts a quote. The writer then sees the `read-a-pdf` topic for an EPUB quote.

The guard should show `read-a-pdf` only when the quote origin is PDF. EPUB quotes should keep `read-an-epub`.

### src/app/overlays/player.rs:219 [id 4953649072]

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Update the player help for the rounded time display.**

The player now rounds elapsed time and duration before displaying minutes and seconds. The player section in `assets/help/17-music.md:44-52` remains unchanged. The menu-help edits do not describe this behavior.

Add a short explanation to the player section.

As per path instructions, “a change a writer can see or press” must update the relevant help in the same pull request.

_Source: Path instructions_

### src/app/prose_dashboard.rs:930 [id 4953649079]

** Minor** · **Functional Correctness** · **Quick win**

**Explain the no-selection response in the Voice help.**

If no profile is selected, `D` now shows “no selected profile” and stays on Voice. The affected topic, `assets/help/37-prose-dashboard.md:41`, remains unchanged. Add this condition beside its deletion instructions.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/app/prose_dashboard.rs:1476 [id 4953649111]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Keep the test out of the developer's real configuration.**

On WrOS, running this test can delete real Spotify configuration and cache directories. `App::new` calls `Setup::from_config`, which runs `migrate_off_spotify` against the real home directory when the WrOS sound helper exists (src/app.rs:188-196; src/music/mod.rs:96-133). The temporary project does not isolate those operations.

Use `App::with` with default music/settings, a fixed theme, and `background: false`. This preserves dashboard initialization without running startup migration.

### src/voice.rs:574 [id 4953649117]

** Minor** · **Functional Correctness** · **Quick win**

**Document the stopped Windows voice in the help.**

If the Windows voice disconnects, WrOS now stops reading and displays “the voice stopped” instead of remaining stuck. The updated menu help does not explain this behavior.

Add a short explanation to the Read aloud section in `assets/help/12-revision.md`. Explain what the message means and that the writer can start Read aloud again.

As per path instructions, “a change a writer can see or press” must update the help in the same pull request.

_Source: Path instructions_

