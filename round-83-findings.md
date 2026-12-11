# CodeRabbit findings, ninth round, PR #242 (against 10d99c2b)

## Q1. `assets/help/40-read-an-epub.md:11`  (thread PRRT_kwDOVYH2zs7DBHbA)

** Minor** · **Functional Correctness** · **Quick win**

**Limit the automatic-retry promise to EPUB changes.**

Writers can wait for a layout-save retry that never occurs. If a divider edit fails to save while the EPUB is unchanged, `confirm_record` clears `pending`, but `book_save_pending` remains false (`src/app/layout.rs:969-995`). Both retry scheduling and screen discovery require that flag (`src/display/desk.rs:591-604,662-665`).

Limit this statement to saving the open EPUB. General arrangement changes do not receive the same automatic retry.

## Q2. `assets/help/41-the-graphical-desk.md:32`  (thread PRRT_kwDOVYH2zs7DBHbI)

** Minor** · **Functional Correctness** · **Quick win**

**Restrict mouse dragging to layouts with exactly two views.**

With Write beside Read above Outline, the Read/Outline split has two views, but no mouse divider grip appears. `two_view_axis` accepts only a root with two leaf children (`src/display/desk.rs:140-152`), and drag initiation rejects this nested layout (`src/display/desk.rs:1255-1256`).

Separate the mouse instruction from the split commands. State that mouse dragging requires exactly two views open. Direct writers to the divider keys for nested layouts.

## Q3. `src/app/layout.rs:1033`  (thread PRRT_kwDOVYH2zs7DBHbQ)

** Minor** · **Functional Correctness** · **Quick win**

**Keep graphical menu tests independent of the Foot session.**

If the test process inherits `WROS_SESSION=foot`, `choices()` returns no rows even when the fixture sets `available = true`. The positive menu assertions at `src/app/layout.rs:1583-1588` and `src/app/layout.rs:2160-2161` then fail before they can test split eligibility. Pass the session capability explicitly, or test the layout choices separately from the Foot filter. Keep a separate case that verifies Foot omits the rows.

## Q4. `src/app/outline.rs:873`  (thread PRRT_kwDOVYH2zs7DBHbZ)

** Minor** · **Functional Correctness** · **Quick win**

**Prepare Study before switching to it after a failed restore.**

If a project has Study saved as its only view and Commonplace cannot open, `src/display/desk.rs:1339-1344` leaves the writer in Write. `State::failed()` retains the persisted Study layout (`src/app/layout.rs:980-986`). Pressing Super+4 then matches the saved leaf and activates Study without retrying preparation. The writer reaches Study without a working store, even though a direct switch to an unsaved Study view would report the error and stay in Write.

Track whether the saved views were prepared, or retry preparation before activating a view from a failed restore. Keep the fast path for an already prepared desk.

## Q5. `src/app/outline.rs:1065`  (thread PRRT_kwDOVYH2zs7DBHbk)

** Minor** · **Functional Correctness** · **Quick win**

**Keep a newer Ctrl+Alt+Tab focus choice when an open is queued.**

With Write beside Read, choose **Open Outline below** from Write, then press Ctrl+Alt+Tab before screen discovery returns. The cycle command activates Read, but it does not cancel the queued open captured at `src/app/outline.rs:962-964`. When discovery confirms the same setup, replay activates Write again at `src/app/outline.rs:1008-1010` and leaves focus there.

Apply the existing queued-open cancellation rule when a layout command changes the active view, too. Keep queued closes and keep replaying opens when focus did not change.

## Q6. `src/app/read/epub.rs:381`  (thread PRRT_kwDOVYH2zs7DBHbt)

** Minor** · **Functional Correctness** · **Quick win**

**Keep ordinary Read edits active during a screen change.**

If a writer edits edition details while a layout request is pending, a changed-screen result can open a saved EPUB over that edit. This guard checks EPUB dialogs and reader panels, but not `read.prompt`.

`src/display/desk.rs:941-958` then restores the saved EPUB. `src/app/read.rs:1059-1060` hides the edit, and `src/app/read/epub.rs:579-591` sends subsequent keys to the EPUB instead. The text remains stored, but the writer must close the EPUB before completing the edit.

Use `ReadDesk::has_panel()` here so ordinary prompts and bibliography import reviews also defer restoration. Continue restoration after the panel closes.

## Q7. `src/display/desk.rs:670`  (thread PRRT_kwDOVYH2zs7DBHb3)

** Minor** · **Functional Correctness** · **Quick win**

**Clear the save error when the EPUB retry succeeds.**

If the layout directory is temporarily unwritable, the desk reports “Could not remember this arrangement.” Once the directory is writable, the retry at `src/display/desk.rs:699-704` saves the EPUB and clears the retry timer. It leaves the error in `app.msg`, so the status bar can still show a failed save (`src/app/overlays/bar/progress.rs:64-73`).

Clear or replace the notice when that save succeeds. Clear only the notice owned by the retry so a newer, unrelated message stays visible.

## Q8. `src/display/sway.rs:407`  (thread PRRT_kwDOVYH2zs7DBHcA)

** Minor** · **Data Integrity & Integration** · **Quick win**

**Keep untouched divider proportions when a resize is clamped.**

On a 640 px desk, shares `[50,775,175]` give widths `[100,428,112]`. Move the second divider right. The third tile can give up only 12 px, so the correct widths are `[100,440,100]`. The fallback at `src/display/sway.rs:400-408` gets those widths by rewriting every share to `[156,688,156]`. It changes the first divider’s saved share even though its position did not move.

If a new 1600 px setup inherits that layout through `src/app/layout.rs:1460-1472`, the first divider opens at 250 px instead of 100 px. Preserve the untouched share prefix where it already projects to the correct edge. Here `[50,794,156]` gives the same 640 px result without changing the first divider’s saved preference.
