# WrOS, Neon round 142, part 3: answer CodeRabbit's second review of PR 258

Your round 142 work is pull request 258 into `development` (branch `neon/sweep-r142`). It passes
every check on the coordinator's machine, including your part 2 fixes. CodeRabbit reviewed it
again; its 6 findings are below (2 Majors). **Start from the current `origin/neon/sweep-r142`**:
`git fetch origin neon/sweep-r142 && git checkout -B neon/sweep-r142 origin/neon/sweep-r142`.
(The coordinator added one commit on top of your part 2: EPUB source Undo routing and
`PdfRead::empty_like`. Build on it.)

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix where a test is
  possible. Subject: `Fix CR258-<comment id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- **The PDF Major comes first** (`src/app/read/pdf.rs`, id 4958175119): opening a PDF note from
  Outline, and the reattach path in `src/app/outline.rs`, must never throw away an open PDF review
  or its unsaved text. Pick one rule for both paths: either refuse the open with a short message
  while a review is open, or keep the review. Refusing is simpler and fine. Write a test that opens
  a review, types text, then opens a PDF note: the text must still be there.
- **The Study set-aside Major** (id 4958175065): correct the help so it says what the code does
  (setting a conflict aside drops its draft). Don't change the set-aside code in this round.
- **Help is part of the job** (CLAUDE.md): you may edit `assets/help/24-every-key.md`,
  `27-the-menu.md`, `40-read-an-epub.md`, `42-read-a-pdf.md`, `43-outline-notes.md` and
  `44-outline-connections.md`. Other pull requests also edit `27-the-menu.md`, `40-read-an-epub.md`
  and `42-read-a-pdf.md`, so keep your changes to short, separate lines and don't reflow text you
  aren't changing. Casual, warm, plain, short sentences, no em dashes, menu paths with `›`.

Your files are round 142's list plus those help topics. Nothing else.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy -p grimoire-tui --all-targets -- -D warnings` and your new tests. If the disk runs
out, say so plainly.

Deliver `WrOS-Neon-result-r142c.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r142..HEAD`. No
credentials, and never ask for any.

## CodeRabbit's findings

### assets/help/43-outline-notes.md: [id 4958175045]

** Minor** · **Functional Correctness** · **Quick win**

**Help says the Edit menu hides placement actions. It does not.**

While you place a note, Edit still lists **Remove this placement** and **Delete item everywhere…**. Choosing either one shows "Finish or cancel placing first." Ctrl-K hides them. The help in `assets/help/43-outline-notes.md` and `assets/help/27-the-menu.md` must say the same thing. Correct both topics so they describe the Edit menu and Ctrl-K as they behave. Reword the sentence so that Ctrl-K hides the actions and the Edit menu rejects them until placing ends.

### assets/help/43-outline-notes.md: [id 4958175065]

** Major** · **Data Integrity & Integration** · **Quick win**

**Setting a conflict aside discards its draft.**

The help says Study keeps your draft when newer versions arrive while a conflict is set aside. It does not. Pressing `S` drops the conflict editor, including the draft text and any picked no-cards option. Only the item and its versions stay in the set-aside list. When newer versions arrive, Study opens a new editor with an empty draft.

Correct the help so it matches the code. The draft is kept only when a save detects newer versions while the list is open.

```diff
--- "a/assets/help/43-outline-notes.md"
+++ "b/assets/help/43-outline-notes.md"
@@ -94,9 +94,11 @@
   again to bring back set-aside conflicts that match your current filter, or
   clear or change the filter with `F` to reach the others. A blank no-cards
   option can be saved directly. Then press `Enter` or `Ctrl-S` to save. If
-  newer versions arrive while the list is open or set aside, Study reloads
-  them instead of saving over them, keeping your draft (`E` to edit) and any
-  unchanged no-cards pick. Grading a conflicted card waits
+  newer versions arrive while the list is open and you press `Enter` or
+  `Ctrl-S`, Study reloads them instead of saving over them, keeping your draft
+  (`E` to edit) and any unchanged no-cards pick. Setting a conflict aside
+  drops its draft. If newer versions arrive while it is set aside, Study
+  shows them in a new, empty draft. Grading a conflicted card waits
   until the conflict is resolved, and prior reviews stay attached.
 - A cancelled, incomplete, truncated or stale search cannot start a Study
   session. Finish a complete search first.
```

If you want the draft to survive set-aside, that is a code change in the set-aside handler and the refresh path. The help text above then becomes wrong for that case and must change again.

### assets/help/43-outline-notes.md: [id 4958175087]

** Minor** · **Functional Correctness** · **Quick win**

**Paste during a Markdown export reaches your open draft.**

The help says paste does nothing while an export runs. That is not true. While the export runs, paste goes to the active view, so text can land in an open editor or card draft. Update the sentence so writers know to keep their cursor out of their draft during an export.

### src/app/outline/connections.rs: [id 4958175098]

** Minor** · **Functional Correctness** · **Quick win**

**Ctrl-Z during a running query can undo a saved placement.**

A Connections query that is running does not own Ctrl-Z. The key falls through to the list fallback and reverts the last note move. Keep the running-query restriction on the query editor. Skip the list fallback while any Outline panel is open, so placement Undo runs only when no panel is open.

### src/app/read/epub_capture.rs: [id 4958175109]

** Minor** · **Functional Correctness** · **Quick win**

**Document Undo and Redo in the EPUB source editor.**

Writers can now use `Ctrl-Z` and `Ctrl-Y` in the active EPUB source field. The EPUB topic does not describe this behavior. The key reference names only EPUB search and bookmark boxes. (assets/help/40-read-an-epub.md:128-137, assets/help/24-every-key.md:25-26)

Update both references to include the source editor. The PDF topic already documents its equivalent behavior.

As per path instructions, “Every writer-visible change … must be reflected in the relevant in-app help in the same commit.”

_Source: Path instructions_

### src/app/read/pdf.rs: [id 4958175119]

** Major** · **Data Integrity & Integration** · **Quick win**

**Opening a PDF note from Outline discards an unsaved PDF review.**

Switching to Outline does not check for an open PDF review. The PDF-note open then replaces the reader with an empty one, so the review and its unsaved editor text are lost. The reattach path at src/app/outline.rs:2088-2090 has the same replacement. Before this change, opening the source kept the open review.

Keep the review text when a PDF note opens. Either block the open while a review is open, or keep the review in place. Apply the same rule to both paths.

