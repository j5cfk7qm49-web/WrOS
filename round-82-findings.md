# CodeRabbit findings, eighth round, PR #242 (against 5c953945)

## P1. `src/app/layout.rs:896`  (thread PRRT_kwDOVYH2zs7C9RqB)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Retry saving the EPUB after a temporary write failure.**

If Read is the only view left, opening EPUB B should replace EPUB A in the saved layout. If that write fails, `src/app/layout.rs:894-902` clears `book_save_pending` before returning the error. The desk shows the error, but later ticks do not retry: B is already in `saved.book`, so `remember_book` does not set the flag again (`src/display/desk.rs:565-578`). Restoring write access and leaving B open still leaves A in the layout record.

Keep the EPUB update pending until the write succeeds. Retry with a delay and check the project and screen setup again before writing. Keep compositor confirmation separate so a disk error does not rearrange the desk.

## P2. `src/app/outline.rs:960`  (thread PRRT_kwDOVYH2zs7C9RqI)

** Minor** · **Functional Correctness** · **Quick win**

**Do not silently discard Equalise when the screens change.**

With two views open, connect a dock without resizing the existing tiles and press Ctrl-Alt-E. Equalise bypasses the screen check at `src/app/outline.rs:957-966`. If Sway applies the command and reports the dock, `src/display/desk.rs:469-480` reloads the dock layout before confirmation. This prevents a write under the wrong setup, but the Equalise command is lost without a retry message.

Check the setup before geometry edits too, or report that the writer must retry when the completion detects a different setup. Keep the guard against saving the old layout over the dock’s layout.

## P3. `src/app/outline.rs:1065`  (thread PRRT_kwDOVYH2zs7C9RqQ)

** Minor** · **Functional Correctness** · **Heavy lift**

**Keep rapid Ctrl-Alt-Tab presses moving through the views.**

With Write, Read, and Outline open, press Ctrl-Alt-Tab twice before Sway moves keyboard focus. The first press immediately activates Read in the app, but the second press still arrives from Write. The input router sets the saved focus back to Write before dispatching the shortcut (`src/display/desk.rs:1140-1142,1386-1390`). The second press selects Read again instead of Outline. Before this change, the active app view stayed on Write until confirmation, so the second press advanced from the saved focus.

Keep requested focus separate from the window that delivered a layout shortcut. Apply each cycle command to the last requested focus. Keep explicit clicks able to select another view.

## P4. `src/app/read/epub.rs:388`  (thread PRRT_kwDOVYH2zs7C9RqT)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the EPUB file picker and repair dialog open during screen changes.**

While a layout request is pending, press Enter on an edition with two EPUB attachments. Read opens the file picker at `src/app/read/epub.rs:641-649`. If Sway then reports a changed setup, `src/display/desk.rs:469-480` starts restoration. This guard does not recognize `Dialog::Files` or `Dialog::Repair`. The restore clears the dialog before checking the saved hash, so the writer loses the selection or repair prompt even when the new layout has no saved EPUB.

Defer restoration for these dialogs too. When the dialog closes, use the existing fresh screen query before restoring the layout.

## P5. `src/display/desk.rs:1004`  (thread PRRT_kwDOVYH2zs7C9Rqa)

** Minor** · **Functional Correctness** · **Heavy lift**

**Closing a new blank window can close Read instead.**

Start with Write beside Read. Open Outline beside Write, then close the new blank window before Sway confirms the split. The model produces `[Write, Outline, Read]`, but `src/display/desk.rs:163-180` appends the new surface at slot 2. The close handler records Read from that slot. After confirmation, the window ID and view check both pass, so WrOS closes Read and leaves Outline open.

Keep the new surface bound to the view being opened, or treat a close on an unconfirmed blank surface as cancellation of that open. Keep using the confirmed mapping for windows that already show a view.

## P6. `src/display/desk.rs:1267`  (thread PRRT_kwDOVYH2zs7C9Rqf)

** Minor** · **Functional Correctness** · **Quick win**

**Keep the current view when the saved Study view cannot open.**

If a saved layout contains only Study and the Commonplace store cannot open, `src/display/desk.rs:1264-1267` records the preparation error but only breaks out of the loop. The function then activates Study. It shows “No cards due,” and its Refresh key cannot work without the store. A direct switch to Study stops on the same error.

Return after failed preparation. Restore the reader and activate the saved view only after preparation succeeds.

## P7. `src/display/desk.rs:1714`  (thread PRRT_kwDOVYH2zs7C9Rqn)

** Major** · **Data Integrity & Integration** · **Quick win**

**Keep the dock restore test out of the developer’s Commonplace library.**

The HDMI case restores Write/Study from the fixture at `src/display/desk.rs:1714-1724`. Preparing Study opens Commonplace. The fixture does not set library or cache paths, so a normal test run uses the developer’s paths. It can create directories there and migrate `Documents/Brain` to `Documents/Commonplace` if the destination does not exist.

Set `commonplace.set_paths` to directories inside the fixture before running the restore.

## P8. `src/display/desk.rs:1719`  (thread PRRT_kwDOVYH2zs7C9Rqs)

** Minor** · **Data Integrity & Integration** · **Heavy lift**

**Store test layout records inside the test fixture.**

The confirmation at `src/display/desk.rs:1719-1724` writes `desk-layouts` records to the process data directory. A temporary project changes the record key, not its storage directory (`src/app/layout.rs:1305-1308`). On a normal test run, the records go into the developer’s profile and remain after the project fixture is removed.

Give these tests a temporary layout store, or run the disk-backed cases in a subprocess with a private data directory. A private Commonplace path alone does not isolate these writes.

## P9. `src/display/sway.rs:332`  (thread PRRT_kwDOVYH2zs7C9Rq0)

** Minor** · **Functional Correctness** · **Heavy lift**

**Stop the selected divider without moving the next one.**

On a 640 px desk, set a horizontal pair to 30:70 and open a third view beside the first. The requested shares become `[150,150,700]`, which project to widths `[100,100,440]`. If the writer moves the first divider right, `src/app/layout.rs:342-362` changes only the first two shares. But `src/display/sway.rs:328-334` projects the new shares to `[128,100,412]`. Both dividers move, even though the middle tile has no width to give up. The final check accepts those widths because it uses the same projection.

For a divider command, clamp the move to the room available from the two adjacent tiles and keep the other boundaries fixed. Keep the full-layout projection for restore and Equalise.
