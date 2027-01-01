//! The bars at the edges of each screen, and the menu or box over the desk.
//! They are layer-shell surfaces, so sway puts the views between the bars and
//! never tiles them. Without layer-shell each view draws its own bars.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use ratatui::backend::TestBackend;
use ratatui::crossterm::event::Event;
use ratatui::layout::Rect;
use wros_wayland::{
    BarEdge, CellPos, OutputId, PixelRect, PointerButton, Presenter, WindowEvent, WindowId,
};

use super::Terminal;
use super::backend::{Backend, WaylandState};
use crate::app::{App, Overlay};
use crate::ui;

const CELL: (u32, u32) = (8, 16);
const TOP_ROWS: u16 = 1;
const BOTTOM_ROWS: u16 = 2;

#[derive(Default)]
pub(super) struct Bars {
    screens: Vec<Screen>,
    covers_setup: bool,
    /// The screen the menus and boxes open on.
    front: Option<OutputId>,
    focused: Option<OutputId>,
    /// In Focus the bars can still be used on the other screen.
    other_screen: bool,
    over: Option<Over>,
    /// The box this one takes the place of, until this one is on the screen.
    leaving: Option<Over>,
    /// A box is drawn here first, to see how much of the screen it takes.
    canvas: Option<ratatui::Terminal<TestBackend>>,
    failed: bool,
}

struct Screen {
    output: OutputId,
    /// In cells.
    size: (u16, u16),
    /// In pixels.
    height: u32,
    top: Terminal,
    bottom: Terminal,
}

struct Over {
    output: OutputId,
    at: Rect,
    rect: PixelRect,
    terminal: Terminal,
}

/// A screen as sway describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    name: String,
    width: u32,
    height: u32,
}

/// The screens a layout's setup key names, as `layout::format_setup_key` wrote it.
fn places(setup: &str) -> Vec<Place> {
    let one = |part: &str| {
        let (name, size) = part.rsplit_once(':')?;
        let (width, height) = size.split_once('x')?;
        Some(Place {
            name: name.to_owned(),
            width: width.parse().ok()?,
            height: height.parse().ok()?,
        })
    };
    let all: Vec<_> = setup.split('+').filter_map(one).collect();
    if all.iter().any(|place| cells(place).is_none()) {
        return Vec::new();
    }
    all
}

/// Its size in cells, if there is room for the bars and something between them.
fn cells(place: &Place) -> Option<(u16, u16)> {
    let columns = u16::try_from(place.width / CELL.0).ok()?;
    let rows = u16::try_from(place.height / CELL.1).ok()?;
    (columns > 0 && rows > TOP_ROWS + BOTTOM_ROWS).then_some((columns, rows))
}

/// Where a box of these cells goes, in pixels from the corner of the screen.
/// The bottom bars are against the bottom edge, whatever is left over above them.
fn pixels(at: Rect, screen: (u16, u16), height: u32) -> PixelRect {
    let left_over = height.saturating_sub(u32::from(screen.1) * CELL.1);
    let hangs = at.bottom() > screen.1 - BOTTOM_ROWS - 1;
    let y = u32::from(at.y) * CELL.1 + if hangs { left_over } else { 0 };
    PixelRect {
        x: i32::from(at.x) * CELL.0 as i32,
        y: i32::try_from(y).unwrap_or(i32::MAX),
        width: u32::from(at.width) * CELL.0,
        height: u32::from(at.height) * CELL.1,
    }
}

fn state(terminal: &Terminal) -> Option<&WaylandState> {
    match terminal.backend() {
        Backend::Wayland(state) => Some(state),
        Backend::Tty(_) => None,
    }
}

fn is(terminal: &Terminal, window: WindowId) -> bool {
    state(terminal).is_some_and(|state| state.id == window)
}

/// Is a frame of it on the screen?
fn seen(terminal: &Terminal) -> bool {
    state(terminal).is_some_and(|state| {
        let presenter = state.presenter.borrow();
        let slot = presenter.window(state.id);
        slot.is_some_and(|slot| slot.presented_frames > 0)
    })
}

fn configured(terminal: &Terminal) -> bool {
    state(terminal).is_some_and(|state| state.presenter.borrow().is_configured(state.id))
}

fn close(terminal: &Terminal) {
    if let Some(state) = state(terminal) {
        state.presenter.borrow_mut().close_window(state.id);
    }
}

fn terminal(presenter: &Rc<RefCell<Presenter>>, id: WindowId) -> io::Result<Terminal> {
    let state = WaylandState::new(presenter.clone(), id, false);
    Terminal::new(Backend::Wayland(Box::new(state))).inspect_err(|_| {
        presenter.borrow_mut().close_window(id);
    })
}

impl Screen {
    fn open(
        presenter: &Rc<RefCell<Presenter>>,
        output: OutputId,
        (size, height): ((u16, u16), u32),
    ) -> io::Result<Self> {
        let bar = |edge, rows: u16| {
            let id = presenter
                .borrow_mut()
                .open_bar(output, edge, u32::from(rows) * CELL.1)?;
            terminal(presenter, id)
        };
        let top = bar(BarEdge::Top, TOP_ROWS)?;
        let bottom = bar(BarEdge::Bottom, BOTTOM_ROWS).inspect_err(|_| close(&top))?;
        Ok(Self {
            output,
            size,
            height,
            top,
            bottom,
        })
    }

    fn close(&self) {
        close(&self.top);
        close(&self.bottom);
    }

    fn draw(&mut self, app: &mut App) -> io::Result<()> {
        if !configured(&self.top) || !configured(&self.bottom) {
            return Ok(());
        }
        let first = self.size.1 - BOTTOM_ROWS;
        self.top.draw(|f| ui::draw_top_bar(f, app))?;
        self.bottom
            .draw(|f| ui::draw_bottom_bars(f, app, first))
            .map(|_| ())
    }
}

impl Bars {
    /// Are they on every screen? Only then can the views do without their own.
    pub(super) fn ready(&self) -> bool {
        self.covers_setup
            && !self.screens.is_empty()
            && self
                .screens
                .iter()
                .all(|screen| seen(&screen.top) && seen(&screen.bottom))
    }

    /// Have bars on the screens of this setup. `on` is the one with the keyboard.
    pub(super) fn sync(
        &mut self,
        presenter: &Rc<RefCell<Presenter>>,
        setup: &str,
        on: &str,
        popup: bool,
    ) {
        if self.failed {
            return;
        }
        let places = places(setup);
        let (support, outputs) = {
            let presenter = presenter.borrow();
            (presenter.layer_shell_support(), presenter.outputs())
        };
        if !support.supports_on_demand() {
            self.fail();
            return;
        }
        let wanted: Vec<_> = outputs
            .iter()
            .filter_map(|output| {
                let name = output.name.as_deref()?;
                let place = places.iter().find(|place| place.name == name)?;
                Some((output.id, (cells(place)?, place.height), name == on))
            })
            .collect();
        self.covers_setup = places.iter().all(|place| {
            outputs
                .iter()
                .filter(|output| output.name.as_deref() == Some(place.name.as_str()))
                .count()
                == 1
        });
        self.screens.retain_mut(|screen| {
            let still = wanted.iter().find(|(id, ..)| *id == screen.output);
            if let Some((_, size, _)) = still {
                (screen.size, screen.height) = *size;
            } else {
                screen.close();
            }
            still.is_some()
        });
        for &(output, size, _) in &wanted {
            if self.screens.iter().all(|screen| screen.output != output) {
                match Screen::open(presenter, output, size) {
                    Ok(screen) => self.screens.push(screen),
                    Err(error) => return self.fail_with(&error),
                }
            }
        }
        let focused = wanted.iter().find(|(.., focused)| *focused);
        self.focused = focused.map(|(id, ..)| *id);
        // An open menu stays on the screen it was opened on.
        let gone = |front| self.screens.iter().all(|screen| screen.output != front);
        if !popup || self.front.is_none_or(gone) {
            self.front = focused.or(wanted.first()).map(|(id, ..)| *id);
        }
    }

    fn fail_with(&mut self, error: &io::Error) {
        crate::console_lock::log_desk_event(&format!("the bars go back into the views: {error}"));
        self.fail();
    }

    /// Views draw their own bars from here on.
    pub(super) fn fail(&mut self) {
        self.close_over();
        for screen in self.screens.drain(..) {
            screen.close();
        }
        self.failed = true;
    }

    fn close_over(&mut self) {
        for over in self.over.take().into_iter().chain(self.leaving.take()) {
            close(&over.terminal);
        }
    }

    /// Is a menu or box open on another screen than the one a view covers?
    pub(super) fn box_elsewhere(&self, app: &App) -> bool {
        self.ready()
            && self.other_screen
            && self.front.is_some()
            && self.front != self.focused
            && app.box_over_the_desk()
    }

    /// `shown` is false while a view covers the whole screen, bars and all.
    pub(super) fn draw(&mut self, app: &mut App, shown: bool, other_screen: bool) {
        self.other_screen = !shown && other_screen;
        if self.screens.is_empty() {
            self.close_over();
            return;
        }
        if !shown {
            app.bars_apart = self.box_elsewhere(app);
            if !app.bars_apart {
                self.close_over();
            }
            if !self.other_screen {
                return;
            }
        }
        // The one in front last: what a click lands on is where it was drawn last.
        self.screens
            .sort_by_key(|screen| Some(screen.output) == self.front);
        for screen in &mut self.screens {
            if self.other_screen && self.focused == Some(screen.output) {
                continue;
            }
            if let Err(error) = screen.draw(app) {
                return self.fail_with(&error);
            }
        }
        if app.bars_apart {
            if let Err(error) = self.draw_over(app) {
                self.fail_with(&error);
            }
        } else {
            self.close_over();
        }
    }

    fn draw_over(&mut self, app: &App) -> io::Result<()> {
        let screen = self.screens.last().filter(|_| app.box_over_the_desk());
        let Some(screen) = screen else {
            self.close_over();
            return Ok(());
        };
        let (output, size, height) = (screen.output, screen.size, screen.height);
        let Some(presenter) = state(&screen.top).map(|state| state.presenter.clone()) else {
            return Ok(());
        };
        let canvas = match &mut self.canvas {
            Some(canvas) => {
                canvas.backend_mut().resize(size.0, size.1);
                canvas
            }
            none => {
                let Ok(made) = ratatui::Terminal::new(TestBackend::new(size.0, size.1));
                none.insert(made)
            }
        };
        let mut drawn = None;
        let Ok(_) = canvas.draw(|f| drawn = ui::draw_over(f, app));
        let Some(ui::Over { at, cells }) = drawn else {
            self.close_over();
            return Ok(());
        };
        let rect = pixels(at, size, height);
        if self
            .over
            .as_ref()
            .is_none_or(|over| over.at != at || over.output != output || over.rect != rect)
        {
            let id = presenter.borrow_mut().open_overlay(output, rect)?;
            let next = Over {
                output,
                at,
                rect,
                terminal: terminal(&presenter, id)?,
            };
            // Two in a row before the first was seen: that one goes at once.
            if let Some(last) = self.over.replace(next) {
                let spare = if seen(&last.terminal) {
                    self.leaving.replace(last)
                } else {
                    Some(last)
                };
                if let Some(spare) = spare {
                    close(&spare.terminal);
                }
            }
        }
        let Some(over) = &mut self.over else {
            return Ok(());
        };
        if !configured(&over.terminal) {
            return Ok(());
        }
        let width = usize::from(at.width);
        let spot = |i: usize| ((i % width) as u16, (i / width) as u16);
        let holes = cells.iter().enumerate().filter(|(_, cell)| cell.is_none());
        let holes = holes.map(|(i, _)| {
            let (column, row) = spot(i);
            CellPos { column, row }
        });
        if let Backend::Wayland(state) = over.terminal.backend_mut() {
            state.set_holes(holes.collect());
        }
        over.terminal.draw(|f| {
            let area = f.area();
            for (i, cell) in cells.into_iter().enumerate() {
                let at = spot(i);
                if let Some(cell) = cell
                    && area.contains(at.into())
                {
                    f.buffer_mut()[at] = cell;
                }
            }
        })?;
        if seen(&over.terminal)
            && let Some(last) = self.leaving.take()
        {
            close(&last.terminal);
        }
        Ok(())
    }

    /// Input on a bar or on the box over the desk. `None`: it was for a view.
    /// Otherwise the key to pass on, if it was one.
    pub(super) fn input(&mut self, app: &mut App, event: &WindowEvent) -> Option<Option<Event>> {
        let window = event.window();
        if let Some(last) = &self.leaving
            && is(&last.terminal, window)
        {
            return Some(match event {
                WindowEvent::Key { .. } => wros_wayland::to_crossterm_event(event),
                _ => None,
            });
        }
        if let Some(over) = &self.over
            && is(&over.terminal, window)
        {
            let corner = (over.at.x, over.at.y);
            return Some(over_input(app, event, corner));
        }
        let at = self
            .screens
            .iter()
            .position(|screen| is(&screen.top, window) || is(&screen.bottom, window))?;
        let screen = &mut self.screens[at];
        let active = app.bars_apart || (self.other_screen && self.focused != Some(screen.output));
        let row = if is(&screen.top, window) {
            0
        } else {
            screen.size.1 - BOTTOM_ROWS
        };
        match event {
            WindowEvent::PointerButton {
                cell,
                button: PointerButton::Left,
                pressed: true,
                ..
            } if active && (!app.pair_modal() || app.overlay.is_menu()) => {
                if self.other_screen || self.front != Some(screen.output) {
                    // What it lands on is where this screen's bars drew it.
                    self.front = Some(screen.output);
                    screen.draw(app).ok()?;
                }
                app.desk_click(cell.column, row + cell.row);
            }
            WindowEvent::PointerMove { cell, .. }
                if active && (self.other_screen || self.front == Some(screen.output)) =>
            {
                app.bar_hover(cell.column, row + cell.row);
            }
            WindowEvent::CloseRequested { .. } => {
                let screen = self.screens.remove(at);
                screen.close();
            }
            // A bar never has the keyboard, but nothing typed may be lost.
            WindowEvent::Key { .. } => return Some(wros_wayland::to_crossterm_event(event)),
            _ => {}
        }
        Some(None)
    }
}

fn over_input(app: &mut App, event: &WindowEvent, (x, y): (u16, u16)) -> Option<Event> {
    match event {
        WindowEvent::Key { .. } => return wros_wayland::to_crossterm_event(event),
        WindowEvent::PointerButton {
            cell,
            button: PointerButton::Left,
            pressed: true,
            ..
        } => {
            app.desk_click(x + cell.column, y + cell.row);
            return app.clicked.take().map(Event::Key);
        }
        WindowEvent::PointerMove { cell, .. } => app.bar_hover(x + cell.column, y + cell.row),
        WindowEvent::PointerScroll { vertical, cell, .. } if *vertical != 0 => {
            app.on_scroll(x + cell.column, y + cell.row, *vertical > 0);
        }
        WindowEvent::CloseRequested { .. } if app.overlay.is_menu() => app.overlay = Overlay::None,
        _ => {}
    }
    None
}

#[cfg(test)]
pub(crate) use tests::{exercise_popup, two_screens};

#[cfg(test)]
#[path = "bars_tests.rs"]
mod tests;
