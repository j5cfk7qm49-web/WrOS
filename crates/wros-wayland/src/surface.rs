//! Multi-window surface state, focus tracking, and input routing.

use crate::{
    CellPos, CellSize, Modifiers, PixelSize, PointerButton, WindowConfig, WindowEvent, WindowId,
    shm::{BufferRing, blit_pixels_xrgb8888, cells_for_pixels, clear_cells, pixel_to_cell},
};
use std::{collections::BTreeMap, io};
use wros_graphics::{Pixels, TextSize};

/// Default logical dimensions for a newly opened surface before its first configure.
pub const DEFAULT_PIXELS: PixelSize = PixelSize {
    width: 640,
    height: 400,
};

/// Per-window rendering and input state for one `xdg_toplevel` surface.
pub struct SurfaceSlot {
    pub id: WindowId,
    pub config: WindowConfig,
    pub pixels_size: PixelSize,
    pub cell_size: CellSize,
    pub scale: u32,
    pub raster: Pixels,
    pub images: Vec<crate::image::Placement>,
    /// Cells nothing is drawn on, where what is under the surface shows through.
    /// Only an overlay's buffer can be seen through.
    pub holes: Vec<CellPos>,
    pub ring: BufferRing,
    pub focused: bool,
    pub pointer_cell: CellPos,
    pub close_requested: bool,
    pub presented_frames: u64,
    pub completed_frames: u64,
    pub pending_present: bool,
}

impl SurfaceSlot {
    fn new(id: WindowId, config: WindowConfig, pixels_size: PixelSize) -> Self {
        let cell_size = cells_for_pixels(pixels_size);
        let raster = TextSize::Writing.raster(cell_size.columns, cell_size.rows);
        Self {
            id,
            config,
            pixels_size,
            cell_size,
            scale: 1,
            raster,
            images: Vec::new(),
            holes: Vec::new(),
            ring: BufferRing::new(),
            focused: false,
            pointer_cell: CellPos { column: 0, row: 0 },
            close_requested: false,
            presented_frames: 0,
            completed_frames: 0,
            pending_present: false,
        }
    }

    /// Resize the surface and reallocate its `Pixels` raster when dimensions change.
    pub fn resize(&mut self, pixels_size: PixelSize) -> bool {
        if pixels_size.width == 0 || pixels_size.height == 0 || pixels_size == self.pixels_size {
            return false;
        }
        self.pixels_size = pixels_size;
        self.cell_size = cells_for_pixels(pixels_size);
        self.raster = TextSize::Writing.raster(self.cell_size.columns, self.cell_size.rows);
        self.images.clear();
        self.holes.clear();
        true
    }

    /// Clear cells of the raster, for every window drawn through Wayland.
    pub fn clear_region(&mut self, kind: ratatui::backend::ClearType) {
        wros_graphics::clear_region(&mut self.raster, kind);
    }

    /// Update the output integer scale factor (`>= 1`).
    pub fn set_scale(&mut self, scale: u32) {
        self.scale = scale.max(1);
    }

    /// Record a completed compositor `wl_surface.frame` callback.
    pub fn mark_frame_done(&mut self) {
        self.completed_frames = self.completed_frames.saturating_add(1);
    }
}

/// Manages one or more toplevel surfaces in a single process, keeping each window's
/// `app_id`, `Pixels`, buffer ring, focus state, and event stream independent.
#[derive(Default)]
pub struct SurfaceTable {
    next_id: u64,
    windows: BTreeMap<u64, SurfaceSlot>,
    keyboard_focus: Option<WindowId>,
    pointer_focus: Option<WindowId>,
    pending_events: Vec<WindowEvent>,
}

impl SurfaceTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a new toplevel surface with a validated `app_id`.
    pub fn open_window(
        &mut self,
        config: WindowConfig,
        initial_pixels: PixelSize,
    ) -> io::Result<WindowId> {
        if !WindowConfig::is_valid_app_id(&config.app_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid Wayland app_id",
            ));
        }
        self.next_id = self.next_id.saturating_add(1);
        let id = WindowId(self.next_id);
        let pixels = if initial_pixels.width == 0 || initial_pixels.height == 0 {
            DEFAULT_PIXELS
        } else {
            initial_pixels
        };
        self.windows
            .insert(id.0, SurfaceSlot::new(id, config, pixels));
        Ok(id)
    }

    pub fn close_window(&mut self, id: WindowId) -> Option<SurfaceSlot> {
        if self.keyboard_focus == Some(id) {
            self.keyboard_focus = None;
        }
        if self.pointer_focus == Some(id) {
            self.pointer_focus = None;
            self.pending_events
                .push(WindowEvent::PointerLeft { window: id });
        }
        self.windows.remove(&id.0)
    }

    pub fn window(&self, id: WindowId) -> Option<&SurfaceSlot> {
        self.windows.get(&id.0)
    }

    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut SurfaceSlot> {
        self.windows.get_mut(&id.0)
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    pub fn keyboard_focus(&self) -> Option<WindowId> {
        self.keyboard_focus
    }

    pub fn pointer_focus(&self) -> Option<WindowId> {
        self.pointer_focus
    }

    /// Acquire a free SHM slot for `id` and pack its current `Pixels` into `dst`.
    /// Returns `Ok(None)` when both buffers for `id` are still in flight.
    pub fn render_into_slot(&mut self, id: WindowId, dst: &mut [u8]) -> io::Result<Option<usize>> {
        let Some(slot) = self.windows.get_mut(&id.0) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "unknown window id"));
        };
        let Some(buf_index) = slot.ring.acquire() else {
            slot.pending_present = true;
            return Ok(None);
        };
        if !blit_pixels_xrgb8888(&slot.raster, slot.pixels_size, dst) {
            slot.ring.release(buf_index);
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SHM buffer too small for surface dimensions",
            ));
        }
        crate::image::composite(&slot.images, slot.pixels_size, dst);
        clear_cells(&slot.holes, slot.pixels_size, dst);
        slot.presented_frames = slot.presented_frames.saturating_add(1);
        slot.pending_present = false;
        Ok(Some(buf_index))
    }

    pub fn mark_pending_present(&mut self, id: WindowId) {
        if let Some(slot) = self.windows.get_mut(&id.0) {
            slot.pending_present = true;
        }
    }

    pub fn pending_present_windows(&self) -> Vec<WindowId> {
        self.windows
            .values()
            .filter(|slot| slot.pending_present)
            .map(|slot| slot.id)
            .collect()
    }

    pub fn release_buffer(&mut self, id: WindowId, buf_index: usize) {
        if let Some(slot) = self.windows.get_mut(&id.0) {
            slot.ring.release(buf_index);
        }
    }

    pub fn handle_configure(&mut self, id: WindowId, pixels: PixelSize) {
        if let Some(slot) = self.windows.get_mut(&id.0)
            && slot.resize(pixels)
        {
            self.pending_events.push(WindowEvent::Resized {
                window: id,
                size: slot.cell_size,
                pixels: slot.pixels_size,
            });
        }
    }

    pub fn handle_close_request(&mut self, id: WindowId) {
        if let Some(slot) = self.windows.get_mut(&id.0) {
            slot.close_requested = true;
            self.pending_events
                .push(WindowEvent::CloseRequested { window: id });
        }
    }

    pub fn handle_frame_done(&mut self, id: WindowId) {
        if let Some(slot) = self.windows.get_mut(&id.0) {
            slot.mark_frame_done();
            self.pending_events
                .push(WindowEvent::FrameDone { window: id });
        }
    }

    pub fn handle_keyboard_enter(&mut self, id: WindowId) {
        if let Some(previous) = self.keyboard_focus
            && previous != id
        {
            self.handle_keyboard_leave(previous);
        }
        if let Some(slot) = self.windows.get_mut(&id.0) {
            slot.focused = true;
            self.keyboard_focus = Some(id);
            self.pending_events
                .push(WindowEvent::FocusGained { window: id });
        }
    }

    pub fn handle_keyboard_leave(&mut self, id: WindowId) {
        if self.keyboard_focus == Some(id) {
            self.keyboard_focus = None;
        }
        if let Some(slot) = self.windows.get_mut(&id.0)
            && slot.focused
        {
            slot.focused = false;
            self.pending_events
                .push(WindowEvent::FocusLost { window: id });
        }
    }

    /// Route a key event only if a surface currently holds keyboard focus.
    pub fn handle_key(
        &mut self,
        keysym: u32,
        text: Option<String>,
        modifiers: Modifiers,
        pressed: bool,
    ) {
        let Some(window) = self.keyboard_focus else {
            return;
        };
        let Some(slot) = self.windows.get(&window.0) else {
            return;
        };
        if !slot.focused {
            return;
        }
        self.pending_events.push(WindowEvent::Key {
            window,
            keysym,
            text,
            modifiers,
            pressed,
        });
    }

    pub fn handle_pointer_enter(&mut self, id: WindowId, x: f64, y: f64) {
        if let Some(slot) = self.windows.get_mut(&id.0) {
            self.pointer_focus = Some(id);
            let cell = pixel_to_cell(x, y, slot.cell_size);
            slot.pointer_cell = cell;
            self.pending_events.push(WindowEvent::PointerMove {
                window: id,
                cell,
                pixel: (x.round() as i32, y.round() as i32),
            });
        }
    }

    pub fn handle_pointer_leave(&mut self, id: WindowId) {
        if self.pointer_focus == Some(id) {
            self.pointer_focus = None;
            self.pending_events
                .push(WindowEvent::PointerLeft { window: id });
        }
    }

    pub fn handle_pointer_motion(&mut self, x: f64, y: f64) {
        let Some(window) = self.pointer_focus else {
            return;
        };
        if let Some(slot) = self.windows.get_mut(&window.0) {
            let cell = pixel_to_cell(x, y, slot.cell_size);
            slot.pointer_cell = cell;
            self.pending_events.push(WindowEvent::PointerMove {
                window,
                cell,
                pixel: (x.round() as i32, y.round() as i32),
            });
        }
    }

    pub fn handle_pointer_button(&mut self, button: PointerButton, pressed: bool) {
        let Some(window) = self.pointer_focus else {
            return;
        };
        if let Some(slot) = self.windows.get(&window.0) {
            self.pending_events.push(WindowEvent::PointerButton {
                window,
                button,
                pressed,
                cell: slot.pointer_cell,
            });
        }
    }

    pub fn handle_pointer_scroll(&mut self, vertical: i32, horizontal: i32) {
        let Some(window) = self.pointer_focus else {
            return;
        };
        if let Some(slot) = self.windows.get(&window.0) {
            self.pending_events.push(WindowEvent::PointerScroll {
                window,
                vertical,
                horizontal,
                cell: slot.pointer_cell,
            });
        }
    }

    /// Discard queued keyboard and pointer events while retaining lifecycle events.
    pub fn drain_input(&mut self) {
        self.pending_events.retain(|ev| {
            !matches!(
                ev,
                WindowEvent::Key { .. }
                    | WindowEvent::PointerMove { .. }
                    | WindowEvent::PointerButton { .. }
                    | WindowEvent::PointerScroll { .. }
            )
        });
    }

    pub fn drain_events(&mut self) -> Vec<WindowEvent> {
        std::mem::take(&mut self.pending_events)
    }
}
