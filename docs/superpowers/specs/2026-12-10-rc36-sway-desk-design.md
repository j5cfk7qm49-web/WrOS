# rc36: the sway desk

Status: the owner chose this scope on 2026-12-10. rc36 shipped slice 1 (up to four views, their
layout remembered per project and screen setup) and slice 7 (no Foot session). The
layer-shell support slice 2 needs is in `wros-wayland`, but the shared bar is not built. Neither
are slices 3 to 6, and none of them has an RC yet; see [the roadmap](../../ROADMAP.md). It builds on
[the Sway exploration](2026-12-10-sway-window-management-exploration.md) and its
[bar mock-ups](../../mockups/rc36-bars/index.html).

## Why

The roadmap's rc36 calls for letting sway manage the graphical desk's windows and layout,
"potentially replacing Grimoire's own graphical pane management". rc36 already ships a pair of
views (#190). The owner asked for the exploration to cover as much of WrOS as possible, then to
build as much as is reasonable, and chose to put all of it in rc36.

For a writer this means:
- Keeping what they need in view while writing: a book, notes, cards, help or the tutorial, on one
  screen or across two.
- One set of bars instead of one per view.
- A text console version that stays simpler, with most of the same features. It is also the fallback
  when the graphical session can't start.

## Owner decisions (2026-12-10)

| Question | Decision |
|---|---|
| Bars | **Option A:** one shared WrOS bar across the screen. Views draw no bars of their own on the graphical desk. |
| Scope | All of the sway work goes in rc36. |
| Views at once | Up to 4, on every screen size. |
| Tabs, stacking, workspaces, music scratchpad | Included. |
| Ctrl-D with two monitors | Covers only the focused screen. |
| Write's inner panes (F11 second editor, Outline beside Write, pins sidebar) | Become sway windows on the graphical desk. The text console keeps them as inner panes. |
| The Foot session (Grimoire in a terminal window under sway) | Dropped in rc36. |
| The text console | A simpler version with most of the desk's features, one view at a time. It is the fallback when sway can't start. |

## Goals

1. **A layout tree** replaces the pair.
   - Up to 4 views, side by side or above each other, with one level of nesting. Example:
     Write | (read over Outline).
   - The writer can swap, resize, equalise and move focus by direction.
   - Every view and Write's inner panes can be tiled.
   - Each project remembers its layout on this laptop, separately for each screen setup.
2. **One shared bar** (option A).
   - A top bar and the two bottom bars, drawn once across each screen.
   - The tiles show every view on screen and which one has the keyboard.
   - The bottom bars follow the focused view.
   - Menus and the Wi-Fi, sound, battery and clock panels open from the shared bar.
3. **More views.** Help (F1) and the tutorial become views that can sit beside Write. Music too.
4. **Multiple monitors.**
   - Move a view to the other screen.
   - Each screen setup keeps its own layout.
   - Unplugging a screen brings its views back to the remaining one without losing anything.
   - Ctrl-D fills only the focused screen.
5. **Tabs and stacking.** Any split can show its views as tabs or as a stack, with one visible
   at a time.
6. **Desks: sway workspaces.** Up to 4 desks, each with its own layout.
7. **Music in a scratchpad.** Music opens over the desk and hides again without disturbing the
   layout.
8. **Floating boxes.**
   - Find anything (Ctrl-K) and catalogue search float centred over the whole desk, not inside
     one narrow view.
   - A catalogue search no longer blocks the other views.

## Non-goals

- No change to sign-in, the installer or the recovery menu. Each stays in its own isolated session
  (exploration §4.4), which the writing sway never manages.
- No change to the lock. It isn't a view and the desk never arranges it, but it does depend on the
  writing sway: its supervisor connects to that sway's Wayland and IPC sockets and checks which
  program is behind them before it runs. A slice that changes those sockets, `WROS_SWAY_SESSION` or
  the sway process can break those checks, so it runs the lock's VM tests too. The checks stay as
  they are.
- No second process. All windows belong to the one Grimoire `App`, which keeps sole ownership of
  files, saving, undo, history and recovery.
- No multi-window layout in the text console. It shows one view at a time, as now.
- Settings stays a modal box. Exploration §4.1 explains why: an unattended 15-second preview.

## Anti-goals: this fails if

- A writer loses words because a window closed, a screen was unplugged, or sway restarted.
- Confirmations (power, delete, save conflicts) can be bypassed by clicking another window. They
  stay modal across every window (`pair_modal()` today).
- The text console can't reach a core feature (writing, reading, saving, recovery, navigation,
  Help, the tutorial) that the graphical desk has.
- A graphics failure leaves the writer with nowhere to write: the console fallback must keep working.
- The desk can't recover: a layout file that can't be read must fall back to a single Write view.

## Constraints

- **HP Stream:** 2 GB RAM, 1366x768.
  - A visible tiled view costs under 1 MB.
  - A hidden tab, stacked view, other desk or scratchpad window holds about 16 MB at 768p and
    31 MB at 1080p if it keeps its buffers.
  - So hidden windows release their buffers and pictures, and draw nothing until shown.
  - Idle CPU must stay within twice the single-view figure, which `pair-session` measures.
- **Narrow views:** with 4 views allowed on the laptop, a view can get very narrow. A view below
  WrOS's minimum size shows "Too narrow: widen this view or press Ctrl-D", never broken drawing.
  (My call, to replace the old "doesn't fit" refusal.)
- **Going back:** rc35 has no desk layouts, so it ignores the new files. rc36 reads its own
  pre-release `desk-pairs` files once, as a two-view layout, then writes the new format.
- **Help rule:** every key, menu row and view is in the help (`CLAUDE.md`). Topic 41 becomes "The
  graphical desk".
- **Platform-neutral layout:** the tree, its commands and what is saved live in Grimoire
  (`src/app/layout.rs`), not in sway code. `src/display/sway.rs` is only the Linux backend. The
  future Windows app reuses the model (`DESKTOP_APP_VISION.md`).

## Approaches considered

1. **Grimoire's layout tree drives sway (chosen).**
   - Grimoire holds the tree and tells sway what to do over IPC, as the pair does today.
   - It reads sway's tree back to confirm, and treats a mismatch as a failure it recovers from.
   - It keeps one source of truth that the terminal and the Windows app can share.
2. **Sway's tree is the truth.**
   - Grimoire would read the layout from sway and save that.
   - Simpler at first, but the terminal and the Windows app would have nothing to share.
   - A sway restart would lose the layout.
3. **The shared bar as a sway window, not layer-shell.**
   - A third tiled window, held to 16 px at the top.
   - It needs no new protocol crate. But sway can resize it or give it focus, Ctrl-D and tabs
     would hide it inconsistently, and menus can't drop over other views.
   - Option A as mocked up needs layer-shell, so this approach is rejected.

## Design

### Layout model (`src/app/layout.rs`, replacing `src/app/pair.rs`)

- **Node.** A node is a view leaf, or a container with an orientation and 2 to 4 children.
  - Orientation: left-right or top-bottom.
  - Each container keeps its share for each child in permille.
  - Each container also has a display mode: split, tabs or stack. With tabs or a stack it saves
    which child is showing, since the focused view may be in another container.
  - At most 4 leaves in the tree, and at most one container inside another.
- **Leaves.** A leaf is a `DeskView`. `DeskView` gains Help, Tutorial, Music, Second editor
  (F11), Project notes (Outline beside Write) and Pins.
  - Library, Review and Brain join when rc37 and rc38 add them; any `DeskView` is tileable.
  - A view appears at most once per desk. Write and Second editor are different views.
- **Saved state.** A desk is its tree, the focused leaf, and the open book's identity (the
  book hash the pair keeps today, so a Read view reopens its book). Each output holds its own
  desks, and a screen setup is its outputs, each with its desks and which desk shows. That is
  what tells Write and Help on one screen apart from the same views on two.
  - The record is keyed by project, then by screen setup: the sorted output names and sizes.
  - Slice 1 saves one output with one desk. Slices 4 and 5 add the rest without a version
    change. They also cap the number of screen setups kept, dropping the least recently used,
    so the record stays under its size limit.
  - Path: `data_dir/desk-layouts/<project-key>.json`, version 1, at most 16 KiB, written
    atomically.
  - Unreadable or invalid means a single Write view, and the file is left in place for a look.
- **Commands.**
  - Open a view beside, below or in place of the focused one; close a view.
  - Focus left, right, up or down; swap with a neighbour; equalise.
  - Set split, tabs or stack.
  - Move a view to the other screen; switch or move to desk 1 to 4.
  - Show or hide Music; toggle focus mode.
  - The two-view commands of today keep working as these commands applied to a pair.

### Sway backend (`src/display/sway.rs`, `src/display/desk.rs`)

- **One window per leaf.**
  - App ids: `wros.grimoire` for the first leaf and `wros.grimoire.view-N` for the others. The
    pair's companion id becomes `view-1`.
  - The kiosk config keeps its fullscreen rule for the first window, and the backend lifts it
    while a layout has more than one view, as the pair does now.
- **Reconciling.** Grimoire builds sway commands from the tree with `splith`, `splitv`,
  `layout tabbed` and `layout stacking`. Shares are set with `resize set`, then the result is
  checked with `GET_TREE`, per output and workspace.
  - This is done the bounded way it's done today: one-second IPC deadlines, at most 2 MB of
    reply.
  - A mismatch retries once, then falls back to the last confirmed layout.
- **Desks** map to sway workspaces, up to four on each output. Sway looks workspace names up across
  all outputs, so each name includes its output (such as `eDP-1:1`), and the desk keys pick the
  workspace of the focused output.
  - When an output is unplugged and the one that's left has no room for its desks, they go past
    the four-desk limit for a while: each keeps its layout and can be reached, but can't be saved
    as part of this screen setup. They return to their own output when it's plugged in again.
- **Music** lives in the scratchpad.
- **Floating boxes.** Find anything and catalogue search open in a floating window,
  `wros.grimoire.box`, centred on the focused output.
  - Closing the box returns focus to the view that opened it, without dropping a key.
  - A modal confirmation is never a floating window. It stays in the focused view, and every
    other window refuses keys and clicks, as `pair_modal()` does today.
- **Hidden windows** stop drawing and release buffers and pictures. Showing a window, or
  changing its size or layout, redraws it straight away. Wayland frame callbacks are one-shot,
  and a hidden window has none pending, so the redraw must not wait for one.
- **Sway restart or crash:** the session ends as today and recovery runs. On the next sign-in
  the saved layout comes back.

### Shared bar (`crates/wros-wayland`, `src/app/overlays/bar/`)

- **Surfaces.** One `zwlr_layer_shell_v1` surface on the top layer for each output, anchored to
  the top. Another for the two bottom bars, anchored to the bottom.
  - Each takes an exclusive zone, so sway tiles the views between them.
  - Dropdown menus and the status panels use an overlay-layer surface. Its keyboard
    interactivity is on-demand while it's open, and Esc or a click outside always releases it.
- **New dependency:** the `wayland-protocols-wlr` crate, at the version that matches
  `wayland-protocols` 0.32.
- **Ctrl-D:** the focused view goes fullscreen on its output, which covers the top layer there.
  Other screens keep their bars. *To verify on sway 1.12 that fullscreen covers the top layer;
  if not, Grimoire hides that output's bar surfaces in focus mode.*
- **Fallback:** if layer-shell isn't offered, each view draws its own bars as today. The text
  console always draws its own.

### Text console and Foot

- **Foot is dropped.** The session choice, its launcher path, settings, help and tests go. A
  writer whose saved session is Foot gets the graphical desk on the next sign-in, and the
  changelog says so. rc36 writes only session values rc35 already knows, so going back to
  rc35 still starts.
- **The text console** keeps one view at a time, Write's inner panes, and today's keys. It aims
  for most of the desk's features: Help, the tutorial, Music and every other new view open there
  as single views from the tiles and Find anything. Layout commands that need sway (splits,
  tabs, desks, monitors) are left out of its menus. Its saved layout is left untouched.
- **The console is also the fallback** when the graphical session can't start. The
  `console-lock` and `boot-unlock-login` VM tests keep covering it.

### Keys (my proposal, for the owner to correct)

| Keys | Action |
|---|---|
| Ctrl-Alt-Arrows | Move focus in that direction. Was: move the divider. |
| Ctrl-Alt-Shift-Arrows | Move the divider of the focused split in that direction. |
| Ctrl-Alt-S | Swap with the next view. Kept. |
| Ctrl-Alt-Tab | Focus the next view. Kept. |
| Ctrl-Alt-E | Equalise. |
| Ctrl-Alt-T | Cycle the focused split through split, tabs and stack. |
| Ctrl-Alt-M | Move the focused view to the other screen. |
| Super+Ctrl+1 to 4 | Switch to desk 1 to 4. |
| Super+Ctrl+Shift+1 to 4 | Move the focused view to desk 1 to 4. |
| Ctrl-Alt-P | Show or hide Music. |

Super+1 to 4 still open or focus Write, read, Outline and Study.

## Slices

Each slice is one PR into `development` with its own VM coverage. Each slice updates the help,
changelog and checklist.

| # | Slice | Depends on |
|---|---|---|
| 1 | Layout tree, N windows, reconciliation, directional focus, swap, equalise; replaces the pair | none |
| 2 | Shared bar (layer-shell), with the fallback | 1 for the tiles' state; its wros-wayland part can start at once |
| 3 | New views: Help, Tutorial, Music, and Write's inner panes as windows | 1 |
| 4 | Multiple monitors: screen-setup memory, move to the other screen, unplugging, Ctrl-D per screen | 1, 2 |
| 5 | Tabs, stacking, desks, music scratchpad, hidden windows releasing buffers | 1, 3 |
| 6 | Floating Find anything and catalogue search | 1, 2 |
| 7 | Drop the Foot session (launcher, settings, help, tests) | none; small, can go any time |

`pair-session` becomes `desk-session` and grows with each slice. Two-output VMs use QEMU's
second virtio-vga head, as `wayland-lock` does.

## Left to the builder

Internal names, the IPC command batching, how the reply buffer is reused, the narrow-view
message's wording within the help style, and test layout.
