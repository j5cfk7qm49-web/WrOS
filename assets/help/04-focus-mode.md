# Focus mode & typewriter

## Focus mode

On the graphical desk, Ctrl-D in a pair gives the active view the whole
screen. Ctrl-D again brings both views back. See *Side-by-side views*.

`Ctrl-D` gives the scene the whole screen. A line at the bottom appears only for a failed save, a conflict or an imminent low-battery sleep. `Ctrl-D` again (*Leave focus mode*) brings the bars and panes back. Both are on the *View* menu and in `Ctrl-K` too.

A soft chime sounds when the Pomodoro starts a break or returns to writing. Turn it off under *Settings › Writing › Editor › Pomodoro chime*.

`Esc` still opens the menu in focus mode, and closing the menu brings you straight back to the page.

## Line width

Long lines are hard to read, so the prose wraps at **72 columns** and sits centred in the page, however wide your window is. *Line width* in Settings cycles through 60, 72, 80, 100 and the whole pane.

## Typewriter scrolling

On a typewriter the line you're typing stays in one place and the paper moves up. With typewriter scrolling on, **in focus mode** the line you're writing stays in the middle of the screen: when you type past the middle, the text scrolls up instead of the cursor moving down. Your eyes stay at one height, and there's always room below the line you're on.

- It only applies in focus mode. In the normal layout WrOS simply keeps a few blank rows below the cursor, so you're never writing on the bottom edge; the text scrolls only when you get near it.
- It moves the view only when the cursor moves, so scrolling back with the mouse to reread something doesn't snap you back.
- It's on to begin with. Turn it off in *Settings › Writing › Editor › Turn typewriter scrolling off*, or from `Ctrl-K`, and focus mode scrolls like the normal layout.

Both settings are remembered in `~/.config/grimoire/settings.toml` (`line_width` and `typewriter`).
