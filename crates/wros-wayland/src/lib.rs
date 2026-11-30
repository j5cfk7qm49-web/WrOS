#![warn(clippy::print_stdout, clippy::print_stderr)]

//! Shared multi-window Wayland SHM presenter for WrOS.
//!
//! Renders `wros_graphics::Pixels` frames onto one or more `xdg_toplevel` surfaces
//! in a single process, with independent `wl_shm` double-buffering, stable `app_id`
//! identities, and focused keyboard/pointer routing. Contains no Grimoire-specific code.

#[cfg(target_os = "linux")]
pub mod client;
pub mod shm;
pub mod surface;

#[cfg(test)]
mod tests;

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
