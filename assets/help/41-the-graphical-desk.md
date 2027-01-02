# The graphical desk

On the graphical desk, you can see up to four views at once — **Write**,
**read**, **Outline**, and **Study** — side by side or stacked, with at most
one split nested inside another (for example Write on the left, read above
Outline on the right).

Open **View › Open a view** (or **Find anything**) and choose **Open Write
beside**, **Open read beside**, **Open Outline beside**, **Open Study beside**,
or the matching **Open … below** action. The current view keeps keyboard focus.
Each view can appear once, so one that's already open isn't in that list or in
**Find anything**. Go to it with its tile on the bar or its shortcut. **View › Arrange views** holds **Focus next view**, **Swap with next
view**, **Equalise views**, **Split left-right**, **Split top-bottom**, **Set
split to 50:50** / **60:40** / **70:30** (when the focused split can take a
preset), and **Close this view** (the last remaining view cannot be closed). The
four focus directions and four divider moves stay on their keys and in **Find
anything** (`Ctrl-K`).

In Focus, you can still open a box from the bar on another screen. It stays on that screen.

The menu bar runs along the top of the screen and the status bars along the
bottom, whatever is open between them. On the bar, the tile of the view with
the keyboard is filled and the tiles of the others you can see are bright.
Menus open over everything. If a screen is too short for separate bars, each view draws its own. A click anywhere else closes a menu.

A box keeps the keyboard even if you click another view. Close the box
with Esc and carry on in the same view. If a new view cannot open, your
current arrangement stays where it is.

When you bring back Commonplace into an empty library, the old side pane closes.

## Help, the tutorial, Music, pins and the second editor

These can have a place on the desk too. **View › Open a view** has **Open Help
beside**, **Open the tutorial beside**, **Open Music beside**, **Open the pins
beside** and **Open the second editor beside**. To put one under the view
you're in, type its name in Ctrl-K: **Open Help below**, **Open the tutorial
below**, **Open Music below**, **Open the pins below**, **Open the second
editor below**.

Each works as it does in its box, with the same keys, and it keeps its place
while you write. Esc closes it when the box would have closed. With Help open
beside the page, F1 goes to it and shows the topic for where you were.
You can use **Paste** from the menu or **Find anything** while a text field
in one of these views has focus.

F11 gives the second editor a view of its own. From Write, F11 goes there. In
it, F11 closes it and keeps the document, the selection and undo. Tab goes back
to Write. If the second editor is alone on a desk, F11 takes you back to Write too.
If four views are open already, it opens inside Write as before. If the other desk cannot open, F11 leaves this desk alone.

**Outline beside Write** opens the project notes as a view too. While one of
these views shows, it has a tile on the bar beside the four.

Pictures can appear in the second editor too. Closing its tile takes you back to the first editor.

## Tabs and stacks

When there isn't room for everything side by side, let views share one place.
Press **Ctrl-Alt-T**, or choose **View › Arrange views › Show as tabs**. The
views in that split now show one at a time, with their names along the top.
Press it again for **Show as a stack**, with one name on each line, and once
more for **Show side by side**, which puts them back as they were.

Click a name to see that view. Ctrl-Alt-Tab goes through all of them in order.
Super+1 to Super+4 go to Write, read, Outline and Study, not to Help or Music.
If you started typing an accent, Super and a number cancel it.
Views behind a tab keep their place. **Close this view** closes only the one
you're looking at. If there are too many views by then to stand side by side, WrOS
says so and keeps them as tabs.

## Four desks

When one arrangement isn't enough, use another desk. There are four, and each
has its own views.

- **Super+Ctrl+Shift+2** (**Take this view to desk 2**) moves the view you're in
  to desk 2 and goes there. If there are views on it already, yours goes beside
  the one you were in last.
- **Super+Ctrl+1** (**Go to desk 1**) goes back if desk 1 still holds a view.
  If it's empty, **Super+Ctrl+Shift+1** takes the current view there. The same
  keys with 3 and 4 work the other desks, and so does **View › Desks**.

Once you use more than one, their numbers show beside the W r O S tiles, with
yours filled. Click a number to go there. An empty desk isn't shown.

A view is open on one desk at a time. To reach a view on another desk,
choose its tile or press Super+1 to Super+4. WrOS takes you there. Your
desks come back when you open the project again.

Each view has one desk. Go to that desk to use it. Help can also be behind a tab.

## Two screens

Swapping tiles between screens takes the tabs with them. WrOS keeps the saved arrangement while it checks which screens are connected.

With a second screen connected, **Super+Ctrl+Tab** (**Take this view to the next
screen**, also under **View › Desks**) moves the view you're in to it. Press it
again to bring the view back. A view you open lands on the screen with the
keyboard, and Ctrl-Alt with an arrow goes from one screen to the other. A desk
can cover both, with four tiles in all. Moving a tab to its own tile counts toward that limit. After a swap, the arrow shortcuts follow the new positions.

Unplug the screen and WrOS brings back the arrangement it had without it. A view
that was only on the other screen is closed then, and nothing you wrote is lost:
open it again, or plug the screen back in and it returns.
If checking the screens fails, WrOS tells you and tries again. Your saved
arrangement stays as it was while WrOS checks.

## Move around and arrange views

- **Ctrl-Alt-Left**, **Ctrl-Alt-Right**, **Ctrl-Alt-Up**, and **Ctrl-Alt-Down**
  move focus to the neighbouring view in that direction.
- **Ctrl-Alt-Tab** moves to the **Focus next view** in order. Clicking a view
  or pressing Super+1 through Super+4 also focuses it.
- **Ctrl-Alt-Shift-Left**, **Ctrl-Alt-Shift-Right**, **Ctrl-Alt-Shift-Up**, and
  **Ctrl-Alt-Shift-Down** move the divider of the focused split.
- **Ctrl-Alt-S** (**Swap with next view**) exchanges the focused view with its
  neighbour while keeping focus on the same view.
- **Ctrl-Alt-E** (**Equalise views**) resets every split to equal shares.
- For a two-view split, **Split left-right**, **Split top-bottom**, **Set split
  to 50:50**, **Set split to 60:40**, and **Set split to 70:30** adjust the
  split.
- When exactly two views are open, you can also drag the divider from its grip
  with the mouse (Esc cancels a drag). For three or four views in a nested
  layout, use the divider keys (**Ctrl-Alt-Shift-Arrows**) instead.

Each project remembers its desk layout on this laptop, keyed by the connected
screen setup. When you return to a project, its layout opens with the last
focused view ready for the keyboard. Earlier two-view pairs migrate
automatically on first open.

If RC36 saves the layout again, it forgets the tabs, extra desks and which view was on which screen. They won't come back when you return to RC37.

If a view becomes narrower than 34 columns or shorter than 10 rows, it shows
*Too narrow: widen this view or press Ctrl-D* instead of breaking the layout.

## Give one view the screen

Ctrl-D or **Toggle focus mode** gives the active view the whole screen. Press
Ctrl-D again to restore your views. Tab still belongs to the controls inside
each view. In fullscreen Write, Tab and Shift-Tab stay in the visible editor.
F11 opens the second editor. Leave focus mode first.

If WrOS cannot save a layout or remember the open EPUB, it retries while
this project is open and the same screen setup is connected. You can keep writing.

On the text console, the View menu leaves out the graphical desk
commands and Ctrl-Alt-Tab leaves the view where it is. Switch views with the
W r O S tiles or Ctrl-K; your book and draft keep their places, and your saved
graphical layout is untouched. **Outline beside Write** can show your project
notes inside Write if there is room, and Ctrl-D still toggles Write's focus
mode.
