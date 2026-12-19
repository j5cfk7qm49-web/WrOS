# Sway Window-Management Exploration across WrOS

- **Date:** 2026-12-10
- **Branch:** `neon/sway-exploration` (from `development` at `f9acc9a6`)
- **Status:** Exploratory report for owner decisions — **no choice here is final**, and no product code, Nix module, or test was changed.
- **Companion mock-ups:** [Real-size RC36 bar prototypes](../../mockups/rc36-bars/index.html) (`docs/mockups/rc36-bars/`)

## Evidence Legend

Every substantive claim in this document is tagged with one of three markers:

- **`[checked in code]`** — verified directly in the WrOS repository on `development` (`f9acc9a6`) or `rc36/vision`.
- **`[checked in sway 1.12 docs]`** — verified directly in the Sway 1.12 man-page sources (`sway(5)`, `sway-ipc(7)`, `sway-bar(5)`, `swaybar-protocol(7)`, `sway-output(5)`).
- **`[assumption]`** — engineering estimate, hardware projection, or unverified runtime behavior (for example, wlroots compositor-side memory overhead or HP Stream physical thermal behavior).

---

## 1. How WrOS Uses Sway Today

1. **Kiosk compositor configuration `[checked in code]`:** `nixos/modules/sway.nix` defines a minimal base config (`/etc/wros/sway-base.conf`) with `xwayland disable`, `swaynag_command false`, `default_border none`, `floating_modifier none`, `focus_follows_mouse no`, `bar { mode invisible }`, and zero keybindings. Three separate configs include it:
   - `sway-writing.conf` — fullscreens `[app_id="wros.grimoire"]`, starts `swayidle` (screen off at 300 s; on an installed system also a supervised lock at 600 s and a lock before sleep. A live USB session turns idle locking off in `nixos/modules/live.nix`, and `nixos/modules/sway.nix` then omits both lock commands, so it only turns the screen off), starts night-light/auto-brightness, and runs `grimoire` (or `foot --app-id=wros.grimoire … grimoire` when `WROS_SESSION=foot`). When the writing client exits, it cleans up night-light and calls `swaymsg exit`.
   - `sway-greeter.conf` — fullscreens `[app_id="wros.greeter"]`, resets gamma, runs `wros-greeter`, then exits sway.
   - `sway-installer.conf` — fullscreens `[app_id="wros.installer"]`, runs `wros-installer`, writes its exit code, then exits sway.
2. **Single-process multi-window client `[checked in code]`:** In native Wayland mode, Grimoire runs as **one OS process** holding a `SurfaceTable` (`crates/wros-wayland/src/surface.rs`). Today it opens at most two `xdg_toplevel` surfaces: primary (`wros.grimoire`) and companion (`wros.grimoire.companion`), driven by `src/display/desk.rs`.
3. **Bounded i3-IPC transactions `[checked in code]`:** `src/display/sway.rs` talks to `$SWAYSOCK` using a 1-second deadline, nonblocking connect, `SO_PEERCRED` UID verification, and a 2 MiB reply cap. It uses only two IPC message types — `GET_TREE` (4) and `COMMAND` (0) — and emits commands strictly by verified numeric `[con_id=<id>]` selectors (`layout splith|splitv`, `swap container with con_id`, `resize set width|height <n> px`, `focus`, `fullscreen enable|disable`), matching only nodes whose `pid` equals Grimoire's own PID.
4. **Two-view pair state `[checked in code]`:** `src/app/pair.rs` stores `Pair { views: [DeskView; 2], orientation, ratio (permille 1..999), focus, book }`. Minimum tile dimensions are `34 × 8 = 272 px` wide and `10 × 16 = 160 px` tall (`Pair::fits`). State persists per project in `data_dir()/desk-pairs/<project_id_or_sha256>.json` (atomic write, 1,024-byte read cap).
5. **Bars today `[checked in code]`:** In `src/display/desk.rs:345-377` and `src/ui.rs:107-180`, both primary and companion windows call `draw_surface(..., compact=true, fullscreen=false)`. The `compact` flag hides Write's left outline/scenery column and commonplace side outline, **but both views still draw all three bars** (`TopBar` 16 px, `InfoBar` 16 px, `ProgressBar` 16 px). On 1366×768 in a 60:40 left-right split, the 68-column right pane clips `Help` from `TopBar`; in a 50:50 top-bottom split, duplicated bars consume 6 rows (96 px, 12.5% of screen height). See [the bar prototypes](../../mockups/rc36-bars/index.html).
6. **Terminal session `[checked in code]`:** On the Linux console and in Foot (`SWAYSOCK` absent or non-Wayland backend), `app.pair.available` is `false`. Grimoire keeps its single-view layout, `Outline beside Write`, `F11` secondary editable pane, and `v` read-only beside view (`assets/help/28-wros.md`, `assets/help/41-side-by-side-views.md`).
7. **Desktop app constraint `[checked in code]`:** `docs/DESKTOP_APP_VISION.md` (on `rc36/vision`) requires that the future standalone Windows/macOS/Linux desktop application **must not depend on Sway**, while sharing WrOS's writing, Brain, reading, sync, and layout concepts.

---

## 2. Memory and CPU Budget on the HP Stream (2 GB RAM)

All figures below are **estimates derived from the current code** (`crates/wros-wayland/src/shm.rs`, `crates/wros-wayland/src/surface.rs`, `crates/wros-graphics/src/unifont.rs`) combined with compositor assumptions:

- **Per-window allocations inside Grimoire `[checked in code]`:** Each `SurfaceSlot` owns:
  1. `raster: Pixels` — RGB24 pixmap (`3 bytes/px` for `cols*8 × rows*16`).
  2. Double-buffered `wl_shm` pool (`BUFFER_COUNT = 2`, `WL_SHM_FORMAT_XRGB8888`, `4 bytes/px` × `scale²`) = `8 bytes/px` at 1× scale.
  3. One ratatui `Terminal` holding two cell `Buffer`s (`2 × cols × rows` cells; roughly 40–64 bytes/cell including `String` symbol storage `[assumption]`).
  4. Optional EPUB/PDF image placements (`Vec<Placement>` in `SurfaceSlot`).
- **Compositor-side cost `[assumption]`:** Sway/wlroots holds a GPU/SHM texture per mapped surface (~`4 bytes/px` at 1× scale) plus tree node metadata (negligible, a few KB).
- **Single-screen tiling (1366×768, 1× scale) `[assumption from code constants]`:** Because tiled windows partition the 1,049,088-pixel screen, **the sum of all tiled window areas equals one screen** regardless of whether 2, 3, or 4 views are tiled:
  - Grimoire `Pixels` + 2× `wl_shm`: `1,049,088 × 11 B ≈ 11.5 MB` total across all tiled windows combined.
  - Ratatui double buffers (170×48 = 8,160 cells): `~0.7–1.0 MB` total.
  - Sway/wlroots surface textures: `~4.2 MB` total.
  - **Net marginal RAM for a 3rd or 4th *tiled* window on the same 1366×768 screen:** `< 1 MB` (only `SurfaceSlot` struct, per-window `wl_shm` pool overhead, and alignment slack), because all windows share one Grimoire process, one Unifont atlas, and one `App` state `[checked in code]` `[assumption]`.
- **Hidden / tabbed / stacked / multi-workspace windows `[assumption from code constants]`:** Unlike tiled splits, every hidden window in a tabbed/stacked container or inactive workspace still keeps its full-output `Pixels` + 2× `wl_shm` buffers allocated unless Grimoire explicitly releases buffers when unmapped/occluded:
  - Per extra full-screen window at 1366×768 (1×): `~11.5 MB` in Grimoire + `~4.2 MB` in sway ≈ **`~16 MB` per hidden window**.
  - Per extra full-screen window at 1920×1080 (1×): `2,073,600 × (11 + 4) B` ≈ **`~31 MB` per hidden window**.
  - At 2× HiDPI scaling on an external monitor: `wl_shm` quadruples (`4×`), pushing one 1080p logical surface at 2× to `~115 MB` `[assumption from code constants]`.
- **CPU cost `[checked in code]` `[assumption]`:** In `src/display/desk.rs:345-377`, `Desk::draw` redraws **both** windows on every frame tick. `blit_pixels_xrgb8888` (`shm.rs:55-94`) clears and copies every pixel in software on the CPU (`1.05M` pixels per screen). On the HP Stream's dual-core Celeron (Gemini Lake), redrawing 3–4 visible tiled windows every tick still touches ~1 screen's worth of pixels total, **but** redrawing hidden tabbed/stacked/off-workspace windows would multiply CPU blit work linearly unless Grimoire tracks per-window damage and skips occluded windows (`wl_surface.frame` throttling) `[assumption]`.

---

## 3. Broader Sway Window-Management Capabilities

### 3.1 More than two views

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** Sway's container tree has no two-window limit (`sway(5)`). Any number of `xdg_toplevel` windows from the same process can coexist in a workspace, each identified by its unique `con_id` in `GET_TREE` (`sway-ipc(7)`).
- **What WrOS would need:**
  - *App-level command:* Generalize `Pair` (`src/app/pair.rs`) to a `DeskLayout` tree (capped at 3 or 4 views on 1366×768 given the `272×160 px` minimum `[checked in code]`: at 1366×768, at most 5 columns × 4 rows theoretically fit, but usable writing/reading fits 2–3 panes). Commands: `Open view in split…`, `Close this view`, `Solo this view`.
  - *Menu row & key:* `View › Open beside…` (or `Split with…`), `View › Close this view` (`Ctrl+Alt+W` — check shortcut reservations in `src/app/wros/shortcuts.rs`).
  - *Terminal representation:* Single visible view with instant view switching (`Esc`/tiles/`Ctrl-K`), plus existing `F11` secondary editor and `Outline beside Write`; extra views stay open in memory and reachable by `Ctrl-K` or tiles without losing scroll/cursor.
  - *Per-project persistence:* Version 2 schema in `data_dir()/desk-pairs/<id>.json` (raising the 1,024-byte cap to e.g. 4–8 KB `[checked in code]`) storing a small layout tree of `{orientation, ratios, children: [View | Split]}` + focused view + open book hash. The version 1 reader in `src/app/pair.rs` rejects any other version, and the old binary's next pair change writes version 1 to the same path, replacing the version 2 layout. Reading v1 in the new binary is therefore not enough for Go-back. Plan either a v1-compatible representation or separate v2 storage (a different file name) that the old binary cannot overwrite.
  - *Isolation (lock/sign-in/installer):* Unchanged — `wros-wayland-locker` covers all outputs via `ext-session-lock-v1`; greeter and installer run in separate sway instances (`sway-greeter.conf`, `sway-installer.conf`) `[checked in code]`.
- **Risks:**
  - *Memory/CPU:* Low marginal RAM (`< 1 MB`) if tiled on one 1366×768 output; `~16 MB` per extra full-size hidden window `[assumption]`.
  - *Focus & modals:* `app.pair_modal()` currently blocks input to the other tile (`src/display/desk.rs:445`) `[checked in code]`; with 3–4 tiles, modal dim/scrim needs to clearly show which tile owns the modal.
  - *Sway restarts & saves:* Single `App` process owns all dirty buffers and autosave; if sway dies, `grimoire` receives Wayland disconnect, must flush/save dirty files cleanly on exit (`src/main.rs`), and the layout file restores on next start `[checked in code]` `[assumption]`.

### 3.2 Splits within a split (nested containers)

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** `split vertical|v|horizontal|h|none|n|toggle|t` (`sway(5)`) splits the focused container into a nested child container; `layout splith|splitv` sets the parent container's axis; `focus parent` / `focus child` navigates nesting levels. `GET_TREE` (`sway-ipc(7)`) exposes the exact nested `nodes` hierarchy.
- **What WrOS would need:**
  - *App-level command:* `Split right with <view>`, `Split below with <view>` (acting on the currently focused tile, creating a nested binary split).
  - *Menu row & key:* `View › Split focused view left-right…`, `View › Split focused view top-bottom…` (no mandatory global key; optional `Ctrl+Alt+H` / `Ctrl+Alt+V`).
  - *Terminal representation:* Flat view list in `Ctrl-K` / tiles; nested layout is preserved in the project JSON untouched when opening the project in console mode so graphical layout isn't clobbered `[assumption]`.
  - *Per-project persistence:* Recursive binary tree node in layout JSON (depth capped at 2 on 1366×768, e.g. Write on left 60%, Read over Outline on right 40%).
  - *Isolation:* Unaffected (`sway-writing.conf` only).
- **Risks:** Tree drift if sway auto-flattens a 1-child container when a view closes (`sway(5)` automatically collapses redundant single-child split containers `[checked in sway 1.12 docs]`). `src/display/sway.rs` currently assumes a flat 2-child `siblings()` parent `[checked in code]` and would need recursive tree reconciliation.

### 3.3 Resizing

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** `resize shrink|grow up|right|down|left|width|height [<amount> [px|ppt]]` and `resize set [width] <w> [px|ppt] [height] <h> [px|ppt]` (`sway(5)`). Pointer drag on container borders also exists in sway when `floating_modifier` or borders are enabled, though WrOS currently sets `default_border none` and draws its own 1-cell divider grip (`src/display/desk.rs:489-571`, `src/ui.rs:57-74`) `[checked in code]`.
- **What WrOS would need:**
  - *App-level command:* Extend `Command::Move(Direction)` and `Command::Preset(ratio)` to act on the focused container's nearest ancestor split matching that axis (`Horizontal` for Left/Right, `Vertical` for Up/Down), plus `Equalize splits`.
  - *Menu row & key:* Keep `Ctrl+Alt+Left/Right/Up/Down` and `50:50 / 60:40 / 70:30` presets in `View`; add `View › Equalize views`.
  - *Terminal representation:* Existing `<` / `>` for secondary pane proportion and `+` / `-` for outline width (`assets/help/28-wros.md`) `[checked in code]`.
  - *Per-project persistence:* Store permille `ratio` on each split node in the layout tree.
  - *Isolation:* Unaffected.
- **Risks:** Pointer divider drag (`desk.rs:489-571`) currently hardcodes dragging only on the primary window's trailing edge `[checked in code]`. With nested splits, either every non-last tile draws a trailing grip on its split boundary, or WrOS enables 2–4 px sway borders for drag (which changes WrOS's borderless aesthetic).

### 3.4 Swapping

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** `swap container with id|con_id|mark <arg>` (`sway(5)`), already used in `src/display/sway.rs:266` `[checked in code]`, plus `move left|right|up|down` to relocate a container across split boundaries.
- **What WrOS would need:**
  - *App-level command:* `SwapWith(Direction)` (swap focused tile with its directional neighbor) and `RotateViews` (cycle views through existing slots while keeping ratios).
  - *Menu row & key:* Keep `View › Swap sides` (`Ctrl+Alt+S`, swapping with the other pane in a pair or cycling in 3+ views), add `View › Swap with left/right/up/down`.
  - *Terminal representation:* No-op in single-view console; in `F11` dual-editor, optional swap of primary/secondary document.
  - *Per-project persistence:* Layout tree stores which `DeskView` occupies each leaf slot; swap updates the leaf assignment and saves on confirmation.
  - *Isolation:* Unaffected.
- **Risks:** `swap container with con_id` preserves container geometry (`sway(5)`) `[checked in sway 1.12 docs]`; Grimoire must keep `app_id` / `WindowId` → `DeskView` mapping consistent so pointer/keyboard events after a swap route to the right view (`src/display/desk.rs:412-413`) `[checked in code]`.

### 3.5 Focus movement

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** `focus up|right|down|left`, `focus prev|next [sibling]`, `focus child`, `focus parent`, `focus output <name|direction>`, plus `[con_id=<id>] focus` (`sway(5)`), and `SUBSCRIBE` to `window` events (`change: "focus"`) (`sway-ipc(7)`).
- **What WrOS would need:**
  - *App-level command:* `FocusDirection(Direction)` in addition to `Command::Other` (`Ctrl+Alt+Tab`) and `Super+1..4` view tiles.
  - *Menu row & key:* Keep `Ctrl+Alt+Tab` (`Focus next view`) and `Super+1..4`; optionally add `Ctrl+Alt+Shift+Arrows` or `Super+Arrows` (note: `Ctrl+Alt+Arrows` is already bound to moving the divider `[checked in code]`).
  - *Terminal representation:* `Super+1..4` does not reach the Linux console (`assets/help/28-wros.md:200`) `[checked in code]`; `Tab` switches internal panes (`F11` / outline) and `Esc` / `Ctrl-K` switches views.
  - *Per-project persistence:* Save focused `DeskView` (or leaf ID) per project.
  - *Isolation:* `focus_follows_mouse no` (`nixos/modules/sway.nix:10`) `[checked in code]` prevents accidental focus jumps; lock screen grabs the Wayland seat exclusively via `ext-session-lock-v1`.
- **Risks:** Race between Sway's `wl_keyboard.enter` and Grimoire's IPC `focus` command — already solved in `desk.rs:574-589` by only changing saved focus on explicit writer key/click input `[checked in code]`. With `SUBSCRIBE` (`window`), Grimoire should still treat writer input + confirmed IPC as authoritative so transient mapping focus never steals edits.

### 3.6 Tabs and stacking

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** `layout tabbed` and `layout stacking` (`sway(5)`), which draw Sway's own titlebars across the top of a tabbed or stacked container (styled via `client.focused`, `client.focused_inactive`, `client.unfocused`, `font`, `titlebar_padding`). `focus prev|next sibling` or clicking a tab switches the visible window.
- **What WrOS would need:**
  - *App-level command:* `SetContainerLayout(SplitH | SplitV | Tabbed | Stacked)` and `NextTab` / `PrevTab`.
  - *Menu row & key:* `View › Tabbed views`, `View › Stacked views`, `View › Next tab` (`Ctrl+Alt+PageDown` / `PageUp`).
  - *Terminal representation:* Switching views with tiles or `Ctrl-K` is already conceptually a full-screen tab strip!
  - *Per-project persistence:* Store container layout mode (`splith | splitv | tabbed | stacking`) in the project layout tree.
  - *Isolation:* Unaffected (`sway-writing.conf` only); however, enabling sway titlebars globally would conflict with `default_border none`, so titlebars would need to be restricted to tabbed/stacked containers or drawn by WrOS itself.
- **Risks:**
  - *Memory/CPU on HP Stream:* Every background tab in a sway `tabbed` container is a mapped `xdg_toplevel` holding `~16 MB` (1366×768) or `~31 MB` (1080p) `[assumption from code constants]`. Three background tabs on 1080p would add `~93 MB` for views the writer isn't even looking at.
  - *Visual clash:* Sway's native Pango titlebars do not match WrOS's Unifont bevelled-tile look unless carefully themed, and they reintroduce a second strip of chrome alongside WrOS's bars (see Deliverable A).

### 3.7 Workspaces

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** `workspace [number] <[num:]name>`, `workspace prev|next|back_and_forth`, `move container to workspace <name>`, and `GET_WORKSPACES` (1) + `workspace` IPC events (`sway(5)`, `sway-ipc(7)`).
- **What WrOS would need:**
  - *App-level command:* Map WrOS's existing **Workspaces** (`Drafting`, `Planning`, `Research`, `Revision`, `Focus`, plus custom layouts — `assets/help/28-wros.md:41-43` `[checked in code]`) either to Sway workspaces (`workspace 1:Drafting`, `2:Planning`, …) OR keep them as Grimoire layout presets that rearrange containers on workspace 1.
  - *Menu row & key:* Existing `View › Workspaces…` and `Ctrl-K`.
  - *Terminal representation:* Grimoire's existing `Workspaces…` already works identically in terminal and graphical modes `[checked in code]`.
  - *Per-project persistence:* Already persisted in Grimoire's workspace state; mapping to Sway workspaces would also require storing workspace-to-output assignments.
  - *Isolation:* Unaffected, except `wros-wayland-locker` locks the entire session across all workspaces.
- **Risks:**
  - *Conceptual collision:* WrOS already has a writer-facing concept called **Workspaces** (saved document + pane + pin presets) `[checked in code]`. Exposing a *second* Sway-level "workspace" concept would confuse writers unless they are unified.
  - *Memory on HP Stream:* Keeping 4–5 Sway workspaces populated with separate full-screen `xdg_toplevel` windows would hold `~64–80 MB` at 1366×768 (or `~125–155 MB` at 1080p) of idle SHM buffers `[assumption from code constants]`, whereas switching Grimoire's in-app Workspaces on a single Sway workspace costs `0 MB` extra!

### 3.8 Multiple monitors

- **What Sway 1.12 offers `[checked in sway 1.12 docs]`:** Full multi-output management via `sway-output(5)` (`output <name> enable|disable|pos|mode|scale|transform|power`), `workspace <w> output <name>`, `move container to output <name|direction>`, `focus output <name|direction>`, `GET_OUTPUTS` (3), and `output` IPC events (`sway-ipc(7)`).
- **What WrOS would need:**
  - *App-level command:* `MoveViewToOtherDisplay`, `FocusOtherDisplay`, `DisplayLayout` (mirror vs. extend, side left/right/above).
  - *Menu row & key:* `View › Move view to other display`, `View › Focus other display`, plus display arrangement under `Settings › System › Display`.
  - *Terminal representation:* Linux console mirrors or uses the primary framebuffer; no multi-monitor tiling. All views remain accessible on the single screen via tiles/`Ctrl-K`.
  - *Per-project persistence:* Save per-display layout **keyed by display topology** (e.g., single-display vs. dual-display, matching `docs/DESKTOP_APP_VISION.md`: never force a large-screen layout onto a smaller screen `[checked in code]`).
  - *Isolation:*
    - `wros-outputs-on` (`nixos/scripts/wros-outputs-on`) already iterates all outputs from `GET_OUTPUTS` and wakes each by name `[checked in code]`.
    - `wros-wayland-locker` (`crates/wros-wayland/src/lock.rs`) binds `wl_output` dynamically and creates an `ext_session_lock_surface_v1` per output (including hot-plugged monitors while locked, `assets/help/28-wros.md:172-174`) `[checked in code]`.
    - `sway-greeter.conf` and `sway-installer.conf` currently fullscreen one window on the focused output; on multi-monitor, the second output would show blank black unless greeter/installer explicitly blank or cover secondary outputs `[assumption]`.
- **Risks:**
  - *HiDPI / mixed scale:* `SurfaceSlot` already tracks per-window integer `scale` (`crates/wros-wayland/src/surface.rs:22,69-71`) `[checked in code]`, which is a head start. However, today the latest `wl_output` scale event is applied to every window (`crates/wros-wayland/src/client.rs:962-970`), so mixed-scale displays do not yet scale each window independently. The proposed work must assign each window the scale of the output it is on. Also, `src/display/sway.rs` divides logical pixels by `scale` in `desk.rs:162,433` and must use each output's own scale and logical `rect` from `GET_OUTPUTS`.
  - *Hot-unplug:* When an external monitor is unplugged, Sway moves its workspaces/windows back to the laptop panel (`sway-output(5)` `[checked in sway 1.12 docs]`). Grimoire must detect the `Resized` / `output` event and gracefully collapse back to the laptop's single-screen layout without losing unsaved work or stranding a modal off-screen.
  - *RAM on HP Stream:* A 1366×768 laptop + 1920×1080 external monitor (1× scale) uses `~11.5 MB + ~22.8 MB = ~34.3 MB` in Grimoire pixel buffers (+ `~12.5 MB` in sway) — well within 2 GB RAM, **unless** a 4K monitor at 2× scale is plugged in (`~100+ MB` per surface; `lock.rs:36` already caps `OUTPUT_PIXEL_BUDGET = 24_000_000` `[checked in code]`).

---

## 4. Whole-WrOS Audit: Could Sway Manage Each Part?

Per the owner's 2026-12-10 addendum, this section evaluates **every part of WrOS** — views, boxes/overlays, bars/focus/messages, system surfaces, and multiple monitors — asking what Sway would do, what Grimoire still owns, what the terminal does instead, and the concrete risks.

### 4.1 Views

| WrOS part | What Sway would do | What Grimoire still owns | What the terminal does instead | Risks |
|---|---|---|---|---|
| **Write** (`DeskView::Write`, plus `F11` secondary editor, left outline, pins sidebar, `Outline beside Write`, `v` beside) `[checked in code]` | Manage Write as a tiled `xdg_toplevel` window. Optionally, `F11` secondary editor or `Outline beside Write` could become sibling Sway tiles rather than internal ratatui splits. | Single-writer canonical file ownership (`assets/help/28-wros.md:49`), undo/redo, autosave, history, conflict/recovery, shared clipboard/dictionary, inline `F11`/pins/outline splits for terminal and future desktop app. | Full `Write` with internal ratatui splits (`F11` stacks at 80×24, side-by-side when wide; `Outline beside Write`; pins sidebar; `v` beside) `[checked in code]`. | Splitting `F11` into a second Sway window duplicates layout code that Grimoire must keep anyway for terminal + Windows desktop app. Keeping `Write` as one Sway window (or making `F11` optional) avoids splitting editor state. |
| **read — EPUB now, RC37 PDF page view next** (`DeskView::Read`, `wros-epub-picture`) `[checked in code]` | **High-value Sway tile** (primary or companion, or dedicated 2nd monitor). For RC37 PDF, a tiled Sway window gives the PDF page its own independent aspect ratio, pixel buffer, and scale factor. | EPUB/PDF parsing, `wros-epub-picture` / PDF raster worker, local reading position, bookmarks, highlights, Brain links, citation preview, `Quote into draft`. | Text-only EPUB reading with image alt-text (`rc36/vision:docs/ROADMAP.md`) and extracted/reflowed PDF text in RC37 `[checked in code]`. | Picture compositing (`SurfaceSlot.images`, `frame_pictures`) is already per-window `[checked in code]`; must retire pictures when occluded/hidden (`desk.rs:287`) to save RAM on HP Stream. |
| **Outline** (`DeskView::Outline`) `[checked in code]` | Tiled Sway window (e.g., beside Write or stacked in a right-hand nested split with `read`). | Project/commonplace tree state, folding, drag/reorder, scene links, search. | Full-screen `Outline` view or `Outline beside Write` internal split `[checked in code]`. | Low risk; pure text cells, negligible extra RAM when tiled. |
| **Study** (`DeskView::Study`) `[checked in code]` | Tiled Sway window (e.g., Study cards beside `read` or `Brain` notes). | FSRS scheduling (`fsrs`), card state, due counts (which light the `S` tile), keyboard grading. | Full-screen `Study` view reachable via `S` tile / `Ctrl-K`. | Low risk; pure text cells. |
| **Brain** (RC38 outliner, types, fields, graph/backlinks; currently `commonplace`) `[checked in code]` | **Very high-value Sway tile** (Write \| Brain, read \| Brain, or 3-way Write \| read \| Brain on 1080p / dual monitors). | Loro/SQLite (or RC38 chosen store), node identity, links/backlinks, types/fields, conflict recovery, Drive sync. | Full-screen Brain outliner and keyboard link/search flows (`ROADMAP.md` RC38) `[checked in code]`. | Live edits in Brain while Write or read is open must share one `App` store so backlinks and highlights update immediately without file-lock contention. |
| **Library** (RC37/38 book shelf, Drive drop folder, metadata/import review) `[checked in code]` | Tiled Sway window (or temporary paired pane beside `read` / `Brain` when organizing books). | Book shelf index, duplicate detection, metadata lookup, readable renaming, offline/selective download state. | Full-screen Library list (`Books` / `Shelf` overlay or view). | Import review is modal-like; if tiled, must prevent modifying a book currently open in `read` without coordinating state. |
| **Review** (`Overlay::ReviewNotes` / RC38 Review) `[checked in code]` | Tiled Sway window (e.g., Review notes beside Write during revision). | Review annotations, manuscript anchor resolution, status tracking. | Full-screen Review overlay/view (`Tools › Review` / `Ctrl-K`). | Anchors must stay synchronized if Write edits the scene in a sibling window. |
| **Settings** (`Overlay::Deck(wros::Page)`) `[checked in code]` | Either a **floating Sway window** (centered, fixed size) or stay an in-window full-pane view. Tiling Settings beside Write is rarely needed except when previewing Night light / Themes. | All 5 settings groups, background system workers (Wi-Fi, updates, timezone, firmware, backups), 15 s Keep/Cancel previews. | Full-screen overlay over the current view (`Esc` returns to writing) `[checked in code]`. | **Risk:** A floating Sway window for Settings could lose focus or be left open behind a tiled view, leaving a 15 s keyboard/display preview unattended. Keeping Settings modal or single-instance avoids stranded previews. |
| **Interactive tutorial** (`wros/lessons.rs`, 50 lessons + `Tutorial-1` demo project) `[checked in code]` | **High-value floating or side-tiled Sway window** (lesson instructions stay visible beside the live demo project while the writer performs the real action!). | 50-lesson state machine, real app-event verification (`assets/help/28-wros.md:185`), safe demo project creation/switching. | Full-screen tutorial list that launches into the feature and returns via `Esc` `[checked in code]`. | Must never intercept the lesson's target keystrokes; keeping focus on the demo Write window while tutorial sits in a companion tile solves a real UX friction. |
| **Music pane** (`music_view.rs`, `overlays/player.rs`, visualizer) `[checked in code]` | Optional **scratchpad or small floating Sway window** (`move scratchpad` / `scratchpad show` `[checked in sway 1.12 docs]`), toggled on demand without disturbing the writing split. | `mpv`/local/YouTube Music playback workers, queue, low-power mode disabling visualizer (`assets/help/28-wros.md:142`). | Overlay / sidebar music controls (`Tools › Music`) + lower ProgressBar track marquee `[checked in code]`. | Visualizer redraws increase CPU/battery use on HP Stream; scratchpad must pause visualizer when hidden (`low_power` / occluded check). |

### 4.2 Boxes and Overlays

| WrOS part | What Sway would do | What Grimoire still owns | What the terminal does instead | Risks |
|---|---|---|---|---|
| **Find anything (`Ctrl-K`)** (`Overlay::Palette`) `[checked in code]` | Could be a **centered floating Sway window** (or `zwlr_layer_shell_v1` overlay) so it spans across split tiles instead of being cramped inside a narrow 68-col tile. | Fuzzy search across actions, documents, books, panels, and execution dispatch. | Centered modal box inside the terminal frame. | **Focus risk:** In Sway, a floating window receives its own `wl_keyboard.enter`; dismissing it must reliably return focus to the exact previously focused tile without dropping the next keystroke. |
| **Menus (`Esc`, `F10`, mouse)** (`Overlay::Bar`) `[checked in code]` | Tied to Deliverable A: in Option A (shared layer-shell bar), dropdowns need a layer-shell popup/overlay surface so they don't clip at tile edges; in Option B, menus stay inside the focused tile; in Option C (Swaybar), menus become a floating Grimoire overlay. | Menu structure (`bar_rows`), dynamic enable/dim rules, mnemonics, Tools side groups, status-line descriptions. | Top bar + in-frame dropdowns (`src/app/overlays/bar/dropdown.rs`). | Wayland layer-shell keyboard interactivity (`ON_DEMAND` vs `EXCLUSIVE`) is subtle; an unhandled `Esc` or outside click must always release grab so the writer is never trapped. |
| **Wi-Fi, sound, battery, clock panels** (`Overlay::Widget`, `bar/panel.rs`) `[checked in code]` | Anchored floating popup or layer-shell overlay above the clicked keycap (Option A/C), or in-tile overlay (Option B). | NetworkManager/audio/battery/night-light/calendar data & controls, `Esc` / click-outside dismissal. | In-frame anchored panel above the bottom bar keycap `[checked in code]`. | Clicking outside a floating Wayland window does not automatically dismiss it unless Grimoire listens for `FocusLost` across windows. |
| **Confirmations** (Sleep, Restart, Shut down, `DeleteBook`, save/quit conflicts) `[checked in code]` | **Keep strictly modal** (either in-window modal with `pair_modal()` blocking all other tiles, or a Sway floating modal that blocks background input in `App`). | Save-before-power guard, typed-name confirmation for `DeleteBook`, conflict resolution. | Centered modal dialog blocking editor input. | **High safety risk:** If Sway lets the user focus another tile while a destructive confirmation or save-failure dialog is open, edits could race with shutdown or deletion. `App` must enforce modal lock regardless of Sway focus. |
| **Quote into draft preview** (`app/read/epub.rs`) `[checked in code]` | Either stay in the `read` tile or float centered between `read` and `Write` so the writer sees both source passage and insertion point. | Text selection, citation formatting (source page-list / chapter), editable citation preview, insertion into active Write buffer. | Modal preview box inside `read` view. | Low risk if `pair_modal()` stays active during preview so the target cursor in `Write` doesn't move mid-insert. |
| **Catalogue search** (`catalogue`) `[checked in code]` | Could become a tiled or floating window instead of blocking the other view (`assets/help/41-side-by-side-views.md:14` currently says "Close a catalogue search to use the other view again" `[checked in code]`). | Crossref / OpenLibrary / webpage fetch, citation entry creation, offline error handling. | Modal overlay inside current view. | Network latency is async; making it non-blocking only requires separating its overlay state from `pair_modal()`. |
| **Help (`F1`)** (`overlays/help.rs`) `[checked in code]` | **High-value Sway tile or floating/scratchpad window** — writers can read help topics *while* trying the shortcut in Write, without closing Help! | Offline help corpus (`assets/help/*.md`), full-text search, keyboard reference. | Full-screen modal overlay (`Esc` returns to writing) `[checked in code]`. | Very low risk; read-only text buffer, tiny memory footprint when tiled. |

### 4.3 Bars, Messages/Notifications, and Focus Mode

| WrOS part | What Sway would do | What Grimoire still owns | What the terminal does instead | Risks |
|---|---|---|---|---|
| **The bars** (TopBar, InfoBar, ProgressBar) | See [Deliverable A](../../mockups/rc36-bars/index.html): **A** = shared `zwlr_layer_shell_v1` WrOS bars; **B** = per-view bars inside each Sway tile (today); **C** = `swaybar` (`sway-bar(5)`, `swaybar-protocol(7)`) + views draw no bars. | Bar state (W r O S active/paired/due, save/backup marks, word counts, gauges, menus, keycap panels). | Grimoire's single-view TopBar + InfoBar + ProgressBar `[checked in code]`. | Option A adds layer-shell complexity; Option B duplicates 96 px of chrome in top-bottom splits and clips `Help` at 68 cols; Option C loses menu bar, InfoBar, ProgressBar, and keyboard bar traversal unless re-homed. |
| **Messages & notifications** (`app.msg`, battery warnings, `focus_warning`) `[checked in code]` | In Option A/B, stays in the ProgressBar (or 1-row `focus_warning` in focus mode). In Option C, would need either a Swaybar status block (poor for long/italic messages) or a small non-focus-stealing `zwlr_layer_shell_v1` toast (`KEYBOARD_INTERACTIVITY_NONE`). | Message priority (`ProgressBar::from_app`: battery warning > bar description > `app.msg` > playing track `[checked in code]`), save-failure / conflict warnings. | Lower ProgressBar line (`src/app/overlays/bar/progress.rs`) and 1-row `focus_warning`. | **Never** let a notification steal keyboard focus from Write. Sway itself has no notification daemon (`swaynag_command false` `[checked in code]`). |
| **Focus mode (`Ctrl-D`)** (`Mode::Focus`, `app.focus_mode`) `[checked in code]` | `fullscreen enable` on the focused container (`sway(5)`), already used in `src/display/sway.rs:246` `[checked in code]`. On multiple monitors, `fullscreen enable` covers one output while `fullscreen enable global` spans all outputs (`sway(5)` `[checked in sway 1.12 docs]`). | Hiding bars/outline/scenery/music, keeping 1-row `focus_warning` on save failure/conflict/low battery, preserving underlying split layout for `Ctrl-D` exit. | Hides bars, outline, scenery, secondary pane, and music; keeps prose + 1-row `focus_warning` `[checked in code]`. | On multi-monitor, `fullscreen enable` leaves the second monitor visible (which may be desirable for a reference book or distracting — owner decision!). |

### 4.4 System and Lifecycle Surfaces

| WrOS part | What Sway would do | What Grimoire still owns | What the terminal does instead | Risks |
|---|---|---|---|---|
| **Sign-in (the greeter)** (`wros-greeter`, `wros-greeter-session`, `sway-greeter.conf`) `[checked in code]` | **Keep strictly isolated in its own ephemeral kiosk Sway** (`_greetd` user on `tty1`, `for_window [app_id="wros.greeter"] fullscreen enable`, zero bindings, exits when `wros-greeter` finishes `[checked in code]`). Do **not** share a compositor or IPC socket with the writing session. | N/A (separate `wros-greeter` binary, sharing `wros-shell` theme/tiles). | Console `wros-greeter` directly on `tty1` (automatic fallback on 15 s sway startup timeout `[checked in code]`). | **Critical security boundary:** Merging greeter and writing sway would violate privilege separation (`_greetd` vs writer UID) and risk leaking session state across logins. |
| **Lock screen** (`wros-session-lock`, `wros-wayland-locker`, `ext-session-lock-v1`) `[checked in code]` | **Keep strictly on `ext-session-lock-v1`** (never a regular Sway tiled/floating window!). Sway's `ext-session-lock-v1` implementation blanks all outputs (including newly plugged monitors), blocks all other surfaces from receiving input, and prevents any IPC window manipulation from uncovering the desk `[checked in code]` `[checked in sway 1.12 docs]`. | Grimoire saves manuscripts before invoking `wros-session-lock` and drops stray pre-lock keys (`assets/help/28-wros.md:203`) `[checked in code]`. | Separate console lock (`vlock` / text lock screen on console session `[checked in code]`). | **Critical security boundary:** A regular Sway window can be uncovered by IPC, focus changes, or new outputs. `ext-session-lock-v1` + the Python supervisor (`wros-session-lock`) with 3-retry fallback to sign-in must stay untouched. |
| **Installer** (`wros-install-session`, `wros-installer`, `sway-installer.conf`) `[checked in code]` | **Keep strictly isolated in its own Sway on `tty7`** under locked `_wros-installer` user (`wros-install-session` verifies caller `/proc/<ppid>/exe`, UID 1000, live markers, and nonce-bound completion proof `[checked in code]`). Never run inside the live user's Sway. | Live Grimoire only triggers `Power › Install WrOS to disk…` and hands off to the root supervisor. | Text/console installer on `tty7` if Wayland unavailable. | **Critical security boundary:** Running the installer inside the writer's Sway would let unprivileged session processes inspect or inject input into disk-erasure/LUKS setup. |
| **Live session** (`wros-live-session`, `wros-live` UID 1000) `[checked in code]` | Uses the exact same `sway-writing.conf` as an installed session, so any writing-desk Sway improvements (bars, multi-view, Help/Tutorial tiles) work identically on the live USB! | Same Grimoire binary, plus `Install WrOS to disk…` in Power and `is_live_session()` lock guards. | Console live session if graphical session fails or `WrOS (text start)` is chosen. | Live ISO runs from RAM/squashfs; on a 2 GB HP Stream, live session RAM is even tighter than installed mode `[assumption]`, reinforcing the need to keep tiled/hidden window buffer RAM low. |
| **Recovery menu** (`wros-recovery.target`, `wros-recovery.service`, `wros-rescue`) `[checked in code]` | **Do NOT use Sway.** `wros-recovery.service` runs directly on `/dev/tty1` with `conflicts = [ "greetd.service" ]` and zero graphics stack (`nixos/modules/recovery.nix`) `[checked in code]`. | N/A (standalone recovery menu / `wros-rescue` script). | It *is* a pure text console menu on `tty1`. | **Critical reliability boundary:** Recovery must work when DRM/GPU drivers, firmware, or Sway itself are broken. Adding Sway here would defeat recovery. |

### 4.5 Multiple Monitors

- **What Sway would do `[checked in sway 1.12 docs]`:** Drive each connected display as an independent `output` with its own resolution, integer `scale`, and workspace(s). A second monitor could display:
  1. **Reference / Research desk:** `Write` full-screen on the laptop panel (1366×768) + `read` (EPUB or RC37 PDF original page) or `Brain` full-screen on the external 1080p monitor.
  2. **Three-view desk:** `Write` on laptop + `read | Brain` split on the external monitor.
  3. **Drafting + Outline/Help:** `Write` on the larger external monitor + `Outline` or `Help`/`Tutorial` on the laptop screen.
- **What Grimoire still owns:** Single `App` state, per-topology layout memory (laptop-only vs. dual-display), safe fallback on hot-unplug, per-window `scale` rendering (`SurfaceSlot::set_scale`), and consistent `Ctrl-D` focus-mode behavior across outputs.
- **What the terminal does instead:** Single-screen mirrored/primary console; all views stay reachable via tiles/`Ctrl-K` with zero lost state.
- **Risks:** Mixed HiDPI scales (2× external monitor RAM jump), hot-unplug stranding a floating overlay or modal, and greeter/installer blanking of secondary outputs.

---

## 5. Could Sway Replace Grimoire's Own Graphical Pane Management?

**Short answer:** Sway **can** replace Grimoire's outer *desk-view* layout management (arranging Write, read, Outline, Study, Brain, Library, Review, Help, Tutorial across splits, sizes, swaps, and multiple monitors), **but it cannot and should not replace Grimoire's internal pane and state management.**

### What Sway *can* own (graphical WrOS session only)
- Top-level placement, geometry, and resizing of desk-view windows (`Write`, `read`, `Outline`, `Study`, `Brain`, `Library`, `Review`, `Help`, `Tutorial`).
- Nested splits (`splith` / `splitv`), swapping, directional focus, optional tabbed/stacked containers, and multi-monitor output assignment.
- Fullscreen focus mode (`fullscreen enable`) and optional scratchpad toggling (e.g., Music).

### What *must* remain in Grimoire
1. **Single-process `App` state and single-writer file safety `[checked in code]`:** Canonical file ownership, autosave, history, conflict resolution, undo/redo, shared clipboard/dictionary, and live cross-view links (e.g., `Quote into draft`, Brain backlinks, Study due counts) all rely on one `App` process.
2. **Terminal and Foot layouts `[checked in code]`:** The roadmap (`rc36/vision:docs/ROADMAP.md`) mandates that the terminal version stay complete on its own — so `Outline beside Write`, `F11` editable secondary pane, `v` beside view, pins sidebar, and single-view switching must stay in Grimoire's ratatui renderer.
3. **Standalone desktop application parity `[checked in code]`:** `docs/DESKTOP_APP_VISION.md` explicitly states: *"The desktop implementation must not depend on Sway: investigate which shared layout models and commands can be reused and implement the platform-specific presentation as needed."* Therefore, the **layout model** (tree of views, ratios, focus, per-project & per-topology persistence, and app-level layout commands) must live in a **platform-neutral Grimoire layout module** (evolving `src/app/pair.rs`), with `src/display/sway.rs` acting purely as the Linux Wayland **layout backend** — not the source of truth!
4. **Modal safety and destructive confirmations `[checked in code]`:** `pair_modal()` / save-before-power / `DeleteBook` / 15 s hardware previews must be enforced in `App` regardless of compositor focus.
5. **Security-isolated system sessions `[checked in code]`:** Greeter, `ext-session-lock-v1` locker, `tty7` installer, and `tty1` recovery menu must remain completely isolated from the writing Sway session.

---

## 6. Ranked Priority: Writer Gain vs. Risk & Effort

Ranked from highest net writer value to lowest (and explicit "do not move to Sway" boundaries):

| Rank | WrOS area / capability | Writer gain | Risk & effort | Recommendation |
|---|---|---|---|---|
| **1** | **Bar resolution (Deliverable A: A vs B vs C)** | **Very high** — cuts bar chrome in top-bottom splits from 96 px (six 16 px bars under Option B) to 48 px (Option A keeps three 16 px bars), and fixes the clipped `Help` at 1366×768; adds clear focus cue. | Medium (Option A/C) or Low (Option B focus-cue polish). | **Decide first** before adding more views, because every extra window multiplies Option B's bar duplication. |
| **2** | **Multi-monitor support (2nd screen for `read`/PDF or `Brain`)** | **Very high** — huge real-world gain for writers who plug the HP Stream into an external monitor; natural fit for RC37 PDF pages + Write. | Medium — `SurfaceSlot.scale` and `wros-outputs-on` / `lock.rs` already support multiple outputs `[checked in code]`; needs `GET_OUTPUTS` + hot-unplug fallback. | Top RC37 candidate alongside PDF reader. |
| **3** | **3+ views & one level of nested splits (e.g., Write \| read / Brain)** | **High** (especially on 1080p / external monitor; useful for Write + PDF + Brain in RC37–38). | Medium — generalize `Pair` → `DeskLayout` tree, recursive `sway.rs` reconciliation, `< 1 MB` extra RAM when tiled. | Strong RC37/RC38 slice once bar choice is settled. |
| **4** | **Non-blocking `Help (F1)` and `Tutorial` companion tile** | **High** — lets writers follow tutorial steps or read help *while* typing in Write. | Low-medium — read-only / demo-coupled windows; reuses the multi-view tile machinery. | Clean, low-risk slice right after multi-view. |
| **5** | **First-class `Brain`, `Library`, `Review` as Sway-tileable views** | **High** (for RC37–38) — `Write \| Brain` and `read \| Brain` are core roadmap workflows. | Low once `DeskLayout` accepts any view enum variant. | Fold naturally into RC37 (Library) and RC38 (Brain/Review). |
| **6** | **Floating `Find anything (Ctrl-K)` and `Catalogue search`** | **Medium** — avoids cramping `Ctrl-K` inside a narrow 68-col tile; lets Catalogue search coexist with Write. | Medium — focus-return and modal-scrim edge cases across Wayland windows. | Good polish slice after bars + multi-view. |
| **7** | **Directional focus & swap (`FocusDirection`, `SwapWith`, `Equalize`)** | **Medium** — needed once 3+ tiles exist; unnecessary for 2 tiles. | Low — straightforward `sway(5)` commands (`focus left/right/up/down`, `swap container with con_id`). | Ship alongside 3+ views. |
| **8** | **Music pane in Sway scratchpad** | **Low-medium** — convenient toggle, but lower priority while general audio is shelved (`ROADMAP.md`). | Low-medium — must pause visualizer when hidden to protect HP Stream battery. | Defer to Later. |
| **9** | **Sway `tabbed` / `stacking` containers & Sway workspaces** | **Low** — WrOS already has W r O S tiles + `Ctrl-K` + in-app `Workspaces…`; hidden full-screen tabs/workspaces waste `~16–31 MB` RAM each on the 2 GB HP Stream `[assumption]`. | High RAM + visual/conceptual clash with WrOS's own Workspaces and borderless Unifont look. | **Defer / likely skip** unless a concrete need emerges on larger hardware. |
| **—** | **Sign-in (greeter), Lock (`ext-session-lock-v1`), Installer (`tty7`), Recovery (`tty1`), Destructive confirmations** | **Negative** if merged into writing Sway. | **Critical security & reliability risk.** | **Keep strictly isolated / in-App modal.** Do not delegate to writing Sway. |

---

## 7. Suggested Implementation Slices for RC37 and Later

Each slice is scoped to **one PR**, preserves full terminal parity, and keeps `DeskLayout` Sway-independent so the future standalone desktop app can reuse it:

1. **Slice 1 (RC37 prep — 1 PR): Settle and implement the chosen bar direction (Option A, B-polished, or C).**
   - *Files:* `src/ui.rs`, `src/app/overlays/bar/`, `src/display/desk.rs` (plus `crates/wros-wayland/` if Option A layer-shell, or `nixos/modules/sway.nix` + status helper if Option C).
   - *Terminal check:* Console and Foot keep identical TopBar/InfoBar/ProgressBar.
2. **Slice 2 (RC37 — 1 PR): Extract Sway-independent `DeskLayout` tree from `src/app/pair.rs` (supporting 2–4 views + 1-level nested splits, v2 JSON with v1 read-compat).**
   - *Files:* `src/app/pair.rs` (or `src/app/layout.rs`), `src/display/sway.rs` (recursive container reconciliation), `src/display/desk.rs` (N-window `Vec<Terminal>` instead of single `Option<Terminal>`), `src/app/overlays/bar/mod.rs` (View menu rows).
   - *Terminal check:* Opening a 3-view project on console stays single-view without clobbering the saved v2 layout JSON.
3. **Slice 3 (RC37 — 1 PR): Multi-monitor support (`GET_OUTPUTS`, `Move view to other display`, per-topology layout memory, hot-unplug fallback).**
   - *Files:* `src/display/sway.rs` (`GET_OUTPUTS`, `move container to output`, `focus output`), `src/display/desk.rs` (output-aware scaling & hot-unplug collapse), `src/app/layout.rs` (per-topology persistence), `nixos/tests/wayland-session.nix` (dual-output QEMU test).
   - *Terminal check:* Console ignores multi-output topology safely.
4. **Slice 4 (RC37 — 1 PR): Tileable `Help (F1)` and `Interactive tutorial` companion windows (plus `read` PDF page view integration).**
   - *Files:* `src/app/overlays/help.rs`, `src/app/wros/lessons.rs`, `src/display/desk.rs`, `assets/help/41-side-by-side-views.md`.
   - *Terminal check:* `F1` and `Tutorial` remain full-screen overlays in console/Foot.
5. **Slice 5 (RC38 — 1 PR): Tileable `Brain`, `Library`, and `Review` views + directional focus/swap/equalize commands.**
   - *Files:* `src/app/outline.rs` (`DeskView` expansion), `src/app/layout.rs`, `src/display/sway.rs`, `src/app/overlays/bar/mod.rs`.
   - *Terminal check:* All new views remain first-class single-view targets in console/Foot.
6. **Slice 6 (RC38+ — 1 PR): Centered floating `Find anything (Ctrl-K)` and non-blocking `Catalogue search` in graphical mode.**
   - *Files:* `src/display/desk.rs`, `src/display/sway.rs` (`floating enable`, `move position center`), `src/app/outline.rs` (`pair_modal()` refinement).
   - *Terminal check:* `Ctrl-K` and Catalogue stay centered in-frame modals on console/Foot.

---

## 8. Decisions Only the Owner Can Make

1. **Bar design (Deliverable A):** Choose between **Option A** (one shared WrOS bar via layer-shell — zero duplication, full WrOS menus/keycaps/progress, 3–5 PRs), **Option B** (keep per-view bars as today, optionally with a focus-cue polish — 0–1 PR, but 96 px chrome in top-bottom splits and clipped `Help` on 1366×768), or **Option C** (Swaybar — maximum prose height at 22 px, but loses menu bar, InfoBar, ProgressBar, and keyboard bar traversal and adds a second bar implementation alongside console/Foot).
2. **Maximum views and nesting on the HP Stream:** Should WrOS allow up to 3–4 tiled views with 1 level of nested splits (e.g., `Write | (read / Brain)`), or stay at 2 views on a single screen and save 3+ views for external monitors?
3. **Tabs/stacking and Sway workspaces:** Confirm whether to **skip** Sway `tabbed`/`stacking` and Sway workspaces (keeping WrOS's own tiles + `Workspaces…` to save `~16–31 MB` per hidden window on the 2 GB HP Stream) or prototype them later.
4. **Floating overlays (`Ctrl-K`, `Settings`, `Help`, `Tutorial`):** Should `Help` and `Tutorial` become side-tiled views, floating windows, or stay full-screen overlays? Should `Ctrl-K` float across splits or stay inside the focused tile?
5. **`Ctrl-D` focus mode on multiple monitors:** Should `Ctrl-D` fullscreen only the focused display (`fullscreen enable`, leaving a reference book visible on the second screen) or blank/cover all monitors (`fullscreen enable global`)?
6. **Write's internal panes (`F11` secondary editor, `Outline beside Write`, pins sidebar):** Keep them as internal Grimoire panes (matching terminal and future Windows desktop app parity) or allow `F11` / `Outline beside Write` to become Sway sibling tiles in graphical mode?
7. **Slice order for RC37:** Approve the suggested order (Bar choice → `DeskLayout` tree → Multi-monitor → Tileable Help/Tutorial + PDF view) or reprioritize multi-monitor ahead of 3+ views.
