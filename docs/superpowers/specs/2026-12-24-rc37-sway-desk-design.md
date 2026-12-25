# RC37: the rest of the sway desk

Status: **Draft: not yet approved by the owner.** The owner approved what the desk should do on 2026-12-10
([the RC36 design](2026-12-10-rc36-sway-desk-design.md), slices 2 to 6) and put it in RC37 on 2026-12-24. This page says how
it's built on the desk that shipped in RC36, and where that differs from the RC36 design.

## What a writer gets

- One set of bars on each screen, whatever is open. The tiles show every view on the screen and which one has the keyboard.
- Help, the tutorial and Music can sit beside Write. So can the second editor, the project's notes and the pins.
- A split can show its views as tabs or as a stack, one at a time.
- Four desks, each with its own arrangement.
- Two screens, with an arrangement for each. A view can move to the other screen. Unplugging a screen loses nothing.
- Find anything, catalogue search and the music player open in the middle of the screen, not inside one narrow view.

The text console stays as it is: one view at a time, its own bars, and the same boxes. Help, the tutorial and Music can be
opened there as views too.

## The main idea: sway only sees what's on the screen

RC36's design gave hidden things to sway: a workspace for each desk, sway's own tabs, a scratchpad for Music. Then it needed
rules for hidden windows to give their memory back.

This design keeps hidden things in Grimoire. The layout tree already holds every view. Sway is told only about the tiles that
show, as a plain tree of splits, which is what RC36 does and tests today.

- **A desk that isn't showing** is a saved tree with no windows.
- **A tab or a stack** is one tile. The strip with its names is drawn by WrOS on the first rows of that tile.
- **Boxes over the desk** are layer-shell surfaces, like the menus. Sway doesn't tile them or give them a place.

What that gives us:

| | Sway holds hidden things | Grimoire holds them (this design) |
|---|---|---|
| Memory for a hidden view | 16 to 31 MB, unless given back | none |
| New things that can go wrong in sway | workspaces, tabs, scratchpad, floating rules | none |
| Look of the tabs | sway's title bars, with sway's font | WrOS's own |
| Showing a hidden view | at once | a tab: at once, in the same window. A desk: its windows are made and drawn first, well under a second |
| Going back to a saved arrangement | sway must be asked what it has | the tree says it |

The cost is the short wait when another desk comes to the front. A view keeps its place, cursor and scroll while hidden, because
those belong to the app and not to the window.

## Differences from the RC36 design

| RC36 design | Now | Why |
|---|---|---|
| Desks are sway workspaces | Saved trees in Grimoire | Above |
| Tabs and stacks are sway layouts | WrOS draws the strip | Above |
| Music in sway's scratchpad | A box over the desk, and also a view | Above |
| Floating boxes are sway windows named `wros.grimoire.box` | Layer-shell surfaces | No sway rules, can't be tiled or lost |
| A view can be open once on each desk | A view is open once in all | The app has one place in a book and one cursor in a scene. Two of the same would fight over them. Opening a view that's on another desk goes there |
| Each screen has its own desks | A desk covers all screens | One arrangement to think about, and the keys for moving around cross screens |
| Unplugged screen: its desks go past the limit of four for a while | They wait in the saved setup | Each screen setup has its own arrangements. Views from the unplugged screen come back with it. Nothing is open only there: the same views can be opened on the screen that's left |
| Project notes are a view | They stay beside Write | They are the outline of one project, and make sense next to it |
| New views everywhere | The console gets none of them | It shows one view at a time, with the boxes it has |
| Full screen is kept for each desk | One view at a time is full screen, and changing desks ends it | Fewer states to get lost in |

## The pieces

### 1. Shared bars

- `wros-wayland` can already make them. One surface at the top (one row) and one at the bottom (two rows) for each screen, each
  with an exclusive zone, so sway tiles the views between them.
- `App.bars_apart` says that views draw no bars. When layer-shell isn't offered or a bar can't be made, it's false, and each
  view draws its own bars as in RC36.
- The bottom bars follow the view with the keyboard. On a screen that hasn't got the keyboard they show the same.
- Menus and the small panels (Wi-Fi, sound, battery, clock) get an overlay surface of exactly their own size. Esc, a click
  outside, or the surface losing the keyboard closes them.
- PR 300's rule stays: every waiting pointer move is handled, and the menu is drawn once after the last of them.
- Ctrl-D covers the bars on that screen, because sway draws a fullscreen window over the top layer. The bars aren't drawn
  while they're covered.

### 2. More views

`DeskView` gains Help, Tutorial, Music, Second editor, Project notes and Pins. F1 still opens Help as a box. *Open Help beside*
makes it a view. The tiles stay W r O S. The bar shows one more tile while a view that has none is open.

### 3. Tabs and stacks

A tile can stand for a whole split. It keeps that split, shows one of its views, and draws the names of all of them on its
first rows: one row for tabs, one row for each view in a stack. The rest of the desk, and sway, only ever see a tile with one
view, so changing tabs needs no new window and nothing in the code that talks to sway changes. Going back to a split puts the
views where they were, shares and all. If they no longer fit, the tile stays as it is and WrOS says why.

One tile alone, with tabs, fills the screen between the bars. In the saved record the split is an extra field that RC36 skips:
it reads the tile as the view that was in front.

### 4. Desks

`State` holds the desk in front, as today, and up to three others as saved trees. Super+Ctrl+1 to 4 goes to a desk.
Super+Ctrl+Shift+1 to 4 takes the view there. A desk with nothing on it isn't shown: WrOS says how to put a view there.

### 5. Two screens

A desk covers every screen: its arrangement has a tree for each one. Going to another desk changes them all. That is one thing to
learn instead of two, and Ctrl-Alt with an arrow crosses from screen to screen because all the views are in one arrangement.
Four views is still the most, over all screens. `Layout::root` is the tree of the screen with the keyboard, so splitting,
closing and tabs work there with no code of their own. The windows are in the order of the screens' names, which doesn't
change when the keyboard moves. Each screen's windows are moved to it by name and arranged in turn, with RC36's checks. A
screen with no view shows its bars. Super+Ctrl+Tab takes the view to the next screen.

When a screen goes, its arrangement stays saved under that screen setup and the other setup's arrangement comes. When it comes
back, so does its arrangement. The keyboard goes to a view that shows.

### 6. Boxes over the desk

Find anything, catalogue search and the music player are drawn on an overlay surface in the middle of the screen with the
keyboard, as wide as they'd be on the whole screen. Confirmations stay in the view that asked, and still stop every other
window. (The RC36 design also had Ctrl-Alt-P for Music. The owner hasn't approved that key, so it isn't there.)

## What must not break

- A view that fails to open or draw falls back to the last arrangement that worked, then to Write alone. This is RC36's rule, and
  it now covers bars and boxes: a bar that fails goes back to bars in the views.
- Unsaved words belong to the app, never to a window. Closing, unplugging and falling back touch no text.
- Confirmations can't be passed by clicking elsewhere.
- The lock's checks of sway's sockets don't change. No slice touches `WROS_SWAY_SESSION` or sway's config beyond the fullscreen
  rule.
- RC36 reads the saved layouts of RC37 or leaves them alone: new fields are left out when they aren't used, and a record with
  views RC36 doesn't know can't be read there, so RC36 starts with Write alone and leaves the file.

## Tests

- The tree, the desks, the screens and the saved record: plain tests, no compositor.
- Sway: the pretend sway in `src/display/sway.rs`, extended with a second output.
- `desk-session` (VM): the bars, a menu that isn't cut off, Esc, Ctrl-D, tabs, desks, a box over the desk.
- `desk-two-screens` (VM, new): two outputs, moving a view, unplugging and plugging in (sway disables and enables the output), words typed before and after.

## Open questions for the owner

1. Is it fine that a view is open once in all, not once for each desk? *(My pick: yes.)*
2. Is the short wait when another desk comes to the front fine on the HP Stream? *(My pick: yes. It saves up to 31 MB for each
   hidden view.)*
