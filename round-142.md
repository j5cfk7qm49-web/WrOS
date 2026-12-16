# WrOS, Neon round 142: bug sweep, Brain screens: Outline, cards, connections, Study, Journal, Lexicon, Review notes, Continuity, Pins

Base: branch `development` of the public repo https://github.com/j5cfk7qm49-web/WrOS at `8288b57c`
or later. Work on a local branch `neon/sweep-r142`.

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
   fix. Number your findings `N142-001`, `N142-002`, ...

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

- `assets/help/43-outline-notes.md`
- `assets/help/44-outline-connections.md`
- `src/app/continuity.rs`
- `src/app/continuity/knowledge_ui.rs`
- `src/app/journal.rs`
- `src/app/lexicon.rs`
- `src/app/milestones.rs`
- `src/app/outline.rs`
- `src/app/outline/cards.rs`
- `src/app/outline/commands.rs`
- `src/app/outline/connections.rs`
- `src/app/outline/export_bundle.rs`
- `src/app/outline/export_markdown.rs`
- `src/app/outline/placements.rs`
- `src/app/outline/query_editor.rs`
- `src/app/outline/schema.rs`
- `src/app/overlays/cards.rs`
- `src/app/pins.rs`
- `src/app/review_notes.rs`
- `src/app/study.rs`
- `src/palette.rs`
- `src/study_ui_tests.rs`
- `assets/help/02-the-outline.md`
- `assets/help/10-the-corkboard.md`
- `assets/help/29-pins.md`
- `assets/help/30-journal.md`
- `assets/help/36-lexicon.md`
- `assets/help/38-review-notes.md`
- `assets/help/39-continuity-and-milestones.md`

Tests go inline in these files (their own `#[cfg(test)]` modules) or in the test files listed. Help
changes go only in the help topics listed, written as `CLAUDE.md` says (casual, warm, plain, no em
dashes): any change a writer can see updates its help topic in the same commit.

## Known bugs in your files

### RB252-002 · ? · `assets/help/44-outline-connections.md`

assets/help/44-outline-connections.md · document or test block — A writer who enters uppercase C opens Make card, not Connections. The new dispatch handles uppercase C at src/app/outline.rs:1599-1603; Connections uses lowercase c at src/app/outline.rs:701-707.

*Suggested fix:* Distinguish the Connections shortcut from Shift-C. Change this instruction and assets/help/27-the-menu.md:41 to say c.

*Suggested test:* Manual check rc36_rb252_002 in assets/help/44-outline-connections.md against the live action — Distinguish the Connections shortcut from Shift-C.

### CR242-012 · Minor · `src/app/outline.rs`

src/app/outline.rs:1241 · pair_command — With Write beside Read, choose Open Outline below from Write, then press Ctrl+Alt+Tab before screen discovery returns. The cycle command activates Read, but it does not cancel the queued open captured at src/app/outline.rs:962-964.

*Suggested fix:* Keep a newer Ctrl+Alt+Tab focus choice when an open is queued. Apply the existing queued-open cancellation rule when a layout command changes the active view, too.

*Suggested test:* src/app/outline.rs · rc36_cr242_012 — Keep a newer Ctrl+Alt+Tab focus choice when an open is queued. Exercise with Write beside Read, choose Open Outline below from Write, then press Ctrl+Alt+Tab before screen discovery returns.

### RB253-011 · ? · `src/app/outline.rs`

src/app/outline.rs:1146 · switch_desk_view — In Solo mode, a writer can open the export destination box and press Super+4. Study appears, but the hidden export box still receives Enter before Study can reveal a card.

*Suggested fix:* Apply the modal guard before Solo switching as well as paired activation.

*Suggested test:* src/app/outline.rs · rc36_rb253_011 — Keep the export prompt visible when switching Solo views. Exercise in Solo mode, a writer can open the export destination box and press Super+4.

### RB253-006 · ? · `src/app/outline.rs`

src/app/outline.rs:1146 · switch_desk_view — In Solo mode, open Export Markdown…, then press Super+4. Study becomes visible, but typing and Enter still go to the hidden export prompt because export handling precedes Study handling.

*Suggested fix:* Guard Solo navigation while a destination or replacement decision is open.

*Suggested test:* src/app/outline.rs · rc36_rb253_006 — Keep export prompts visible during Solo view switches. Exercise in Solo mode, open Export Markdown…, then press Super+4.

### CR249-027 · Minor · `src/app/outline.rs`

src/app/outline.rs:477 · paste — After Shift-E, Ctrl-V inserts nothing. Lines 1248–1250 handle it before this dispatch. paste_desk then reaches CommonplaceDesk::paste, which accepts only prompt or draft.

*Suggested fix:* Route clipboard input to the PDF source form. Route paste to pdf_edit through CaptureForm::paste.

*Suggested test:* src/app/outline.rs · rc36_cr249_027 — Route clipboard input to the PDF source form. Exercise after Shift-E, Ctrl-V inserts nothing.

### CR249-028 · Minor · `src/app/outline.rs`

src/app/outline.rs:1894 · open_selected_pdf_source — If a writer leaves PDF metadata review, switches to Outline in solo mode, and presses Shift-O, Read shows the old review instead of the source page. open_at_source sets pdf.book but leaves pdf.review intact. That review takes precedence in rendering, input, and polling.

*Suggested fix:* Resolve the existing review before opening a source. Handle the existing review before this call.

*Suggested test:* src/app/outline.rs · rc36_cr249_028 — Resolve the existing review before opening a source. Exercise if a writer leaves PDF metadata review, switches to Outline in solo mode, and presses Shift-O, Read shows the old review instead of the source page.

### RB249-003 · Minor · `src/app/outline.rs`

src/app/outline.rs:447 · open_today — If a writer opens Shift-E before midnight, types changes, switches to Write, and returns to Outline after midnight, this guard permits replacing the outline. The replacement sets pdf_edit to None, so the changes disappear without saving or cancellation.

*Suggested fix:* Treat pdf_edit as a live draft in open_today and slot preparation.

*Suggested test:* src/app/outline.rs · rc36_rb249_003 — Preserve unsaved PDF source edits across date changes. Exercise if a writer opens Shift-E before midnight, types changes, switches to Write, and returns to Outline after midnight, this guard permits replacing the outline.

### RB251-002 · ? · `src/app/outline.rs`

src/app/outline.rs:447 · open_today — If a writer leaves an EPUB Shift-E form open, switches away, and returns after midnight, this condition permits Outline replacement. The replacement initializes epub_edit to None, so the unfinished text disappears without save or cancellation.

*Suggested fix:* Include epub_edit in date and slot replacement guards.

*Suggested test:* src/app/outline.rs · rc36_rb251_002 — Keep unfinished EPUB edits across the date change. Exercise if a writer leaves an EPUB Shift-E form open, switches away, and returns after midnight, this condition permits Outline replacement.

### RB251-001 · ? · `src/app/outline.rs`

src/app/outline.rs:509 · edit_history — In Outline's Shift-E form, Ctrl-Z and Ctrl-Y do nothing. on_desk_key handles these keys before the new form dispatch, but this editor lookup only checks prompt and draft.

*Suggested fix:* Route both history actions to the active EPUB field before underlying editors.

*Suggested test:* src/app/outline.rs · rc36_rb251_001 — Route Undo and Redo to the EPUB edit form. Exercise in Outline's Shift-E form, Ctrl-Z and Ctrl-Y do nothing.

### CR250-078 · Minor · `src/app/outline.rs`

src/app/outline.rs:563 · save — If the same note appears twice under one parent, editing the second row and saving jumps to the first row. Reload preserves the index, but this lookup then picks the first matching item ID.

*Suggested fix:* Keep the edited placement selected after saving. Use the draft's saved placement ID for reselection when present.

*Suggested test:* src/app/outline.rs · rc36_cr250_078 — Keep the edited placement selected after saving. Exercise if the same note appears twice under one parent, editing the second row and saving jumps to the first row.

### RB251-003 · ? · `src/app/outline.rs`

src/app/outline.rs:1058 · has_active_desk_editor — While Edit Brain note is open, menu or palette Paste, Undo and Redo report “Open a note or text field first.” This predicate ignores epub_edit, so unavailable_action rejects those actions before dispatch. Direct Ctrl-V still works.

*Suggested fix:* Include EPUB edit state in has_active_desk_editor.

*Suggested test:* src/app/outline.rs · rc36_rb251_003 — Recognize the EPUB form as an active desk editor. Exercise while Edit Brain note is open, menu or palette Paste, Undo and Redo report “Open a note or text field first.” This predicate ignores epub_edit, so unavailable_action rejects those actions before dispatch.

### CR242-011 · Minor · `src/app/outline.rs`

src/app/outline.rs:1146 · switch_desk_view — If a project has Study saved as its only view and Commonplace cannot open, src/display/desk.rs:1339-1344 leaves the writer in Write. State::failed() retains the persisted Study layout.

*Suggested fix:* Prepare Study before switching to it after a failed restore. Track whether the saved views were prepared, or retry preparation before activating a view from a failed restore.

*Suggested test:* src/app/outline.rs · rc36_cr242_011 — Prepare Study before switching to it after a failed restore. Exercise if a project has Study saved as its only view and Commonplace cannot open, src/display/desk.rs:1339-1344 leaves the writer in Write.

### CR214-038 · Minor · `src/app/outline.rs`

src/app/outline.rs:1208 · prepare_paired_view — Pair with Outline, close the pair, then open solo Outline the next day. open_today replaces the main slot with the new Today list, but closing the pair did not clear outline_ready. When the writer pairs with Outline again, src/app/outline.rs:917-927 skips preparation and shows Today instead of the project notes.

*Suggested fix:* Prepare project notes again when the Outline slot changes. Invalidate readiness when the slot is replaced, or tie readiness to the slot contents.

*Suggested test:* src/app/outline.rs · rc36_cr214_038 — Prepare project notes again when the Outline slot changes. Exercise pair with Outline, close the pair, then open solo Outline the next day.

### CR214-010 · Minor · `src/app/outline.rs`

src/app/outline.rs:1208 · prepare_paired_view — If Outline beside Write is open when you pair Write with Outline, prepare_paired_view moves the project notes out of the side slot but leaves side_visible set. When you close the pair from Write, the editor still gives space to the side pane, but the pane draws nothing.

*Suggested fix:* Keep Outline beside Write usable after closing a pair. Keep the side pane state separate, or hide it during the transfer and restore it explicitly when the pair closes.

*Suggested test:* src/app/outline.rs · rc36_cr214_010 — Keep Outline beside Write usable after closing a pair. Exercise if Outline beside Write is open when you pair Write with Outline, prepare_paired_view moves the project notes out of the side slot but leaves side_visible set.

### CR214-039 · Minor · `src/app/outline.rs`

src/app/outline.rs:1299 · apply_pair_command — If a writer has typed into an Outline search or naming prompt, clicking Pair with Study can discard the text. The menu dispatch does not check pair_modal().

*Suggested fix:* Keep the open Outline prompt when pairing views. Block the command while a view-local prompt is open.

*Suggested test:* src/app/outline.rs · rc36_cr214_039 — Keep the open Outline prompt when pairing views. Exercise if a writer has typed into an Outline search or naming prompt, clicking Pair with Study can discard the text.

### CR214-040 · Minor · `src/app/outline.rs`

src/app/outline.rs:1299 · apply_pair_command — If a writer presses q during a selection reload, switches to Write, and closes the pair before the quote opens, the quote preview can appear the next time they open Read. The close path at src/app/outline.rs:972-977 changes the pair state, but the display retires only reader pictures. tick_read then consumes the old quote request on return.

*Suggested fix:* Cancel a queued quote when closing the Read companion. Cancel the deferred request when Read leaves the visible layout, not when it merely loses focus in a visible pair.

*Suggested test:* src/app/outline.rs · rc36_cr214_040 — Cancel a queued quote when closing the Read companion. Exercise if a writer presses q during a selection reload, switches to Write, and closes the pair before the quote opens, the quote preview can appear the next time they open Read.

### CR252-004 · Minor · `src/app/outline/cards.rs`

src/app/outline/cards.rs:200 · prefill_for_note — If the quote contains :: , the saved card uses only the text before that separator as its prompt. The supplied capture test uses Estuary :: tidal {{mouth}}.

*Suggested fix:* Keep card syntax inside a captured quote literal. Preserve the complete quote as the prompt when constructing the card.

*Suggested test:* src/app/outline/cards.rs · rc36_cr252_004 — Keep card syntax inside a captured quote literal. Exercise if the quote contains :: , the saved card uses only the text before that separator as its prompt.

### CR253-005 · Minor · `src/app/outline/cards.rs`

src/app/outline/cards.rs:200 · prefill_for_note — If a captured quote contains A :: B, the prefill becomes A :: B ::. After the writer types Answer, the saved card has prompt A and answer B :: Answer.

*Suggested fix:* Keep quote delimiters from changing the card fields. Handle literal quote content before constructing the card syntax.

*Suggested test:* src/app/outline/cards.rs · rc36_cr253_005 — Keep quote delimiters from changing the card fields. Exercise if a captured quote contains A :: B, the prefill becomes A :: B ::.

### CR252-003 · Minor · `src/app/outline/cards.rs`

src/app/outline/cards.rs:79 · paste — Pasting front :: followed by a newline and back produces front ::back. The parser no longer recognizes that separator, so saving creates a note with no study card.

*Suggested fix:* Preserve word boundaries when pasting into a card draft. Replace line breaks and tabs with spaces before filtering other control characters.

*Suggested test:* src/app/outline/cards.rs · rc36_cr252_003 — Preserve word boundaries when pasting into a card draft. Exercise pasting front :: followed by a newline and back produces front ::back.

### CR253-004 · Minor · `src/app/outline/cards.rs`

src/app/outline/cards.rs:79 · paste — Pasting Question :: followed by a tab and Answer produces Question ::Answer. The card parser rejects that separator, so saving creates a linked note with no Study card.

*Suggested fix:* Use the same whitespace normalization as ordinary card entry and preserve delimiter spacing.

*Suggested test:* src/app/outline/cards.rs · rc36_cr253_004 — Preserve whitespace when pasting card text. Exercise pasting Question :: followed by a tab and Answer produces Question ::Answer.

### CR249-029 · Minor · `src/app/outline/commands.rs`, `assets/help/43-outline-notes.md`

src/app/outline/commands.rs:229 · describe — If files/<hash> is missing but the readable filed copy remains, this check reports “Stored PDF file missing” and removes the source-action hints. However, Shift-O restores the backup from that copy and opens the PDF.

*Suggested fix:* Do not report a recoverable PDF as unresolved. Make the status check at src/app/outline/commands.rs:255-258 account for the readable copy.

*Suggested test:* src/app/outline/commands.rs · rc36_cr249_029 — Do not report a recoverable PDF as unresolved. Exercise if files/<hash> is missing but the readable filed copy remains, this check reports “Stored PDF file missing” and removes the source-action hints.

### CR253-006 · Minor · `src/app/outline/export_markdown.rs`, `assets/help/43-outline-notes.md`

src/app/outline/export_markdown.rs:136 · open_brain_markdown_export — In paired Study, open the filter input, then choose Export Markdown from Ctrl-K. switch_desk_view returns because the Study input is modal, but this function still creates the export prompt. Study remains visible while typing goes to the hidden destination box.

*Suggested fix:* Do not open an invisible export prompt after a refused view switch. Create the prompt only after Outline becomes active.

*Suggested test:* src/app/outline/export_markdown.rs · rc36_cr253_006 — Do not open an invisible export prompt after a refused view switch. Exercise in paired Study, open the filter input, then choose Export Markdown from Ctrl-K.

### CR253-020 · Minor · `src/app/outline/export_markdown.rs`, `assets/help/43-outline-notes.md`

src/app/outline/export_markdown.rs:227 · on_brain_markdown_export_key — If a writer starts an export, switches to Write, and presses Esc, WrOS opens the menu instead of cancelling. With the Outline side inactive, desk_accepts_input() is false, so the key never reaches this handler.

*Suggested fix:* Keep cancellation reachable after switching to Write. Route running-export cancellation before desk-specific dispatch, or provide an explicit cancel command outside Outline.

*Suggested test:* src/app/outline/export_markdown.rs · rc36_cr253_020 — Keep cancellation reachable after switching to Write. Exercise if a writer starts an export, switches to Write, and presses Esc, WrOS opens the menu instead of cancelling.

### CR253-019 · Minor · `src/app/outline/export_markdown.rs`, `assets/help/43-outline-notes.md`

src/app/outline/export_markdown.rs:70 · MarkdownExportState::paste — If a writer opens export over a note draft and reaches Replace existing folder?, Ctrl-V changes the hidden note. This branch returns false, so paste_desk falls through to CommonplaceDesk::paste.

*Suggested fix:* Consume paste in ConfirmReplace without changing any editor. Test Ctrl-V and bracketed paste above a nonempty note, plus normal editing in Prompt.

*Suggested test:* src/app/outline/export_markdown.rs · rc36_cr253_019 — If a writer opens export over a note draft and reaches Replace existing folder?, Ctrl-V changes the hidden note. This branch returns false, so paste_desk falls through to CommonplaceDesk::paste. Verify the following outcome. Consume paste in ConfirmReplace without changing any editor. Test Ctrl-V and bracketed paste above a nonempty note, plus normal editing in Prompt.

### CR252-005 · Minor · `src/app/outline/placements.rs`

src/app/outline/placements.rs:969 · run_outline_action — If a writer runs Make card… through Ctrl-K while Connections is open, the card draft opens behind Connections. Connections still receives the keys, so the action appears not to work.

*Suggested fix:* Close or reject the current panel before opening the card draft. Apply one consistent rule to all three states.

*Suggested test:* src/app/outline/placements.rs · rc36_cr252_005 — Close or reject the current panel before opening the card draft. Exercise if a writer runs Make card… through Ctrl-K while Connections is open, the card draft opens behind Connections.

### CR253-008 · Minor · `src/app/outline/placements.rs`

src/app/outline/placements.rs:969 · run_outline_action — With Connections or a PDF/EPUB editor open, Ctrl-K still offers Make card…. This branch installs card_draft but leaves the existing panel or editor open.

*Suggested fix:* Do not open a card draft behind another editor. Reject the action with the existing busy message while panel, pdf_edit, or epub_edit owns input.

*Suggested test:* src/app/outline/placements.rs · rc36_cr253_008 — Do not open a card draft behind another editor. Exercise with Connections or a PDF/EPUB editor open, Ctrl-K still offers Make card….

### CR250-080 · Minor · `src/app/outline/placements.rs`

src/app/outline/placements.rs:292 · find_row — Place Alpha under Beta, return to Today, and open Alpha's locations. Ctrl-Z removes the Beta placement, but revalidation restores the old details panel.

*Suggested fix:* On find_row miss stop navigation, refresh locations and explain the missing placement.

*Suggested test:* src/app/outline/placements.rs · rc36_cr250_080 — Reject a numbered location if its placement is gone. Exercise place Alpha under Beta, return to Today, and open Alpha's locations.

### CR250-081 · Minor · `src/app/outline/placements.rs`

src/app/outline/placements.rs:706 · place_here — The placement is saved before self.load, but the Undo entry is written after it. If the view reload fails, Ctrl-Z can undo an earlier change instead of the placement that just saved.

*Suggested fix:* Record Undo before reloading the list after a successful placement. Record the command as soon as publication succeeds, as remove_selected does.

*Suggested test:* src/app/outline/placements.rs · rc36_cr250_081 — Record Undo before reloading the list after a successful placement. Exercise the placement is saved before self.load, but the Undo entry is written after it.

### CR253-022 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:77 · from_conflict — In the empty-capture fixture at src/study_ui_tests.rs:431-448, pressing 1, then Enter keeps the empty set. Pressing E, then Enter instead saves the same quote as a new card.

*Suggested fix:* Preserve the preloaded card set when the writer saves without edits. Initialize the unchanged-text marker from the preloaded option when it has a saved set.

*Suggested test:* src/app/study.rs · rc36_cr253_022 — Preserve the preloaded card set when the writer saves without edits. Exercise in the empty-capture fixture at src/study_ui_tests.rs:431-448, pressing 1, then Enter keeps the empty set.

### CR253-029 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:250 · refresh — If a writer reveals a card's child-supplied answer, edits the child in Outline, and returns to Study, the card keeps its CardKey. The refreshed answer replaces the old one, but Study keeps revealed true and accepts a grade without a new reveal.

*Suggested fix:* Hide a changed answer until the writer reveals it again. Compare the displayed prompt and answer as well as the key.

*Suggested test:* src/app/study.rs · rc36_cr253_029 — Hide a changed answer until the writer reveals it again. Exercise if a writer reveals a card's child-supplied answer, edits the child in Outline, and returns to Study, the card keeps its CardKey.

### CR253-038 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:250 · refresh — If a peer grades a card before seeing its conflict, importing that grade adds an attached review without changing the competing versions. Refresh keeps the old attached_reviews, so Study reports a different count than it would if the writer opened the same conflict now.

*Suggested fix:* Refresh version metadata independently of local editor contents and selection.

*Suggested test:* src/app/study.rs · rc36_cr253_038 — Refresh conflict details without replacing the draft. Exercise if a peer grades a card before seeing its conflict, importing that grade adds an attached review without changing the competing versions.

### CR253-023 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:295 · paste — Pasting Question :: first line followed by a newline and second line into a conflict draft joins the lines. Saving then persists the joined text.

*Suggested fix:* Normalize CRLF and tabs through Editor for conflict prose only.

*Suggested test:* src/app/study.rs · rc36_cr253_023 — Keep line breaks in pasted conflict text. Exercise pasting Question :: first line followed by a newline and second line into a conflict draft joins the lines.

### CR252-007 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:378 · save_conflict_resolution — If one device clears a card and another device edits it, Study lists the empty version as a choice. Selecting that version and pressing Enter returns “Card text cannot be blank” and leaves the conflict unresolved.

*Suggested fix:* Allow an empty existing version to resolve a conflict. Remove this creation-style restriction from conflict resolution.

*Suggested test:* src/app/study.rs · rc36_cr252_007 — Allow an empty existing version to resolve a conflict. Exercise if one device clears a card and another device edits it, Study lists the empty version as a choice.

### CR253-030 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:378 · save_conflict_resolution — A valid NoteCards version can contain blank text and an empty card set. If that version competes with a cloze set, Study can load the blank version, but both Enter and Ctrl-S stop at “Card text cannot be blank” before reaching the exact-pick path.

*Suggested fix:* Let writers keep a saved blank capture version. Allow an unchanged pick of a saved blank version.

*Suggested test:* src/app/study.rs · rc36_cr253_030 — Let writers keep a saved blank capture version. Exercise a valid NoteCards version can contain blank text and an empty card set.

### CR253-039 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:378 · save_conflict_resolution — If a writer types a resolution and a peer adds another version before Enter, the store correctly refuses to save. This branch then clears self.conflict before it reloads, so the writer loses the typed text.

*Suggested fix:* Keep unsaved resolution text when newer versions arrive. Keep the draft available while showing the new versions.

*Suggested test:* src/app/study.rs · rc36_cr253_039 — Keep unsaved resolution text when newer versions arrive. Exercise if a writer types a resolution and a peer adds another version before Enter, the store correctly refuses to save.

### CR253-040 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:421 · key — Study treats each S key event as a new press. A held key sends repeat events after its initial delay.

*Suggested fix:* Require KeyEventKind::Press in both set-aside and restore arms.

*Suggested test:* src/app/study.rs · rc36_cr253_040 — Holding S flips a set-aside conflict back and forth. Exercise study treats each S key event as a new press.

### CR253-041 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:421 · key — Set aside a conflict, then apply a filter that excludes it. Study hides the set-aside count and restore prompt, but pressing S still clears the session-wide map.

*Suggested fix:* Intersect restored conflicts with the current filter and report any still deferred.

*Suggested test:* src/app/study.rs · rc36_cr253_041 — Do not restore conflicts outside the current filter without notice. Exercise set aside a conflict, then apply a filter that excludes it.

### CR252-006 · Minor · `src/app/study.rs`, `assets/help/44-outline-connections.md`

src/app/study.rs:77 · from_conflict — When two devices add card text to a note that has no text, the conflict view shows card sets but no text versions. The editor then lists every card as prompt :: answer.

*Suggested fix:* Card conflicts on an empty note can save a different card set. Keep the card kind in the conflict options, or save the selected card set directly instead of rebuilding it from text.

*Suggested test:* src/app/study.rs · rc36_cr252_006 — Card conflicts on an empty note can save a different card set. Exercise when two devices add card text to a note that has no text, the conflict view shows card sets but no text versions.

### CR250-082 · Minor · `src/palette.rs`

src/palette.rs:334 · entries — entries offers ALL with only outline_actions_available. While placing Alpha, Locations hits run_outline_action then browse redirects to placing_key.

*Suggested fix:* Gate incompatible actions in both palette and dispatcher. Test Locations and both delete choices during placement and again after Esc.

*Suggested test:* src/palette.rs · rc36_cr250_082 — Gate incompatible actions in both palette and dispatcher. Exercise entries offers ALL with only outline_actions_available.

### CR253-025 · Trivial · `src/study_ui_tests.rs`, `assets/help/44-outline-connections.md`

src/study_ui_tests.rs:452 · make_card_from_capture_links_without_mutating_and_shows_due_in_study — This assertion also passes if Make card creates an accidental card from the source quote, or if only the source card is due. Assert that the session has exactly one due card and that its key.node is card_node.

*Suggested fix:* Assert that only the new card is due. Assert that the session has exactly one due card and that its key.node is card_node.

*Suggested test:* src/study_ui_tests.rs · rc36_cr253_025 — Assert that only the new card is due. Exercise this assertion also passes if Make card creates an accidental card from the source quote, or if only the source card is due.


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
`neon/sweep-r142`, one commit per fix (its test with it), each keeping the build green. Then make
`WrOS-Neon-result-r142.zip` holding `NEON_REPORT.md` and the output of
`git format-patch development..HEAD` (one file per commit); use Python's `zipfile` if `zip` is
missing, without asking. Put `NEON_REPORT.md` inside the zip as well as in your reply. Offer the zip
for download. No credentials, and never ask for any.
