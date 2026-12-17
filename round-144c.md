# WrOS, Neon round 144, part c: CodeRabbit's review of pull request 260

Pull request 260 holds your rounds 144, 143 part 3 and 142 part f. CodeRabbit reviewed it: no
Majors, seven Minors. **Start from the current `origin/neon/sweep-r144`**:
`git fetch origin neon/sweep-r144 && git checkout -B neon/sweep-r144 origin/neon/sweep-r144`.

The findings are information: check each against the code.
- Fix the real ones, one commit each. Subject: `Fix CR260-<id>: <what changed>`.
- For a code fix, add a test that fails without the fix. For a help fix, no test is needed.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working.

**Five findings are help updates.** The project rule: a change a writer can see updates the help in
the same change. Find the topic that describes the old behaviour (`grep -rn` in `assets/help`) and
correct it there. If a key's meaning changed, update `assets/help/24-every-key.md` too, then run
`python3 tools/generate-keyboard-reference.py` and commit the regenerated
`docs/keyboard-reference.html`. Style: casual, warm, plain, short sentences, no em dashes, menu paths
with `â€º`. Say what it does for the writer before how it works.

**Shift-E silent drop (CR260-4965546416):** if the quote or section the writer edited changed
underneath them, keep the form open with the same conflict message the note-text check uses. Never
report success while dropping a draft.

**Caption vs description (CR260-4965546437 and the architecture note below): do not change the saved
highlight format.** The owner's rule: no saved-format change without his yes. Instead, when a saved
quote matches both the generated description and the caption of the same figure, resolve to the
caption. Every highlight saved before round 144 was a caption, so old highlights keep working, and a
description highlight with the same text as its caption lands on identical words. Test: a figure
whose caption repeats its description; highlight the caption; it resolves (not Lost).

Architecture note from the review, for context:

> The reader distinguishes description and caption while selecting text, but loses that distinction
> when it hands the highlight to Brain. If the rendered description and caption satisfy the same
> endpoint, quote, and context checks, a valid selection can be saved successfully and then resolve
> as ambiguous against the same book.

**Building:** don't link the `grimoire-tui` test binary (shared disk). Type-check with
`cargo clippy -j2 --workspace --all-targets -- -D warnings` (`CARGO_TARGET_DIR=/tmp/target-r144c`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`), then
`cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Delete the target dir before you
package. The coordinator runs your tests before and after on a bigger machine, so say what each
test should print when it fails on the old code.

Your files: `src/app/read/epub_capture.rs`, `src/app/read/reader.rs`, `src/app/read/reader/*.rs`,
`crates/grimoire-core/src/epub/reading.rs`, `assets/help/*.md`, `docs/keyboard-reference.html`,
`docs/KEYBOARD_SHORTCUTS.md`, and their tests. **Do not touch `apps/mobile`.**

Deliver `WrOS-Neon-result-r144c.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix in a
line, test, expected failure on the old code, checks run) and
`git format-patch origin/neon/sweep-r144..HEAD`. No credentials, and never ask for any.

## CodeRabbit's findings

### CR260-4965546376 (`src/app/outline.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Update the help for the new undo routing and source-edit refusals.**

Writers cannot find these changed behaviors in Help. This PR updates only `assets/help/12-revision.md`.

Document export-destination `Ctrl-Z` and `Ctrl-Y` in `assets/help/24-every-key.md:25-26` and the export section of `assets/help/43-outline-notes.md:112-114`. Explain that replacement confirmation ignores undo. Also document the new source-edit refusal at Line 639, including how to finish or cancel the edit before quitting or switching projects.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.” The referenced CLAUDE.md rule also requires key changes in `24-every-key.md` and the relevant feature topic.

_Source: Path instructions_

### CR260-4965546394 (`src/app/overlays/help.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Document the changed Settings Help key.**

On these Settings routes, `?` no longer opens Help, including when a non-input row is selected. Writers must use `F1` there.

Only `assets/help/12-revision.md` changes in this PR. Update `assets/help/23-settings.md` and `assets/help/24-every-key.md` with the Settings exception and the `F1` alternative.

As per path instructions, “Keys require updates to `24-every-key.md` and the relevant feature topic.”

_Source: Path instructions_

### CR260-4965546407 (`src/app/overlays/readers.rs`)

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Update export help for the changed input behavior.**

Writers can now enter `32` without the second digit replacing the first. However, `assets/help/18-compile.md:69` remains unchanged. The only help update in this PR concerns read aloud.

Update the **How much** instructions to explain that the first typed character replaces the default and later characters append. Also describe the pinned TK warning where export warnings are documented.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request. Flag any that doesn't.”

_Source: Path instructions_

### CR260-4965546416 (`src/app/read/epub_capture.rs`)

** Minor** · **Data Integrity & Integration** · **Quick win**

**A Shift-E quote or section edit can be dropped without a warning.**

If a retarget changes the same quote or section field that the writer edited in the Shift-E form, the save keeps the retargeted value. It does not apply the writer's edit. The form still closes and reports "EPUB source note updated." The writer loses the edit without a message. The note-text conflict check at lines 384-388 does not cover these fields, because it runs only when the note text changed.

Saving must not report success while it discards a draft section or quote. Use the same conflict behavior as the note-text check, which keeps the draft open. Alternatively, apply a stated precedence and tell the writer which value was kept. The fix choice is open, but the silent discard is not acceptable.

### CR260-4965546426 (`src/app/read/reader/capture.rs`)

** Minor** · **Functional Correctness** · **Quick win**

**Document the new EPUB selection restriction.**

Writers now receive a refusal when a highlight crosses from an image description to its caption or another block. The relevant help does not explain this restriction. The only help change in this PR concerns read aloud.

Update `assets/help/40-read-an-epub.md` with the restriction and recovery action. Also document the new Shift-E conflict behavior that keeps a draft open.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### CR260-4965546437 (`src/app/read/reader/capture.rs`)

** Minor** · **Functional Correctness** · **Heavy lift**

**Caption highlights can become Lost right after saving.**

A figure caption that repeats the generated description can make a new highlight unresolvable. Example:

```html
[Image: Map]
```

Selecting `Map` in the caption saves the same locator fields as selecting it in the generated description `[Image: Map]`. Resolution then sees two matching sources. The exact pass clears its result, and the recovery scan rejects two occurrences. The mark is placed as `Lost` even though the EPUB did not change.

Save whether the quote came from the description or the caption in the locator. Use that source when resolving. Keep the ambiguity check only for records that lack the source.

Location: src/app/read/reader/capture.rs:197-206 and crates/grimoire-core/src/epub/reading.rs:48-68.

### CR260-4965546452 (`src/app/workflow.rs`)

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Document which note reload selects.**

After reload, Scratchpad can now select the first note in the current lifecycle instead of the persisted hidden note. If the view is empty, it clears selection. This changes the preview and the target of subsequent commands.

Update `assets/help/31-scratchpad.md` to explain this behavior. That topic is unchanged; the PR's only help update covers read aloud.

As per path instructions, “a change a writer can see or press” must update the help in the same pull request.

_Source: Path instructions_

