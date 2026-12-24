#[cfg(target_os = "linux")]
use ratatui::backend::Backend as _;
use ratatui::{
    backend::{ClearType, WindowSize},
    buffer::Cell,
    layout::{Position, Size},
};
use std::io;
#[cfg(target_os = "linux")]
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};
#[cfg(target_os = "linux")]
use wros_wayland::WindowEvent;

#[cfg(all(target_os = "linux", feature = "gui-drm"))]
type Tty = wros_graphics::Screen<io::Stdout>;
#[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
type Tty = ratatui::backend::CrosstermBackend<io::Stdout>;

#[cfg(target_os = "linux")]
pub struct WaylandState {
    pub(super) presenter: Rc<RefCell<wros_wayland::Presenter>>,
    pub(super) id: wros_wayland::WindowId,
    primary: bool,
    events: WaylandEvents,
    ready_marked: bool,
    frame_changed: bool,
    pub(super) pictures: std::rc::Rc<std::cell::RefCell<super::FramePictures>>,
}

#[cfg(target_os = "linux")]
impl WaylandState {
    fn connect() -> io::Result<Self> {
        let presenter = wros_wayland::Presenter::connect_toplevel(
            wros_wayland::WindowConfig::new("wros.grimoire", "Grimoire"),
        )?;
        let id = presenter
            .primary_window()
            .ok_or_else(|| io::Error::other("Wayland primary window missing"))?;
        Ok(Self::new(Rc::new(RefCell::new(presenter)), id, true))
    }

    pub(super) fn new(
        presenter: Rc<RefCell<wros_wayland::Presenter>>,
        id: wros_wayland::WindowId,
        primary: bool,
    ) -> Self {
        Self {
            presenter,
            id,
            primary,
            events: WaylandEvents::default(),
            ready_marked: false,
            frame_changed: true,
            pictures: Default::default(),
        }
    }

    fn with_raster<T>(
        &mut self,
        action: impl FnOnce(&mut wros_graphics::Pixels) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut presenter = self.presenter.borrow_mut();
        let slot = presenter
            .window_mut(self.id)
            .ok_or_else(|| io::Error::other("Wayland window closed"))?;
        action(&mut slot.raster)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.with_raster(|r| r.hide_cursor().map_err(io::Error::other))
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        self.with_raster(|r| r.show_cursor().map_err(io::Error::other))
    }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.with_raster(|r| r.get_cursor_position().map_err(io::Error::other))
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, p: P) -> io::Result<()> {
        self.with_raster(|r| r.set_cursor_position(p).map_err(io::Error::other))
    }

    fn clear(&mut self) -> io::Result<()> {
        self.clear_region(ClearType::All)
    }

    fn size(&self) -> io::Result<Size> {
        self.presenter
            .borrow()
            .window(self.id)
            .map(|slot| Size::new(slot.cell_size.columns, slot.cell_size.rows))
            .ok_or_else(|| io::Error::other("Wayland window closed"))
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.presenter
            .borrow()
            .window(self.id)
            .map(|slot| WindowSize {
                columns_rows: Size::new(slot.cell_size.columns, slot.cell_size.rows),
                pixels: Size::new(
                    u16::try_from(slot.pixels_size.width).unwrap_or(u16::MAX),
                    u16::try_from(slot.pixels_size.height).unwrap_or(u16::MAX),
                ),
            })
            .ok_or_else(|| io::Error::other("Wayland window closed"))
    }

    fn draw<'a, I>(&mut self, cells: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut cells = cells.peekable();
        self.frame_changed |= cells.peek().is_some();
        self.with_raster(|raster| raster.draw(cells).map_err(io::Error::other))
    }

    fn clear_region(&mut self, kind: ClearType) -> io::Result<()> {
        self.frame_changed = true;
        self.presenter
            .borrow_mut()
            .window_mut(self.id)
            .ok_or_else(|| io::Error::other("Wayland window closed"))?
            .clear_region(kind);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        let id = self.id;
        let mut presenter = self.presenter.borrow_mut();
        if let Some(slot) = presenter.window_mut(id) {
            let pictures = std::mem::take(&mut *self.pictures.borrow_mut());
            if slot.images != pictures {
                slot.images = pictures;
                self.frame_changed = true;
            }
            // Even with an empty Ratatui diff, a cursor or blinking cell may have changed.
            let cursor = slot.raster.rendered_cursor;
            slot.raster.flush().map_err(io::Error::other)?;
            self.frame_changed |=
                cursor != slot.raster.rendered_cursor || !slot.raster.always_redraw_list.is_empty();
        }
        if self.frame_changed {
            let _ = presenter.present(id)?;
            self.frame_changed = false;
        }
        drop(presenter);
        self.maybe_mark_ready();
        Ok(())
    }

    fn maybe_mark_ready(&mut self) {
        if self.primary
            && !self.ready_marked
            && self.presenter.borrow().first_frame_committed(self.id)
        {
            crate::session::mark_ready();
            self.ready_marked = true;
        }
    }

    fn receive(
        &mut self,
        wait: Duration,
    ) -> Result<io::Result<super::InputEvent>, RecvTimeoutError> {
        if self.events.input_held() {
            return Err(RecvTimeoutError::Timeout);
        }
        wait_for_wayland_input(wait, |remaining| self.receive_once(remaining))
    }

    fn receive_once(
        &mut self,
        wait: Duration,
    ) -> Result<io::Result<super::InputEvent>, RecvTimeoutError> {
        if !self.events.queued.is_empty() {
            return self.pop_event();
        }
        // poll(2) uses whole milliseconds. A positive sub-millisecond wait still blocks.
        let timeout = if wait.is_zero() {
            wait
        } else {
            wait.max(Duration::from_millis(1))
        };
        let pending = self
            .presenter
            .borrow_mut()
            .poll_events_allow_empty_read(timeout);
        match pending {
            Ok(events) => {
                self.queue_events(events);
                self.pop_event()
            }
            Err(err) => {
                if err.kind() == io::ErrorKind::BrokenPipe {
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
                } else {
                    Ok(Err(err))
                }
            }
        }
    }

    fn pop_event(&mut self) -> Result<io::Result<super::InputEvent>, RecvTimeoutError> {
        match self.events.queued.pop_front() {
            Some(WindowEvent::CloseRequested { window }) if window == self.id => {
                Err(RecvTimeoutError::Disconnected)
            }
            Some(event) => Ok(Ok(super::InputEvent::Wayland(event))),
            None => Err(RecvTimeoutError::Timeout),
        }
    }

    fn queue_events(&mut self, events: Vec<WindowEvent>) {
        if self.events.queue(self.id, events) {
            self.maybe_mark_ready();
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct WaylandEvents {
    queued: VecDeque<WindowEvent>,
    // The primary polls the shared connection and gates input for both windows.
    lock_input: Option<LockInput>,
}

#[cfg(target_os = "linux")]
impl WaylandEvents {
    fn input_held(&self) -> bool {
        self.lock_input
            .as_ref()
            .is_some_and(|lock| !lock.unlock_confirmed)
    }

    fn queue(&mut self, id: wros_wayland::WindowId, events: Vec<WindowEvent>) -> bool {
        let mut frame_done = false;
        for event in events {
            match event {
                WindowEvent::FrameDone { .. } => frame_done = true,
                WindowEvent::CloseRequested { window } if window == id => {
                    // Keep the primary close ahead of input, including while locking.
                    self.queued.push_front(event);
                    break;
                }
                _ => {
                    if self
                        .lock_input
                        .as_mut()
                        .is_none_or(|lock| lock.accepts(&event))
                    {
                        self.push(event);
                    }
                }
            }
        }
        frame_done
    }

    /// Only where the pointer is now matters, so a move takes the place of a move still waiting
    /// just before it. Everything else keeps its order: a click stays where it was made.
    fn push(&mut self, event: WindowEvent) {
        if let WindowEvent::PointerMove { window, .. } = &event
            && let Some(last) = self.queued.back_mut()
            && matches!(last, WindowEvent::PointerMove { window: waiting, .. } if waiting == window)
        {
            *last = event;
        } else {
            self.queued.push_back(event);
        }
    }

    fn confirm_unlock(
        &mut self,
        id: wros_wayland::WindowId,
        poll_pending: impl FnOnce() -> io::Result<Vec<WindowEvent>>,
    ) -> io::Result<bool> {
        if !self.input_held() {
            return Ok(false);
        }
        // Include focus changes from every poll since arming, even if nothing is pending now.
        let frame_done = self.queue(id, poll_pending()?);
        let mut lost_window = None;
        let mut keep_from = self.queued.len();
        for (index, event) in self.queued.iter().enumerate() {
            match *event {
                WindowEvent::FocusLost { window } => lost_window = Some(window),
                WindowEvent::FocusGained { window } => {
                    // Returning to the same window marks the boundary. A later
                    // paired switch moves focus to a different window.
                    if lost_window.take() == Some(window) {
                        keep_from = index;
                    }
                }
                _ => {}
            }
        }
        self.discard_input_before(keep_from);
        if let Some(lock) = &mut self.lock_input {
            lock.unlock_confirmed = true;
        }
        Ok(frame_done)
    }

    fn finish_resume(&mut self) {
        // Sleep only confirms coverage. Discard input through the last focus loss,
        // just as if each loss had cleared the queue while polling.
        if self.input_held()
            && let Some(last_loss) = self
                .queued
                .iter()
                .rposition(|event| matches!(event, WindowEvent::FocusLost { .. }))
        {
            self.discard_input_before(last_loss + 1);
        }
        self.lock_input = None;
    }

    fn discard_input_before(&mut self, keep_from: usize) {
        let mut index = 0;
        self.queued.retain(|event| {
            let keep = index >= keep_from || is_lifecycle_event(event);
            index += 1;
            keep
        });
    }
}

#[cfg(target_os = "linux")]
fn is_lifecycle_event(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::CloseRequested { .. }
            | WindowEvent::Resized { .. }
            | WindowEvent::FrameDone { .. }
    )
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct LockInput {
    refocused: bool,
    unlock_confirmed: bool,
}

#[cfg(target_os = "linux")]
impl LockInput {
    fn arm(queued: &mut VecDeque<WindowEvent>, pending: &mut Vec<WindowEvent>) -> Self {
        queued.retain(is_lifecycle_event);
        pending.retain(is_lifecycle_event);
        Self::default()
    }

    fn accepts(&mut self, event: &WindowEvent) -> bool {
        if is_lifecycle_event(event) {
            return true;
        }
        // The compositor can restore focus before the locker child exits.
        match event {
            WindowEvent::FocusGained { .. } => self.refocused = true,
            WindowEvent::FocusLost { .. } => {
                let was_refocused = std::mem::take(&mut self.refocused);
                // Before confirmation, retain even the first loss as part of the history.
                return !self.unlock_confirmed || was_refocused;
            }
            _ => {}
        }
        self.refocused
    }
}

#[cfg(target_os = "linux")]
fn wait_for_wayland_input<T>(
    wait: Duration,
    mut receive: impl FnMut(Duration) -> Result<T, RecvTimeoutError>,
) -> Result<T, RecvTimeoutError> {
    let start = Instant::now();
    let mut remaining = wait;
    loop {
        match receive(remaining) {
            // Frame callbacks and buffer releases can wake the socket without producing
            // any input. Keep the original tick deadline across those wakeups.
            Err(RecvTimeoutError::Timeout) => {
                remaining = wait.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    return Err(RecvTimeoutError::Timeout);
                }
            }
            result => return result,
        }
    }
}

pub enum Backend {
    Tty(Box<Tty>),
    #[cfg(target_os = "linux")]
    Wayland(Box<WaylandState>),
    #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
    Window(Box<crate::window::Engine>),
}

impl Backend {
    #[cfg(target_os = "linux")]
    pub fn wayland() -> io::Result<Self> {
        Ok(Self::Wayland(Box::new(WaylandState::connect()?)))
    }

    #[cfg(all(target_os = "linux", feature = "gui-drm"))]
    fn tty_mut(&mut self) -> Option<&mut Tty> {
        match self {
            Self::Tty(backend) => Some(backend),
            Self::Wayland(_) => None,
            #[cfg(feature = "gui-wgpu")]
            Self::Window(_) => None,
        }
    }

    pub fn observe(
        &mut self,
        event: &ratatui::crossterm::event::Event,
        pixels: Option<(u16, u16)>,
    ) {
        #[cfg(all(target_os = "linux", feature = "gui-drm"))]
        if let Some(backend) = self.tty_mut() {
            use ratatui::crossterm::event::Event;
            match event {
                Event::Mouse(mouse) => {
                    backend.pointer(Position::new(mouse.column, mouse.row), pixels);
                }
                Event::FocusLost => backend.pointer_focus(false),
                Event::FocusGained => backend.pointer_focus(true),
                _ => {}
            }
        }
        #[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
        let _ = (event, pixels);
    }

    pub fn reclaim(&mut self) -> io::Result<()> {
        #[cfg(all(target_os = "linux", feature = "gui-drm"))]
        if let Some(backend) = self.tty_mut() {
            backend.reclaim()?;
        }
        Ok(())
    }

    pub fn tty() -> io::Result<Self> {
        #[cfg(all(target_os = "linux", feature = "gui-drm"))]
        {
            let tty = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")?;
            Ok(Self::Tty(Box::new(Tty::with_text_size(
                io::stdout(),
                crate::session::native(),
                &tty,
                wros_graphics::TextSize::Writing,
            ))))
        }
        #[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
        {
            Ok(Self::Tty(Box::new(Tty::new(io::stdout()))))
        }
    }

    pub fn graphical(&self) -> bool {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => true,
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(_) => true,
            #[cfg(all(target_os = "linux", feature = "gui-drm"))]
            Self::Tty(backend) => backend.graphical(),
            #[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
            Self::Tty(_) => false,
        }
    }

    pub fn windowed(&self) -> bool {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => true,
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(_) => true,
            Self::Tty(_) => false,
        }
    }

    pub fn writing_bar_glyphs(&self) -> bool {
        #[cfg(target_os = "linux")]
        if matches!(self, Self::Wayland(_)) {
            return true;
        }
        self.graphical() && !self.windowed()
    }

    pub fn suspend(&mut self) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(wl) => wl.presenter.borrow_mut().drain_input(),
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(window) => window.paused(true),
            Self::Tty(backend) => {
                #[cfg(all(target_os = "linux", feature = "gui-drm"))]
                backend.suspend()?;
                #[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
                let _ = backend;
                Ok(())
            }
        }
    }

    pub fn resume_window(&mut self) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(wl) if wl.events.lock_input.is_some() => {
                let events = wl
                    .presenter
                    .borrow_mut()
                    .poll_events_allow_empty_read(Duration::ZERO)?;
                wl.queue_events(events);
                wl.events.finish_resume();
                Ok(())
            }
            #[cfg(target_os = "linux")]
            Self::Wayland(wl) => wl.presenter.borrow_mut().drain_input(),
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(window) => window.paused(false),
            Self::Tty(_) => Ok(()),
        }
    }

    #[cfg(target_os = "linux")]
    pub fn prepare_wayland_lock(&mut self) -> io::Result<()> {
        if let Self::Wayland(wl) = self {
            // Establish the boundary before starting the locker, including any old focus events.
            let mut events = wl
                .presenter
                .borrow_mut()
                .poll_events_allow_empty_read(Duration::ZERO)?;
            wl.events.lock_input = Some(LockInput::arm(&mut wl.events.queued, &mut events));
            wl.queue_events(events);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub fn confirm_wayland_unlock(&mut self) -> io::Result<()> {
        if let Self::Wayland(wl) = self
            && wl.events.confirm_unlock(wl.id, || {
                wl.presenter
                    .borrow_mut()
                    .poll_events_allow_empty_read(Duration::ZERO)
            })?
        {
            wl.maybe_mark_ready();
        }
        Ok(())
    }

    pub fn receive(
        &mut self,
        wait: std::time::Duration,
    ) -> Result<io::Result<super::InputEvent>, std::sync::mpsc::RecvTimeoutError> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(wl) => wl.receive(wait),
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(window) => window
                .receive(wait)
                .map(|e| e.map(super::InputEvent::Terminal)),
            Self::Tty(_) => {
                let _ = wait;
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            }
        }
    }

    pub fn service_locked(&mut self) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(wl) => {
                let pending = wl
                    .presenter
                    .borrow_mut()
                    .poll_events_allow_empty_read(Duration::from_millis(50));
                if let Ok(events) = pending
                    && wl.events.lock_input.is_some()
                {
                    wl.queue_events(events);
                }
                Ok(())
            }
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(window) => window.service_locked(),
            Self::Tty(_) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
                Ok(())
            }
        }
    }
}

macro_rules! delegate {
    ($self:ident, $method:ident $(, $arg:expr)*) => {
        match $self {
            Backend::Tty(backend) => backend.$method($($arg),*),
            #[cfg(target_os = "linux")]
            Backend::Wayland(wl) => wl.$method($($arg),*),
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Backend::Window(window) => window.pixels.$method($($arg),*),
        }
    };
}

impl ratatui::backend::Backend for Backend {
    type Error = io::Error;
    fn draw<'a, I>(&mut self, cells: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        #[cfg(target_os = "linux")]
        if let Self::Wayland(wl) = self {
            return wl.draw(cells);
        }
        delegate!(self, draw, cells)
    }
    fn hide_cursor(&mut self) -> io::Result<()> {
        delegate!(self, hide_cursor)
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        delegate!(self, show_cursor)
    }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        delegate!(self, get_cursor_position)
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, p: P) -> io::Result<()> {
        delegate!(self, set_cursor_position, p)
    }
    fn clear(&mut self) -> io::Result<()> {
        delegate!(self, clear)
    }
    fn clear_region(&mut self, kind: ClearType) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Self::Wayland(wl) = self {
            return wl.clear_region(kind);
        }
        delegate!(self, clear_region, kind)
    }
    fn size(&self) -> io::Result<Size> {
        delegate!(self, size)
    }
    fn window_size(&mut self) -> io::Result<WindowSize> {
        delegate!(self, window_size)
    }
    fn flush(&mut self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Self::Wayland(wl) = self {
            return wl.flush();
        }
        delegate!(self, flush)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// One pass of the loop takes one event and redraws, so a queue of old positions leaves a
    /// menu's highlight trailing behind the pointer (#297).
    #[test]
    fn waiting_pointer_moves_become_the_latest_one() {
        use wros_wayland::{PixelSize, PointerButton, WindowConfig, surface::SurfaceTable};

        let size = PixelSize {
            width: 640,
            height: 400,
        };
        let mut table = SurfaceTable::new();
        let first = table
            .open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)
            .unwrap();
        let second = table
            .open_window(WindowConfig::new("wros.grimoire.view-1", "Grimoire"), size)
            .unwrap();
        table.handle_pointer_enter(first, 0.0, 0.0);
        table.drain_events();
        let mut events = WaylandEvents::default();

        // Two reads of the socket, with a click between moves in the first.
        for y in 1..=20 {
            table.handle_pointer_motion(8.0, f64::from(y));
        }
        table.handle_pointer_button(PointerButton::Left, true);
        for y in 21..=40 {
            table.handle_pointer_motion(8.0, f64::from(y));
        }
        events.queue(first, table.drain_events());
        for y in 41..=60 {
            table.handle_pointer_motion(8.0, f64::from(y));
        }
        events.queue(first, table.drain_events());
        // Another window's moves are its own.
        table.handle_pointer_enter(second, 3.0, 5.0);
        table.handle_pointer_motion(3.0, 7.0);
        events.queue(first, table.drain_events());

        let seen: Vec<_> = events
            .queued
            .iter()
            .filter_map(|event| match event {
                WindowEvent::PointerMove { window, pixel, .. } => Some((*window, pixel.1)),
                WindowEvent::PointerButton { window, .. } => Some((*window, -1)),
                _ => None,
            })
            .collect();
        assert_eq!(seen, [(first, 20), (first, -1), (first, 60), (second, 7)]);
    }

    #[test]
    fn wayland_handoff_keeps_keys_sent_with_restored_focus() {
        use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        use wros_wayland::{
            Modifiers, PixelSize, PointerButton, WindowConfig, surface::SurfaceTable,
        };

        let mut table = SurfaceTable::new();
        let window = table
            .open_window(
                WindowConfig::new("wros.grimoire", "Grimoire"),
                PixelSize {
                    width: 640,
                    height: 400,
                },
            )
            .unwrap();
        table.handle_keyboard_enter(window);
        table.drain_events(); // The initial focus was already handled before the lock request.

        let mut events = WaylandEvents {
            lock_input: Some(LockInput::default()),
            ..WaylandEvents::default()
        };
        table.handle_key('x'.into(), Some("x".into()), Modifiers::default(), true);
        table.handle_keyboard_leave(window);
        table.handle_key('y'.into(), Some("y".into()), Modifiers::default(), true);
        table.handle_pointer_enter(window, 8.0, 8.0);
        table.handle_pointer_button(PointerButton::Left, true);
        table.handle_keyboard_enter(window);
        table.handle_key('a'.into(), Some("a".into()), Modifiers::default(), true);
        table.handle_key('b'.into(), Some("b".into()), Modifiers::default(), true);

        // One poll while waiting for the child can see both the lock and the unlock.
        events.queue(window, table.drain_events());
        events.confirm_unlock(window, || Ok(Vec::new())).unwrap();
        assert_eq!(
            events
                .queued
                .iter()
                .filter_map(wros_wayland::to_crossterm_event)
                .collect::<Vec<_>>(),
            [
                Event::FocusGained,
                Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)),
                Event::Key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE)),
            ]
        );
    }

    #[test]
    fn wayland_handoff_gates_both_paired_windows() {
        use wros_wayland::{Modifiers, PixelSize, WindowConfig, surface::SurfaceTable};

        let mut table = SurfaceTable::new();
        let size = PixelSize {
            width: 640,
            height: 400,
        };
        let primary = table
            .open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)
            .unwrap();
        let companion = table
            .open_window(WindowConfig::new("wros.grimoire.view-1", "Grimoire"), size)
            .unwrap();

        for (initial, restored) in [(primary, companion), (companion, primary)] {
            table.handle_keyboard_enter(initial);
            table.drain_events();
            let mut events = WaylandEvents {
                lock_input: Some(LockInput::default()),
                ..WaylandEvents::default()
            };

            table.handle_key('x'.into(), Some("x".into()), Modifiers::default(), true);
            // A focus change before the locker takes focus must not leave queued input.
            table.handle_keyboard_enter(restored);
            table.handle_key('y'.into(), Some("y".into()), Modifiers::default(), true);
            table.handle_keyboard_leave(restored);
            table.handle_key('z'.into(), Some("z".into()), Modifiers::default(), true);
            table.handle_keyboard_enter(restored);
            table.handle_key('a'.into(), Some("a".into()), Modifiers::default(), true);

            events.queue(initial, table.drain_events());
            events.confirm_unlock(initial, || Ok(Vec::new())).unwrap();
            assert_eq!(
                events.queued,
                [
                    WindowEvent::FocusGained { window: restored },
                    WindowEvent::Key {
                        window: restored,
                        keysym: 'a'.into(),
                        text: Some("a".into()),
                        modifiers: Modifiers::default(),
                        pressed: true,
                    },
                ]
            );
        }
    }

    #[test]
    fn wayland_handoff_keeps_paired_typing_after_confirmed_unlock() -> io::Result<()> {
        check_paired_typing_during_resume(true)
    }

    #[test]
    fn wayland_sleep_handoff_discards_typing_before_a_focus_switch() -> io::Result<()> {
        check_paired_typing_during_resume(false)
    }

    fn check_paired_typing_during_resume(unlock_confirmed: bool) -> io::Result<()> {
        use wros_wayland::{Modifiers, PixelSize, WindowConfig, surface::SurfaceTable};

        let mut table = SurfaceTable::new();
        let size = PixelSize {
            width: 640,
            height: 400,
        };
        let primary = table.open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)?;
        let companion =
            table.open_window(WindowConfig::new("wros.grimoire.view-1", "Grimoire"), size)?;
        table.handle_keyboard_enter(primary);
        table.drain_events();
        let mut events = WaylandEvents {
            lock_input: Some(LockInput::default()),
            ..WaylandEvents::default()
        };

        table.handle_key('x'.into(), Some("x".into()), Modifiers::default(), true);
        table.handle_keyboard_leave(primary);
        if unlock_confirmed {
            events.confirm_unlock(primary, || Ok(table.drain_events()))?;
        } else {
            events.queue(primary, table.drain_events());
        }

        table.handle_keyboard_enter(primary);
        table.handle_key('a'.into(), Some("a".into()), Modifiers::default(), true);
        table.handle_key('b'.into(), Some("b".into()), Modifiers::default(), true);
        table.handle_keyboard_enter(companion);
        table.handle_key('c'.into(), Some("c".into()), Modifiers::default(), true);
        events.queue(primary, table.drain_events());
        events.finish_resume();

        let key = |window, ch: char| WindowEvent::Key {
            window,
            keysym: ch.into(),
            text: Some(ch.to_string()),
            modifiers: Modifiers::default(),
            pressed: true,
        };
        let mut expected = VecDeque::new();
        if unlock_confirmed {
            expected.extend([
                WindowEvent::FocusGained { window: primary },
                key(primary, 'a'),
                key(primary, 'b'),
                WindowEvent::FocusLost { window: primary },
            ]);
        }
        expected.extend([
            WindowEvent::FocusGained { window: companion },
            key(companion, 'c'),
        ]);
        assert_eq!(events.queued, expected);
        Ok(())
    }

    #[test]
    fn wayland_unlock_keeps_paired_typing_still_unread_at_confirmation() -> io::Result<()> {
        check_paired_typing_before_confirmation(false, false)
    }

    #[test]
    fn wayland_unlock_keeps_paired_typing_after_a_focus_loss_polled_earlier() -> io::Result<()> {
        check_paired_typing_before_confirmation(true, false)
    }

    #[test]
    fn wayland_unlock_keeps_paired_typing_when_confirmation_has_no_pending_events() -> io::Result<()>
    {
        check_paired_typing_before_confirmation(true, true)
    }

    fn check_paired_typing_before_confirmation(
        poll_loss: bool,
        poll_switch: bool,
    ) -> io::Result<()> {
        use wros_wayland::{Modifiers, PixelSize, WindowConfig, surface::SurfaceTable};

        let mut table = SurfaceTable::new();
        let size = PixelSize {
            width: 640,
            height: 400,
        };
        let primary = table.open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)?;
        let companion =
            table.open_window(WindowConfig::new("wros.grimoire.view-1", "Grimoire"), size)?;
        table.handle_keyboard_enter(primary);
        table.drain_events();
        let mut events = WaylandEvents {
            lock_input: Some(LockInput::default()),
            ..WaylandEvents::default()
        };

        table.handle_keyboard_leave(primary);
        if poll_loss {
            events.queue(primary, table.drain_events());
        }
        table.handle_keyboard_enter(primary);
        table.handle_key('a'.into(), Some("a".into()), Modifiers::default(), true);
        table.handle_key('b'.into(), Some("b".into()), Modifiers::default(), true);
        if poll_loss {
            events.queue(primary, table.drain_events());
        }
        table.handle_keyboard_enter(companion);
        table.handle_key('c'.into(), Some("c".into()), Modifiers::default(), true);
        if poll_switch {
            events.queue(primary, table.drain_events());
        }
        assert!(events.input_held());
        events.confirm_unlock(primary, || Ok(table.drain_events()))?;
        assert!(!events.input_held());

        let typing = events
            .queued
            .iter()
            .filter_map(|event| match event {
                WindowEvent::Key { window, text, .. } => Some((*window, text.as_deref())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            typing,
            [
                (primary, Some("a")),
                (primary, Some("b")),
                (companion, Some("c"))
            ]
        );
        Ok(())
    }

    #[test]
    fn wayland_unlock_uses_the_last_same_window_focus_return() -> io::Result<()> {
        use wros_wayland::{Modifiers, PixelSize, WindowConfig, surface::SurfaceTable};

        let mut table = SurfaceTable::new();
        let window = table.open_window(
            WindowConfig::new("wros.grimoire", "Grimoire"),
            PixelSize {
                width: 640,
                height: 400,
            },
        )?;
        table.handle_keyboard_enter(window);
        table.drain_events();
        let mut events = WaylandEvents {
            lock_input: Some(LockInput::default()),
            ..WaylandEvents::default()
        };

        table.handle_keyboard_leave(window);
        table.handle_keyboard_enter(window);
        table.handle_key('x'.into(), Some("x".into()), Modifiers::default(), true);
        events.queue(window, table.drain_events());
        table.handle_keyboard_leave(window);
        events.queue(window, table.drain_events());
        table.handle_keyboard_enter(window);
        table.handle_key('a'.into(), Some("a".into()), Modifiers::default(), true);
        events.confirm_unlock(window, || Ok(table.drain_events()))?;

        assert_eq!(
            events.queued,
            [
                WindowEvent::FocusGained { window },
                WindowEvent::Key {
                    window,
                    keysym: 'a'.into(),
                    text: Some("a".into()),
                    modifiers: Modifiers::default(),
                    pressed: true,
                },
            ]
        );
        Ok(())
    }

    #[test]
    fn wayland_unlock_drops_queued_typeahead_and_keys_before_refocus() -> io::Result<()> {
        use wros_wayland::{Modifiers, PixelSize, WindowConfig, surface::SurfaceTable};

        let window = SurfaceTable::new().open_window(
            WindowConfig::new("wros.grimoire", "Grimoire"),
            PixelSize {
                width: 640,
                height: 400,
            },
        )?;
        let mut events = WaylandEvents {
            lock_input: Some(LockInput::default()),
            ..WaylandEvents::default()
        };
        let key = |ch: char| WindowEvent::Key {
            window,
            keysym: ch.into(),
            text: Some(ch.to_string()),
            modifiers: Modifiers::default(),
            pressed: true,
        };
        events.queue(window, vec![WindowEvent::FocusGained { window }, key('x')]);
        assert_eq!(events.queued.back(), Some(&key('x')));

        // Inject a key directly because SurfaceTable already drops unfocused keys.
        events.confirm_unlock(window, || {
            Ok(vec![
                WindowEvent::FocusLost { window },
                key('y'),
                WindowEvent::FocusGained { window },
                key('a'),
            ])
        })?;
        assert_eq!(
            events.queued,
            [WindowEvent::FocusGained { window }, key('a')]
        );
        Ok(())
    }

    #[test]
    fn wayland_unlock_drops_prelock_typing_already_queued() -> io::Result<()> {
        check_delayed_wayland_unlock(true)
    }

    #[test]
    fn wayland_unlock_drops_prelock_typing_still_unread() -> io::Result<()> {
        check_delayed_wayland_unlock(false)
    }

    fn check_delayed_wayland_unlock(poll_before_exit: bool) -> io::Result<()> {
        use wros_wayland::{Modifiers, PixelSize, WindowConfig, surface::SurfaceTable};

        let mut table = SurfaceTable::new();
        let size = PixelSize {
            width: 640,
            height: 400,
        };
        let primary = table.open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)?;
        let companion =
            table.open_window(WindowConfig::new("wros.grimoire.view-1", "Grimoire"), size)?;
        table.handle_keyboard_enter(primary);
        table.drain_events();
        let mut events = WaylandEvents {
            lock_input: Some(LockInput::default()),
            ..WaylandEvents::default()
        };

        table.handle_keyboard_enter(companion);
        table.handle_key('y'.into(), Some("y".into()), Modifiers::default(), true);
        if poll_before_exit {
            events.queue(primary, table.drain_events());
            assert!(matches!(
                events.queued.back(),
                Some(WindowEvent::Key { text: Some(text), .. }) if text == "y"
            ));
        }

        // The wait loop sees the helper exit before polling a return to a different window.
        table.handle_keyboard_leave(companion);
        table.handle_close_request(companion);
        table.handle_keyboard_enter(primary);
        table.handle_key('a'.into(), Some("a".into()), Modifiers::default(), true);
        events.confirm_unlock(primary, || Ok(table.drain_events()))?;
        assert_eq!(
            events.queued,
            [WindowEvent::CloseRequested { window: companion }]
        );

        table.handle_keyboard_enter(companion);
        table.handle_key('b'.into(), Some("b".into()), Modifiers::default(), true);
        events.queue(primary, table.drain_events());

        let key = |window, ch: char| WindowEvent::Key {
            window,
            keysym: ch.into(),
            text: Some(ch.to_string()),
            modifiers: Modifiers::default(),
            pressed: true,
        };
        assert_eq!(
            events.queued,
            [
                WindowEvent::CloseRequested { window: companion },
                WindowEvent::FocusLost { window: primary },
                WindowEvent::FocusGained { window: companion },
                key(companion, 'b'),
            ]
        );
        Ok(())
    }

    #[test]
    fn arming_wayland_lock_preserves_lifecycle_events_and_drops_stale_input() {
        use wros_wayland::{
            Modifiers, PixelSize, PointerButton, WindowConfig, surface::SurfaceTable,
        };

        let mut table = SurfaceTable::new();
        let size = PixelSize {
            width: 640,
            height: 400,
        };
        let primary = table
            .open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)
            .unwrap();
        let companion = table
            .open_window(WindowConfig::new("wros.grimoire.view-1", "Grimoire"), size)
            .unwrap();
        table.handle_configure(primary, PixelSize { width: 800, ..size });
        table.handle_keyboard_enter(primary);
        table.handle_key('x'.into(), Some("x".into()), Modifiers::default(), true);
        let mut queued = VecDeque::from(table.drain_events());
        table.handle_keyboard_enter(companion);
        table.handle_key('y'.into(), Some("y".into()), Modifiers::default(), true);
        table.handle_pointer_enter(companion, 8.0, 8.0);
        table.handle_pointer_button(PointerButton::Left, true);
        table.handle_pointer_leave(companion);
        table.handle_close_request(companion);
        table.handle_frame_done(primary);
        let mut pending = table.drain_events();

        let mut handoff = LockInput::arm(&mut queued, &mut pending);
        assert!(matches!(
            queued.make_contiguous(),
            [WindowEvent::Resized { window, .. }] if *window == primary
        ));
        assert_eq!(
            pending,
            [
                WindowEvent::CloseRequested { window: companion },
                WindowEvent::FrameDone { window: primary },
            ]
        );
        for event in pending {
            if handoff.accepts(&event) {
                queued.push_back(event);
            }
        }
        table.handle_keyboard_leave(companion);
        for event in table.drain_events() {
            assert!(matches!(event, WindowEvent::FocusLost { .. }));
            assert!(handoff.accepts(&event));
        }
        assert!(queued.contains(&WindowEvent::CloseRequested { window: companion }));
    }

    #[test]
    fn wayland_housekeeping_keeps_waiting_for_input() {
        let mut events = [Err(RecvTimeoutError::Timeout), Ok('x')].into_iter();
        let result = wait_for_wayland_input(Duration::from_secs(1), |_| events.next().unwrap());
        assert_eq!(result, Ok('x'));
    }

    #[test]
    fn wayland_nonblocking_wait_polls_once() {
        let mut polls = [Err::<(), _>(RecvTimeoutError::Timeout)].into_iter();
        let result = wait_for_wayland_input(Duration::ZERO, |_| polls.next().unwrap());
        assert_eq!(result, Err(RecvTimeoutError::Timeout));
        assert_eq!(polls.next(), None);
    }

    #[test]
    fn wayland_frame_matches_native_tiles_and_clock() {
        use ratatui::style::Color;
        use wros_graphics::{
            TextSize, clock,
            unifont::{CELL_HEIGHT, CELL_WIDTH, TILES, TILES_LIT},
        };
        use wros_wayland::{PixelSize, WindowConfig, shm::buffer_bytes, surface::SurfaceTable};

        let inks = [
            [201, 169, 86],
            [40, 62, 90],
            [240, 239, 230],
            [110, 160, 230],
        ];
        let symbols = TILES[1]
            .into_iter()
            .chain(TILES_LIT[0])
            .map(|ch| ch.to_string());
        let cells: Vec<_> = symbols
            .chain(clock::symbols(9, 43, 20, inks))
            .map(|symbol| {
                let mut cell = Cell::default();
                cell.set_symbol(&symbol);
                cell.fg = Color::Rgb(190, 152, 50);
                cell.bg = Color::Rgb(20, 22, 30);
                cell
            })
            .collect();
        let draw_cells = || (0u16..).zip(&cells).map(|(x, cell)| (x, 0, cell));
        let columns = u16::try_from(cells.len()).unwrap();
        let size = PixelSize {
            width: u32::try_from(usize::from(columns) * CELL_WIDTH).unwrap(),
            height: u32::try_from(CELL_HEIGHT).unwrap(),
        };

        let mut native = TextSize::Writing.raster(columns, 1);
        native.draw(draw_cells()).unwrap();
        native.flush().unwrap();
        let native_pixels: Vec<_> = native
            .rgb_pixmap
            .data()
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [b, g, r, 0xff])
            .collect();

        let mut surfaces = SurfaceTable::new();
        let window = surfaces
            .open_window(WindowConfig::new("wros.grimoire", "Grimoire"), size)
            .unwrap();
        let raster = &mut surfaces.window_mut(window).unwrap().raster;
        raster.draw(draw_cells()).unwrap();
        raster.flush().unwrap();
        let mut frame = vec![0; buffer_bytes(size).unwrap()];
        assert_eq!(
            surfaces.render_into_slot(window, &mut frame).unwrap(),
            Some(0)
        );
        assert_eq!(frame, native_pixels);
        let [r, g, b] = inks[3];
        assert!(frame.as_chunks::<4>().0.contains(&[b, g, r, 0xff]));
    }
}
