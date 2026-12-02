use ratatui::{
    backend::{ClearType, WindowSize},
    buffer::Cell,
    layout::{Position, Size},
};
use std::io;

#[cfg(all(target_os = "linux", feature = "gui-drm"))]
type Tty = wros_graphics::Screen<io::Stdout>;
#[cfg(not(all(target_os = "linux", feature = "gui-drm")))]
type Tty = ratatui::backend::CrosstermBackend<io::Stdout>;

#[cfg(target_os = "linux")]
pub struct WaylandState {
    presenter: wros_wayland::Presenter,
    queued: std::collections::VecDeque<ratatui::crossterm::event::Event>,
    ready_marked: bool,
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
        })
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
        wait: std::time::Duration,
    ) -> Result<io::Result<ratatui::crossterm::event::Event>, std::sync::mpsc::RecvTimeoutError>
    {
        if let Some(ev) = self.queued.pop_front() {
            return Ok(Ok(ev));
        }
        match self.presenter.poll_events(wait) {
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
        delegate!(self, clear_region, kind)
    }
    fn size(&self) -> io::Result<Size> {
        delegate!(self, size)
    }
    fn window_size(&mut self) -> io::Result<WindowSize> {
        delegate!(self, window_size)
    }
    fn flush(&mut self) -> io::Result<()> {
        let res = delegate!(self, flush);
        #[cfg(target_os = "linux")]
        if let Self::Wayland(wl) = self {
            wl.maybe_mark_ready();
        }
        res
    }
}
