# Keyboard shortcuts and compatibility

The upstream shortcuts remain functional. `assets/help/24-every-key.md` is the compiled searchable reference and its exact key list is tested bidirectionally.

| Key | Current behavior |
|---|---|
| F1 / ? where not typing | Offline help |
| F2 / F3 | Timer start-pause / reset |
| F4–F7 | Existing music controls (optional, off by default) |
| F8 / F9 | Spelling suggestions / themes |
| **F10** | Open the menu bar; Left from File reaches the view tiles (the outline has no default key) |
| **Super+1–4** | Switch to Write, read, Outline or Study in tile order |
| **F11** | Choose/show/hide the independent editable secondary pane; menu/palette chooses a replacement |
| **F12** | WrOS home dashboard |
| **Ctrl-D** | Strict focus; same established shortcut, tightened hiding/focus behavior |
| Tab / Shift-Tab | Cycle visible panes in Write or visible links in an open EPUB |
| Ctrl-K | Existing command palette, including home/system/workspaces/tutorial/Pinboard actions |
| Ctrl-S / Ctrl-Q | Save / quit in conventional sessions; installed WrOS hides Quit and directs you to lock or shut down |
| Esc | Existing close/menu behavior; closes dashboard to resume |

From the menu bar, Esc then W opens Power. Select a view tile and press Enter to switch views. About WrOS is in Help.

In an EPUB, press T for Contents, Ctrl-F to search, B for Bookmarks, and
Shift-B to save a place. Backspace returns from a link and Esc goes back to
the previous reader screen or the edition.

On the graphical desk, Ctrl-D expands the active view or restores the layout.
If a box is too large for a narrow tile, Ctrl-D gives it room and Esc closes
it. Your own shortcuts take precedence over Ctrl-Alt-S and Ctrl-Alt-E.
The View menu also offers Swap with next view and Equalise views.

In a PDF, [ and ] always turn file pages. With no selection, Left/Right pan
when the zoomed page overflows horizontally and turn pages when it fits the
pane width. Up/Down scroll within the page. In **Fitted text**, Page Up/Page Down only
scroll rows, even on a short page; use Left/Right or [ and ] to turn pages. In
**Original page**, Page Up/Page Down scroll when the page overflows vertically
and turn pages when it fits. Press g for **Go to
page…**, b for **Bookmarks**, or Shift-B to save the current page. F1 opens
the PDF help. On the graphical desk, o switches views, + and - zoom, and 0
fits the page. Use [ and ] at any zoom. Ctrl-F searches and n and Shift-N step through
results. Press v then Shift with an arrow to select, or drag on the original
page. Ctrl-C copies, h highlights, a adds a Brain note, q quotes and c cites.
In Outline, Shift-O opens the source, Shift-E edits and Shift-R reattaches.

## Custom aliases

Settings › Look and keyboard › Keyboard › Keyboard shortcuts selects an action, then Enter captures a new alias. Choose Ctrl+Alt+A–Z or F10–F12. Plain letters, legacy Ctrl bindings, Tab, Esc and F1–F9 are protected. Duplicate aliases are replaced explicitly in the capture UI; invalid/reserved keys are rejected. This is an **additive compatibility strategy**, not arbitrary rebinding/removal of all legacy shortcuts.

Aliases persist per machine at `paths::data_dir()/writingdeck/shortcuts.json`, using schema v1. Invalid files are preserved and defaults remain usable; an external edit conflicts rather than being overwritten. The file is also human-editable with a validated structure:

```json
{"version":1,"bindings":[
  {"chord":"F10","action":"outline"},
  {"chord":"F11","action":"secondary"},
  {"chord":"F12","action":"dashboard"},
  {"chord":"Ctrl+Alt+G","action":"system-settings"}
]}
```

Available alias actions: dashboard, system-settings, tutorial, outline, secondary, focus, save, find, palette, pinboard, pins (sidebar toggle), pin-current, journal, scratchpad, handoff, productivity, measured-goals, calendar, advanced-sprints, achievements, daily-challenges, story-spark, menu-bar.

From rc13, F10 opens the menu bar. That default lives in the code, not the file: rc13 writes `menu-bar` to the file only when you bind the menu bar to a key yourself, so rc12 can still read a file rc13 saved after a go-back. A file that already gives F10 to something (rc12 wrote `F10 → outline` with its defaults) keeps it; Esc still opens the bar there. A file that leaves both F10 and the menu-bar action unbound gets the menu bar on F10. More complete shortcut customization is planned. F11/F12 retain their secondary/dashboard fallbacks. Moving the menu bar to another key exposes the legacy F10 outline fallback. Explicit aliases take precedence.

## Card controls

Pinboard (`p` on home or Ctrl-K) uses Up/Down for card/list selection, PgUp/PgDn for independent card scrolling, h/q for heading/selected-quote capture, Home for the unique semantic anchor, and Enter/e for explicit original-source editing. v toggles the responsive sidebar. Category input is text, not prose-edit commands. Card controls never remap ordinary editor letters. Full controls and persistence limits: [PINS](PINS.md) or F1 → Sticky-note pins.

## Journal controls

Tools › Notes › Writing journal… or Ctrl-K opens Writing journal. Left/Right/t select dates, Tab changes facts/reflection view, scrolling does not move either editor, c records current clean measured counts, Enter/e explicitly edits the original reflection, and r reloads/retries pending facts. Reader paste never executes these letters as commands. F1 links the full [journal help](JOURNAL.md); the printable reference includes these modal keys. The explicit force-quit warning is prefixed and outranks journal metadata/count warnings so it stays visible at 80 columns.

## Layout and terminal limits

Shortcuts refer to logical letters after Linux/XKB has translated keys. Text is never remapped again for Colemak. Raw physical-key positions cannot reliably be reconstructed from terminal escape sequences. Use arrows/function keys when layout-independent positions matter. Avoid Ctrl+Alt aliases that a particular locale's AltGr arrangement produces ambiguously. Existing non-ASCII AltGr/Unicode input normalization is retained.

The terminal may not distinguish Ctrl-I from Tab or Ctrl-M from Enter. Existing menu/palette actions remain the discoverable fallback. Generic tty support does not promise every Kitty-protocol or hardware scan-code feature.

## Tutorial and tests

Tutorial lessons 2, 8, 9, 10, 11, 12, 13, 14, 15 and 16 use the actual layout/focus/outline/alias/secondary-edit features. TUI tests exercise translated Unicode and logical aliases labeled across QWERTY/Colemak/DH scenarios. Real console DH mapping is a separate VM assertion; physical keyboard verification remains outstanding. No menu-description/help/key guard test was removed to add these features.

## Scratchpad, handoff and starter controls

Dashboard s/o or Ctrl-K opens Scratchpad/Session handoff. Ctrl-K works from the read-only Pinboard/Journal/Scratchpad/Handoff too; prose readers suppress paste commands. Scratchpad n/N and Enter/e explicitly edit originals, l links, p promotes, v opens the independent original scene, x cancels only an unwritten preparation, Tab/a/Delete change reference lifecycle. Handoff s arms saved user prose, g resumes context, o toggles next-open display. Workspaces b applies an explicit empty-original starter; p edits its card-ID set (Space, a/z, Enter, A follow all, Esc cancel). Full guarantees: [WORKFLOW](WORKFLOW.md), [WORKSPACES](WORKSPACES.md), and their built-in F1 topics.

## Recorded productivity tools

Tools › Progress and Ctrl-K expose all six M5 pages. The six additive alias targets have no forced new default chord. In the reader: 1–6/Tab choose pages, arrows choose, PgUp/PgDn scroll, r reloads/retries metadata, F1 gives policy, Esc returns. Each page labels its explicit create/accept/pause/rest-day/filter/disable controls. Numeric/date fields retain invalid input and original settings. Read-only pages suppress paste/cut/undo/drag commands rather than passing them to a hidden source editor. Lessons 18/20/21 use actual persisted actions, not opening a page. Full controls and limits: [DAILY_CHALLENGES](DAILY_CHALLENGES.md).

## M6 Story Spark

No default binding was changed. Use Tools › Progress, Ctrl-K Story Spark, the optional widget, or add a `Story Spark` logical alias. **1/2/3/4** choose plot/exercise/combined/fixed daily; **p/e/r** reroll independent/joint components; **f/x** favorite/dismiss; **s/a** save/result actions; **h/F** history/favorites; **o** draft filters; **v** provenance; **t** optional assignment; **l** optional presentation only; **u** explicit reload; arrows/Enter select; PgUp/PgDn scroll; Esc returns; F1 policy. Filter Escape cancels and Enter explicitly saves. The M5 Daily challenges page has **S** for the separate optional self-reported Spark assignment. Modal feedback and refused normal quits are visible; no pasted text is interpreted as Spark commands. Full details: [STORY_SPARK](STORY_SPARK.md).
