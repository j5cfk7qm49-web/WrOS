# CodeRabbit findings, fifth round, PR #242 (against 4cfca220)

## K1. `assets/help/24-every-key.md:124`  (thread PRRT_kwDOVYH2zs7C2ZbK)

** Minor** · **Functional Correctness** · **Quick win**

**Separate the graphical shortcut from Foot switching.**

In Foot, Ctrl-Alt-Tab does not switch from Outline. The layout shortcut requires a multi-view layout, and Foot remains in Solo. Place this shortcut with the graphical-desk controls so readers do not mistake it for a Foot or console switching key.

## K2. `assets/help/27-the-menu.md:45`  (thread PRRT_kwDOVYH2zs7C2ZbT)

** Minor** · **Functional Correctness** · **Quick win**

**Describe which divider the command moves.**

In a nested layout, a horizontal move can resize an outer split rather than the focused view’s immediate split. The command selects the nearest enclosing split on the requested axis. State that rule so writers can predict which views will change size.

## K3. `nixos/tests/desk-session.nix:381`  (thread PRRT_kwDOVYH2zs7C2Zbe)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the OCR tolerance for “waterwheel.”**

The `desk-session` check can fail even when the Study title renders correctly. The previous test documented that OCR sometimes reads Unifont’s `w` as `u` and accepted that substitution at both positions (`base:nixos/tests/pair-session.nix:346`). The new exact match can time out before the test checks whether the modal kept the text out of Write.

Restore `[wu]ater[wu]heel` for the screen check. Keep the exact `waterwheel` check for the manuscript on disk.

## K4. `src/app/layout.rs:32`  (thread PRRT_kwDOVYH2zs7C2Zbm)

** Minor** · **Functional Correctness** · **Quick win**

**Make the narrow-view help match the notice on screen.**

A narrow tile says “Ctrl-D then F1 for help” (`src/app/layout.rs:32`, `src/ui.rs:96-117`). *The graphical desk* instead quotes “Too narrow: widen this view or press Ctrl-D” (`assets/help/41-the-graphical-desk.md:39-40`). Describe the actual recovery steps: widen the tile or press Ctrl-D to expand it, then press F1 for help.

As per path instructions, a change a writer can see or press “updates the help in assets/help in the same pull request.”

## K5. `src/app/layout.rs:1103`  (thread PRRT_kwDOVYH2zs7C2Zbu)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Remember the new EPUB when Read is the only view left.**

Open EPUB A beside Write, then close Write and open EPUB B in the remaining Read view. The close now saves Read as a singleton (`src/app/layout.rs:1095-1104`), but the Solo branch returns before the EPUB hash check (`src/display/desk.rs:473-492`). Reopening the project restores A, not B. With both views still open, B reaches the hash check.

Update the saved hash when Read is the saved, visible singleton. Keep temporary Solo switches from changing the hidden layout.

## K6. `src/app/layout.rs:1288`  (thread PRRT_kwDOVYH2zs7C2Zbz)

** Minor** · **Stability & Availability** · **Quick win**

**Enforce the no-follow check when opening layout records.**

Both readers check `symlink_metadata` and then open the path separately (`src/app/layout.rs:1280-1290,1317-1326`). If the record path changes between those operations, the open can follow a link that the metadata check never saw. The existing symlink test covers only a link already present at the check.

Use a no-follow open and verify that the opened handle is a regular file before reading it. Keep the existing size limits and the rejection of non-regular records.

Also applies to: 1322-1322

## K7. `src/app/outline.rs:965`  (thread PRRT_kwDOVYH2zs7C2Zb3)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Do not replay a close against a different screen setup.**

Choose **Close this view** on setup A while Read is focused. If discovery reports setup B, the desk loads B before replay (`src/display/desk.rs:513-520,606-621`). The queued command carries only the view (`src/app/outline.rs:962-965`). If B also contains Read, replay closes B’s Read tile, and confirmation can save that change to B.

Bind each edit to the arrangement it came from. If discovery loads a different setup, discard the stale edit and tell the writer to try again. Keep replaying edits when discovery confirms the original setup.

## K8. `src/app/outline.rs:989`  (thread PRRT_kwDOVYH2zs7C2Zb_)

** Minor** · **Functional Correctness** · **Quick win**

**Recheck modal focus before replaying a close.**

With an EPUB open in Read, choose **Close this view**, then press Ctrl+F while screen discovery is pending. Ctrl+F opens the reader’s Search panel (`src/app/read/reader.rs:782-793`). Even if discovery returns the same setup, replay closes Read without rechecking `pair_modal()` (`src/app/outline.rs:972-989`). The Search panel stays in the reader, but the view and its keyboard focus are gone.

Recheck the modal guard before changing the layout or active view. If a panel has opened, leave it in control and cancel or defer the queued edit.

## K9. `src/app/read/epub.rs:373`  (thread PRRT_kwDOVYH2zs7C2ZcE)

** Minor** · **Functional Correctness** · **Quick win**

**Preserve EPUB filename corrections during a screen change.**

If Sway reports changed outputs while **Correct EPUB** is waiting for Enter, `paired_epub_import_open()` does not recognize `Dialog::Correct` (`src/app/read/epub.rs:370-375`). The setup restore proceeds (`src/display/desk.rs:386-398,606-624`) and clears the dialog before checking the saved EPUB hash. The writer loses the pending metadata and filename changes and must enter them again.

Include `Dialog::Correct` in the restore deferral. Keep restoring immediately when no confirmation is open.

## K10. `src/display/desk.rs:579`  (thread PRRT_kwDOVYH2zs7C2ZcJ)

** Major** · **Data Integrity & Integration** · **Quick win**

**Do not replace the dock’s layout when the source view is absent.**

Suppose the laptop has Read focused and the dock has a saved Write/Study layout. Choose **Open Outline below** from Read just as the dock connects. WrOS loads Write/Study, then replays the edit with Read as its source (`src/display/desk.rs:518-520,577-580`). Because Read is absent, `src/app/layout.rs:1183-1207` creates a fresh Read/Outline pair. A matching confirmation then saves that pair over Write/Study.

If the connected setup has a multi-view layout but no longer contains the source view, keep that layout and ask the writer to choose where to open Outline. Continue replaying the edit when the source view is still present.

## K11. `src/display/desk.rs:593`  (thread PRRT_kwDOVYH2zs7C2ZcO)

** Minor** · **Data Integrity & Integration** · **Heavy lift**

**Check the connected screens again after the EPUB review.**

If Sway reports a dock while an EPUB review is open, WrOS saves the dock key for later (`src/display/desk.rs:386-399,610-612`). If the writer unplugs the dock before dismissing the review and no new arrangement completes, WrOS still loads the dock’s saved layout and reader state. A later Sway response can correct the setup key, but only after WrOS replaces the current desk.

Start a fresh output query when the review closes. Restore the layout and replay any queued edits only after the query confirms the connected setup.

## K12. `src/display/sway.rs:763`  (thread PRRT_kwDOVYH2zs7C2ZcX)

** Minor** · **Functional Correctness** · **Quick win**

**Verify fullscreen before confirming the last view.**

After a close leaves one view, WrOS can confirm the close even if the primary is still tiled. The desk test server at `src/display/desk.rs:1802-1813` acknowledges `fullscreen enable` but keeps reporting `fullscreen_mode: 0`. The new Solo path accepts that tree at `src/display/sway.rs:752-768`. The caller can then save the one-view layout at `src/display/desk.rs:435-444`.

Check the primary’s fullscreen state in the final tree before returning success. Update the test server to report the state change on success, and retain its current behavior as a negative test.

## K13. `src/help.rs:37`  (thread PRRT_kwDOVYH2zs7C2Zcd)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the previous topic title searchable.**

A writer who searches for “Side-by-side views” no longer finds the desk topic. The search matches hyphens literally, but the new article uses “side by side”. Normalize hyphens in searches or retain the old title as a search alias.
