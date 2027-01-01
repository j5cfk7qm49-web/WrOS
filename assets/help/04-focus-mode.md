# Focus mode & typewriter

## Focus mode

With several views open on the graphical desk, Ctrl-D gives the active view
the whole screen. Views on another screen keep their layout and working bars. Ctrl-D again brings your views back. If a box is too large
for a narrow view, press Ctrl-D to give it room or Esc to close it.
A view that shows only a narrow-view notice pauses editing until you widen it.
If a desk layout fails and WrOS can't restore it, one view stays open so you
can keep working.
If a saved view can't open, you stay in the view you were using.
Closing a blank window while a new view opens closes that new view.
See *The graphical desk*.

`Ctrl-D` gives the scene the whole screen. A line at the bottom appears only for a failed save, a conflict or an imminent low-battery sleep. `Ctrl-D` again (*Leave focus mode*) brings the bars and panes back. Both are on the *View* menu and in `Ctrl-K` too.

A soft chime sounds when the Pomodoro starts a break or returns to writing. Turn it off under *Settings › Writing › Editor › Pomodoro chime*.

`Esc` still opens the menu in focus mode, and closing the menu brings you straight back to the page.

## Line width

Long lines are hard to read, so the prose wraps at **72 columns** and sits centred in the page, however wide your window is. *Line width* in Settings cycles through 60, 72, 80, 100 and the whole pane.

## Typewriter scrolling

On a typewriter the line you're typing stays in one place and the paper moves up. With typewriter scrolling on, **in focus mode** the line you're writing stays in the middle of the screen: when you type past the middle, the text scrolls up instead of the cursor moving down. Your eyes stay at one height, and there's always room below the line you're on.

- It applies in focus mode and when you expand Write from a multi-view layout
  (two, three or four views). In the regular writing view, WrOS keeps a few
  blank rows below the cursor.
- It moves the view only when the cursor moves, so scrolling back with the mouse to reread something doesn't snap you back.
- It's on to begin with. Turn it off in *Settings › Writing › Editor › Turn typewriter scrolling off*, or from `Ctrl-K`, and focus mode scrolls like the normal layout.

Both settings are remembered in `~/.config/grimoire/settings.toml` (`line_width` and `typewriter`).
