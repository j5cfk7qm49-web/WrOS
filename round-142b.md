# WrOS, Neon round 142, part 2: answer CodeRabbit's review of PR 258

Your round 142 work is pull request 258 into `development` (branch `neon/sweep-r142`). It passes
every check on the coordinator's machine. CodeRabbit reviewed it; its findings are below.
**Start from the current `origin/neon/sweep-r142`**:
`git fetch origin neon/sweep-r142 && git checkout -B neon/sweep-r142 origin/neon/sweep-r142`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix where a test is
  possible. Subject: `Fix CR258-<comment id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- **The two Majors in `src/app/outline.rs` come first**: EPUB source Undo routing, and keeping
  the current PDF capture when a reattach fails to open (build the replacement before committing it).
- **Help is part of the job** (CLAUDE.md): update the topics the findings name so they describe
  what the app does now. You may edit `assets/help/24-every-key.md`, `27-the-menu.md`,
  `43-outline-notes.md`, `44-outline-connections.md`, `42-read-a-pdf.md` and `22-on-disk.md`.
  Other pull requests also edit `27-the-menu.md` and `42-read-a-pdf.md`, so keep your changes to
  short, separate paragraphs or lines and don't reflow text you aren't changing. Casual, warm,
  plain, short sentences, no em dashes, menu paths with `›`.

Your files are round 142's list plus those help topics. Nothing else.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy -p grimoire-tui --all-targets -- -D warnings` and your new tests. If the disk runs
out, say so plainly.

Deliver `WrOS-Neon-result-r142b.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r142..HEAD`. No
credentials, and never ask for any.

## CodeRabbit's findings

### assets/help/44-outline-connections.md:11 [id 4954421265]

** Minor** · **Functional Correctness** · **Quick win**

**Correct the Connections shortcut in the menu reference too.**

`assets/help/27-the-menu.md:42` still tells writers to use `C` for Connections. That key opens **Make card**, not Connections. Change that reference to `c` as part of this correction.

As per coding guidelines, search the help for the old behavior and “correct every place that still describes it.”

_Source: Coding guidelines_

### src/app/outline.rs:500 [id 4954421285]

** Minor** · **Functional Correctness** · **Quick win**

**Keep paste from changing a running query.**

A paste can make the query box describe different results from those shown.

Consume paste without editing while a query runs, or cancel and invalidate that run before changing its text. Keep paste enabled when the query is idle.

### src/app/outline.rs:1120 [id 4954421300]

** Major** · **Data Integrity & Integration** · **Quick win**

**Route EPUB source Undo before enabling it.**

Choosing **Undo** from the palette while editing an EPUB source can undo a placement instead of the text.

Add EPUB form history routing before the list fallback, alongside the PDF route.

### src/app/outline.rs:2079 [id 4954421311]

** Major** · **Data Integrity & Integration** · **Quick win**

**Preserve the current PDF capture when opening fails.**

A failed reattachment attempt now discards unsaved capture text.

Construct the replacement before committing it. Clear stale chooser/review panels only on success. Apply the same ordering correction to Line 2060.

### src/app/outline/commands.rs:278 [id 4954421322]

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Explain filed-copy recovery in the PDF help.**

Writers now see **Open source** when `files/&lt;hash&gt;` is missing but the filed PDF remains. The PDF help does not explain this case. The only help change in this PR changes the Connections shortcut.

Update *Read a PDF* to explain that **Open source** can recover the missing backup link from an intact filed copy. Add the related storage explanation to *On disk*.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/app/outline/connections.rs:681 [id 4954421332]

** Minor** · **Maintainability & Code Quality** · **Quick win**

**Explain the new editor restrictions in the help.**

Writers now receive “Save or cancel what's open first” when they request Connections over a card draft or source editor. The help does not explain this restriction or the required next action. This PR changes only the shortcut spelling in topic 44.

Update *Connections, types and queries* for this restriction and the new editor paste behavior. Also update the relevant PDF, card and export topics for their changed input behavior.

As per path instructions, “a change a writer can see or press … updates the help in assets/help in the same pull request.”

_Source: Path instructions_

### src/app/outline/placements.rs:1009 [id 4954421347]

** Minor** · **Functional Correctness** · **Quick win**

**Document the new Outline restrictions and stale-route recovery.**

Writers now lose three Ctrl-K actions while placing. Open panels and source editors also block Outline actions. The PR updates only the Connections shortcut in help.

Update *Outline notes and their places*, *The menu*, and the relevant Connections guidance. Explain when actions are unavailable, how to restore them, and what happens when a route’s placement disappears.

As per path instructions, “Writer-visible changes—including keys, menu rows, messages, defaults, and behavior—must be reflected in the relevant in-app help in the same commit.”

Also applies to: 1022-1022

_Source: Path instructions_

### src/app/study.rs:446 [id 4954421360]

** Minor** · **Data Integrity & Integration** · **Quick win**

**Preserve the saved card set with the retained draft.**

After a version-change rejection, retrying an unchanged no-cards option can create an unintended card.

Retain `picked_text` and `preferred_cards` when the same option remains in `updated.options`. Keep reparsing genuinely edited text.

Based on learnings, an explicitly empty saved card set must remain empty when its quote contains `::`.

_Source: Learnings_

### src/app/study.rs:565 [id 4954421375]

** Minor** · **Functional Correctness** · **Quick win**

**Update the Study help for filtered conflict restoration.**

Writers can no longer use `s` to restore conflicts outside the current filter. However, assets/help/24-every-key.md:198-202 and assets/help/43-outline-notes.md:80-87 still describe restoration without that limit. This PR updates only the Connections help topic.

Update both Study references. Explain how to clear or change the filter to restore the other conflicts. Also document the retained draft and blank no-cards option behavior.

As per path instructions, “a change a writer can see or press” updates the help in `assets/help` in the same pull request.

_Source: Path instructions_

