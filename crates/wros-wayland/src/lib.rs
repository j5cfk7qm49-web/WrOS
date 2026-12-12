#![warn(clippy::print_stdout, clippy::print_stderr)]

//! Shared multi-window Wayland SHM presenter for WrOS.
//!
//! Renders `wros_graphics::Pixels` frames onto one or more `xdg_toplevel` surfaces
//! in a single process, with independent `wl_shm` double-buffering, stable `app_id`
//! identities, and focused keyboard/pointer routing. Contains no Grimoire-specific code.
//!
//! # Layer-shell bars and overlays
//!
//! For the shared WrOS bar the presenter also speaks `zwlr_layer_shell_v1`. The surfaces
//! are ordinary presenter windows: they get a `WindowId`, draw into `window_mut(id).raster`
//! and `present(id)` exactly like a toplevel, and their keys and pointer input arrive as the
//! same `WindowEvent`s.
//!
//! - `Presenter::layer_shell_support()` returns `LayerShellSupport::Absent` when the
//!   compositor lacks the protocol. That is a normal value, not an error: fall back to
//!   per-view bars. `open_bar` and `open_overlay` then fail with `ErrorKind::Unsupported`.
//! - `Presenter::outputs()` lists announced outputs (`OutputInfo`: id, connector name,
//!   scale). `take_output_changes()` reports `OutputChange::Added` and `Removed`.
//! - `open_bar(output, BarEdge::Top | Bottom, height)` makes a full-width bar on the top
//!   layer, anchored to that edge, with an exclusive zone equal to `height` (so sway tiles
//!   windows between the bars) and no keyboard focus. The width comes from the compositor;
//!   wait for `WindowEvent::Resized` or `is_configured(id)` before drawing, because the
//!   raster is resized to the configured size.
//! - `open_overlay(output, PixelRect)` makes an overlay-layer surface at an output-local
//!   rectangle with `on_demand` keyboard interactivity (layer-shell version 4 or later,
//!   otherwise `Unsupported`). Esc is just another `WindowEvent::Key`; the caller decides to
//!   `close_window(id)`.
//! - When the compositor closes a layer surface, or its output is unplugged, the surface
//!   and its buffers are dropped at once and the caller sees `WindowEvent::CloseRequested`
//!   for it. Calling `close_window` on it afterwards, or `present`, does nothing.
//!
//! Layer surfaces use a scale-1 buffer; the compositor scales them on HiDPI outputs.
//! Try it under sway with `cargo run -p wros-wayland --example layer_bar`.

#[cfg(target_os = "linux")]
pub mod client;
pub mod image;
pub mod layer;
#[cfg(target_os = "linux")]
pub mod lock;
pub mod shm;
pub mod surface;

#[cfg(test)]
mod tests;

#[cfg(target_os = "linux")]
pub use client::WaylandPresenter as Presenter;
pub use layer::{BarEdge, LayerShellSupport, OutputChange, OutputId, OutputInfo, PixelRect};

/// Stable identifier for a toplevel surface managed by a presenter instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub(crate) u64);

impl WindowId {
    pub fn raw(self) -> u64 {
        self.0
    }
}

/// Configuration for a Wayland `xdg_toplevel` surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowConfig {
    pub app_id: String,
    pub title: String,
}

impl WindowConfig {
    pub fn new(app_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            title: title.into(),
        }
    }

    /// WrOS `app_id` strings are non-empty ASCII reverse-domain names such as
    /// `wros.grimoire`, `wros.greeter`, or `wros.installer`.
    pub fn is_valid_app_id(app_id: &str) -> bool {
        if app_id.is_empty() || app_id.len() > 128 {
            return false;
        }
        let mut bytes = app_id.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !first.is_ascii_alphanumeric() {
            return false;
        }
        bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }
}

/// Physical pixel dimensions of a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

/// Terminal grid dimensions of a surface in Unifont cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellSize {
    pub columns: u16,
    pub rows: u16,
}

/// Zero-based cell coordinates on a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPos {
    pub column: u16,
    pub row: u16,
}

/// Active keyboard modifier state from XKB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

/// Pointer button identifier mapped from Linux input button codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Middle,
    Right,
    Other(u32),
}

impl PointerButton {
    pub fn from_linux_code(code: u32) -> Self {
        match code {
            0x110 => Self::Left,
            0x111 => Self::Right,
            0x112 => Self::Middle,
            other => Self::Other(other),
        }
    }
}

/// Events delivered per window to the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowEvent {
    Resized {
        window: WindowId,
        size: CellSize,
        pixels: PixelSize,
    },
    FocusGained {
        window: WindowId,
    },
    FocusLost {
        window: WindowId,
    },
    CloseRequested {
        window: WindowId,
    },
    FrameDone {
        window: WindowId,
    },
    Key {
        window: WindowId,
        keysym: u32,
        text: Option<String>,
        modifiers: Modifiers,
        pressed: bool,
    },
    PointerMove {
        window: WindowId,
        cell: CellPos,
        pixel: (i32, i32),
    },
    PointerLeft {
        window: WindowId,
    },
    PointerButton {
        window: WindowId,
        button: PointerButton,
        pressed: bool,
        cell: CellPos,
    },
    PointerScroll {
        window: WindowId,
        vertical: i32,
        horizontal: i32,
        cell: CellPos,
    },
}

impl WindowEvent {
    pub fn window(&self) -> WindowId {
        match *self {
            Self::Resized { window, .. }
            | Self::FocusGained { window }
            | Self::FocusLost { window }
            | Self::CloseRequested { window }
            | Self::FrameDone { window }
            | Self::PointerLeft { window }
            | Self::Key { window, .. }
            | Self::PointerMove { window, .. }
            | Self::PointerButton { window, .. }
            | Self::PointerScroll { window, .. } => window,
        }
    }
}

/// Translate a presenter `WindowEvent` into a Ratatui crossterm `Event` so existing
/// Ratatui clients keep their event loops unchanged.
pub fn to_crossterm_event(event: &WindowEvent) -> Option<ratatui::crossterm::event::Event> {
    use ratatui::crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    };

    match event {
        WindowEvent::Resized { size, .. } => Some(Event::Resize(size.columns, size.rows)),
        WindowEvent::FocusGained { .. } => Some(Event::FocusGained),
        WindowEvent::FocusLost { .. } => Some(Event::FocusLost),
        WindowEvent::Key {
            keysym,
            text,
            modifiers,
            pressed,
            ..
        } => {
            let mut mods = KeyModifiers::NONE;
            if modifiers.shift {
                mods |= KeyModifiers::SHIFT;
            }
            if modifiers.ctrl {
                mods |= KeyModifiers::CONTROL;
            }
            if modifiers.alt {
                mods |= KeyModifiers::ALT;
            }
            if modifiers.logo {
                mods |= KeyModifiers::SUPER;
            }
            let code = match *keysym {
                0xff0d | 0xff8d => KeyCode::Enter,
                0xff1b => KeyCode::Esc,
                0xff08 => KeyCode::Backspace,
                0xff09 => KeyCode::Tab,
                0xfe20 => KeyCode::BackTab,
                0xff50 => KeyCode::Home,
                0xff51 => KeyCode::Left,
                0xff52 => KeyCode::Up,
                0xff53 => KeyCode::Right,
                0xff54 => KeyCode::Down,
                0xff55 => KeyCode::PageUp,
                0xff56 => KeyCode::PageDown,
                0xff57 => KeyCode::End,
                0xffff => KeyCode::Delete,
                0xff63 => KeyCode::Insert,
                0xffbe..=0xffc9 => {
                    let n = u8::try_from(*keysym - 0xffbe + 1).unwrap_or(1);
                    KeyCode::F(n)
                }
                _ => {
                    let ch = text
                        .as_deref()
                        .and_then(|s| s.chars().find(|c| !c.is_control()))
                        .or_else(|| {
                            if (0x20..=0x7e).contains(keysym) {
                                char::from_u32(*keysym)
                            } else {
                                None
                            }
                        })?;
                    KeyCode::Char(ch)
                }
            };
            let kind = if *pressed {
                KeyEventKind::Press
            } else {
                KeyEventKind::Release
            };
            Some(Event::Key(KeyEvent::new_with_kind(code, mods, kind)))
        }
        WindowEvent::PointerMove { cell, .. } => Some(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: cell.column,
            row: cell.row,
            modifiers: KeyModifiers::NONE,
        })),
        WindowEvent::PointerButton {
            button,
            pressed,
            cell,
            ..
        } => {
            let mb = match button {
                PointerButton::Left => MouseButton::Left,
                PointerButton::Right => MouseButton::Right,
                PointerButton::Middle => MouseButton::Middle,
                PointerButton::Other(_) => return None,
            };
            let kind = if *pressed {
                MouseEventKind::Down(mb)
            } else {
                MouseEventKind::Up(mb)
            };
            Some(Event::Mouse(MouseEvent {
                kind,
                column: cell.column,
                row: cell.row,
                modifiers: KeyModifiers::NONE,
            }))
        }
        WindowEvent::PointerScroll { vertical, cell, .. } => {
            let kind = if *vertical > 0 {
                MouseEventKind::ScrollDown
            } else if *vertical < 0 {
                MouseEventKind::ScrollUp
            } else {
                return None;
            };
            Some(Event::Mouse(MouseEvent {
                kind,
                column: cell.column,
                row: cell.row,
                modifiers: KeyModifiers::NONE,
            }))
        }
        WindowEvent::CloseRequested { .. }
        | WindowEvent::FrameDone { .. }
        | WindowEvent::PointerLeft { .. } => None,
    }
}
