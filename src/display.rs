//! The normal terminal build and the installed graphical writing screen.

mod backend;
#[cfg(target_os = "linux")]
mod bars;
#[cfg(target_os = "linux")]
pub mod desk;
#[cfg(target_os = "linux")]
mod sway;
#[cfg(target_os = "linux")]
pub(crate) use sway::move_divider_shares;
pub type Terminal = ratatui::Terminal<backend::Backend>;

#[cfg(target_os = "linux")]
pub type FramePictures = Vec<wros_wayland::image::Placement>;
#[cfg(not(target_os = "linux"))]
pub struct FramePictures;

#[cfg(target_os = "linux")]
pub enum InputEvent {
    Terminal(ratatui::crossterm::event::Event),
    Wayland(wros_wayland::WindowEvent),
}

#[cfg(target_os = "linux")]
pub fn frame_pictures(
    terminal: &Terminal,
) -> Option<std::rc::Rc<std::cell::RefCell<FramePictures>>> {
    match terminal.backend() {
        backend::Backend::Wayland(state) => Some(state.pictures.clone()),
        _ => None,
    }
}

pub fn init() -> std::io::Result<Terminal> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WROS_SESSION").is_some_and(|v| v == "wayland") {
        return ratatui::Terminal::new(backend::Backend::wayland()?);
    }
    use ratatui::crossterm::{
        execute,
        terminal::{EnterAlternateScreen, enable_raw_mode},
    };
    let result = (|| {
        enable_raw_mode()?;
        execute!(std::io::stdout(), EnterAlternateScreen)?;
        ratatui::Terminal::new(backend::Backend::tty()?)
    })();
    if result.is_err() {
        ratatui::restore();
    }
    result
}

pub fn graphical(terminal: &Terminal) -> bool {
    terminal.backend().graphical()
}

/// The console's Unicode map says whether the small disclosure triangle can be drawn.
pub(crate) fn console_has_bar_cue() -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Pair {
            unicode: u16,
            font_pos: u16,
        }
        #[repr(C)]
        struct Map {
            count: u16,
            entries: *mut Pair,
        }
        let Ok(tty) = std::fs::File::open("/dev/tty") else {
            return false;
        };
        const GIO_UNIMAP: libc::c_ulong = 0x4B66;
        let mut pairs = vec![
            Pair {
                unicode: 0,
                font_pos: 0
            };
            usize::from(u16::MAX)
        ];
        let mut map = Map {
            count: u16::MAX,
            entries: pairs.as_mut_ptr(),
        };
        // GIO_UNIMAP fills the C descriptor and at most count entries in the supplied buffer.
        let ok = unsafe { libc::ioctl(tty.as_raw_fd(), GIO_UNIMAP, &mut map) } == 0;
        ok && pairs[..usize::from(map.count)]
            .iter()
            .any(|pair| pair.unicode == 0x25B4)
    }
    #[cfg(not(target_os = "linux"))]
    false
}

#[cfg(target_os = "linux")]
pub fn start_input(terminal: &Terminal) -> std::io::Result<Option<wros_input::Input>> {
    if graphical(terminal) {
        return Ok(None);
    }
    let executable = std::env::current_exe()?;
    Ok(Some(wros_input::Input::start(&executable)?))
}

pub fn suspend(terminal: &mut Terminal) -> std::io::Result<()> {
    if graphical(terminal) {
        terminal.hide_cursor()?;
        terminal.draw(|_| {})?;
    }
    terminal.backend_mut().suspend()
}

pub fn resume(terminal: &mut Terminal) -> std::io::Result<()> {
    if graphical(terminal) {
        terminal.backend_mut().resume_window()?;
    } else {
        *terminal = init()?;
    }
    terminal.clear()
}

#[cfg(target_os = "linux")]
pub fn receive(
    terminal: &mut Terminal,
    input: &Option<wros_input::Input>,
    wait: std::time::Duration,
) -> Result<std::io::Result<InputEvent>, std::sync::mpsc::RecvTimeoutError> {
    let Some(input) = input else {
        return terminal.backend_mut().receive(wait);
    };
    input
        .recv_timeout(wait)
        .map(|event| event.map(InputEvent::Terminal))
}

#[cfg(target_os = "linux")]
pub fn wait_for(
    terminal: &mut Terminal,
    child: &mut std::process::Child,
) -> std::io::Result<std::process::ExitStatus> {
    wait_with(terminal, child, &mut || {})
}

/// `wait_for`, calling `each` several times a second meanwhile.
#[cfg(target_os = "linux")]
pub fn wait_with(
    terminal: &mut Terminal,
    child: &mut std::process::Child,
    each: &mut dyn FnMut(),
) -> std::io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        terminal.backend_mut().service_locked()?;
        each();
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) use bars::exercise_popup;
