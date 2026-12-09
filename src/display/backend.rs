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
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

#[cfg(all(target_os = "linux", feature = "gui-drm"))]
type Tty = wros_graphics::Screen<io::Stdout>;
#[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
type Tty = ratatui::backend::CrosstermBackend<io::Stdout>;

#[cfg(target_os = "linux")]
pub struct WaylandState {
    presenter: wros_wayland::Presenter,
    queued: std::collections::VecDeque<ratatui::crossterm::event::Event>,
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
        Ok(Self {
            presenter,
            queued: std::collections::VecDeque::new(),
            ready_marked: false,
            frame_changed: true,
            pictures: Default::default(),
        })
    }

    fn draw<'a, I>(&mut self, cells: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut cells = cells.peekable();
        self.frame_changed |= cells.peek().is_some();
        self.presenter.draw(cells)
    }

    fn clear_region(&mut self, kind: ClearType) -> io::Result<()> {
        self.frame_changed = true;
        self.presenter.clear_region(kind)
    }

    fn flush(&mut self) -> io::Result<()> {
        let Some(id) = self.presenter.primary_window() else {
            return Ok(());
        };
        if let Some(slot) = self.presenter.window_mut(id) {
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
            let _ = self.presenter.present(id)?;
            self.frame_changed = false;
        }
        self.maybe_mark_ready();
        Ok(())
    }

    fn maybe_mark_ready(&mut self) {
        if !self.ready_marked
            && self
                .presenter
                .primary_window()
                .is_some_and(|id| self.presenter.first_frame_committed(id))
        {
            crate::session::mark_ready();
            self.ready_marked = true;
        }
    }

    fn receive(
        &mut self,
        wait: Duration,
    ) -> Result<io::Result<ratatui::crossterm::event::Event>, RecvTimeoutError> {
        wait_for_wayland_input(wait, |remaining| self.receive_once(remaining))
    }

    fn receive_once(
        &mut self,
        wait: Duration,
    ) -> Result<io::Result<ratatui::crossterm::event::Event>, RecvTimeoutError> {
        if let Some(ev) = self.queued.pop_front() {
            return Ok(Ok(ev));
        }
        // poll(2) uses whole milliseconds. A positive sub-millisecond wait still blocks.
        let timeout = if wait.is_zero() {
            wait
        } else {
            wait.max(Duration::from_millis(1))
        };
        match self.presenter.poll_events(timeout) {
            Ok(events) => {
                for ev in &events {
                    match ev {
                        wros_wayland::WindowEvent::FrameDone { .. } => {
                            self.maybe_mark_ready();
                        }
                        wros_wayland::WindowEvent::CloseRequested { .. } => {
                            return Err(std::sync::mpsc::RecvTimeoutError::Disconnected);
                        }
                        _ => {
                            if let Some(ct) = wros_wayland::to_crossterm_event(ev) {
                                self.queued.push_back(ct);
                            }
                        }
                    }
                }
                self.queued
                    .pop_front()
                    .map(Ok)
                    .ok_or(std::sync::mpsc::RecvTimeoutError::Timeout)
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
            Self::Wayland(wl) => wl.presenter.drain_input(),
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
            Self::Wayland(wl) => wl.presenter.drain_input(),
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(window) => window.paused(false),
            Self::Tty(_) => Ok(()),
        }
    }

    pub fn receive(
        &mut self,
        wait: std::time::Duration,
    ) -> Result<io::Result<ratatui::crossterm::event::Event>, std::sync::mpsc::RecvTimeoutError>
    {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland(wl) => wl.receive(wait),
            #[cfg(all(target_os = "linux", feature = "gui-wgpu"))]
            Self::Window(window) => window.receive(wait),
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
                let _ = wl
                    .presenter
                    .poll_events(std::time::Duration::from_millis(50));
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
            Backend::Wayland(wl) => wl.presenter.$method($($arg),*),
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
