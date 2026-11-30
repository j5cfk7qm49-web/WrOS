//! Linux Wayland client backed by `wl_shm`, `xdg_shell`, `wl_seat`, and `xkbcommon`.

use crate::{
    Modifiers, PixelSize, PointerButton, WindowConfig, WindowEvent, WindowId,
    shm::{BUFFER_COUNT, buffer_bytes, stride_bytes},
    surface::{DEFAULT_PIXELS, SurfaceSlot, SurfaceTable},
};
use memmap2::{MmapMut, MmapOptions};
use std::{
    collections::HashMap,
    fs::File,
    io,
    os::fd::{AsFd, AsRawFd, FromRawFd},
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use xkbcommon::xkb;

struct ShmPool {
    _file: File,
    mmap: MmapMut,
    pool: wl_shm_pool::WlShmPool,
    buffers: [wl_buffer::WlBuffer; BUFFER_COUNT],
    size: PixelSize,
    frame_bytes: usize,
}

impl ShmPool {
    fn create(
        shm: &wl_shm::WlShm,
        window_id: WindowId,
        size: PixelSize,
        qh: &QueueHandle<ClientState>,
    ) -> io::Result<Self> {
        let frame_bytes = buffer_bytes(size)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "frame size overflow"))?;
        let total_bytes = frame_bytes
            .checked_mul(BUFFER_COUNT)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "pool size overflow"))?;
        let stride = stride_bytes(size.width)
            .and_then(|s| i32::try_from(s).ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "stride overflow"))?;
        let width_i32 = i32::try_from(size.width)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "width overflow"))?;
        let height_i32 = i32::try_from(size.height)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "height overflow"))?;
        let total_i32 = i32::try_from(total_bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "pool size overflow"))?;
        let frame_i32 = i32::try_from(frame_bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame size overflow"))?;

        let fd = unsafe {
            libc::memfd_create(
                c"wros-wayland-shm".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        file.set_len(total_bytes as u64)?;
        let mmap = unsafe { MmapOptions::new().len(total_bytes).map_mut(&file)? };

        let pool = shm.create_pool(file.as_fd(), total_i32, qh, ());
        let buf0 = pool.create_buffer(
            0,
            width_i32,
            height_i32,
            stride,
            wl_shm::Format::Xrgb8888,
            qh,
            (window_id, 0),
        );
        let buf1 = pool.create_buffer(
            frame_i32,
            width_i32,
            height_i32,
            stride,
            wl_shm::Format::Xrgb8888,
            qh,
            (window_id, 1),
        );

        Ok(Self {
            _file: file,
            mmap,
            pool,
            buffers: [buf0, buf1],
            size,
            frame_bytes,
        })
    }

    fn slot_slice_mut(&mut self, index: usize) -> Option<&mut [u8]> {
        let start = index.checked_mul(self.frame_bytes)?;
        let end = start.checked_add(self.frame_bytes)?;
        self.mmap.get_mut(start..end)
    }

    fn destroy(self) {
        for buffer in self.buffers {
            buffer.destroy();
        }
        self.pool.destroy();
    }
}

struct LiveWindow {
    surface: wl_surface::WlSurface,
    xdg_surface: xdg_surface::XdgSurface,
    xdg_toplevel: xdg_toplevel::XdgToplevel,
    pool: Option<ShmPool>,
    configured: bool,
}

impl LiveWindow {
    fn destroy(self) {
        if let Some(pool) = self.pool {
            pool.destroy();
        }
        self.xdg_toplevel.destroy();
        self.xdg_surface.destroy();
        self.surface.destroy();
    }
}

struct XkbState {
    context: xkb::Context,
    state: Option<xkb::State>,
    modifiers: Modifiers,
}

impl Default for XkbState {
    fn default() -> Self {
        Self {
            context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            state: None,
            modifiers: Modifiers::default(),
        }
    }
}

impl XkbState {
    fn load_keymap(&mut self, text: &str) {
        if let Some(keymap) = xkb::Keymap::new_from_string(
            &self.context,
            text.to_owned(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        ) {
            self.state = Some(xkb::State::new(&keymap));
            self.refresh_modifiers();
        }
    }

    fn update_modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        if let Some(state) = self.state.as_mut() {
            state.update_mask(depressed, latched, locked, 0, 0, group);
            self.refresh_modifiers();
        }
    }

    fn refresh_modifiers(&mut self) {
        let Some(state) = self.state.as_ref() else {
            self.modifiers = Modifiers::default();
            return;
        };
        self.modifiers = Modifiers {
            shift: state.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE),
            ctrl: state.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE),
            alt: state.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE),
            logo: state.mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE),
        };
    }

    fn translate_key(&self, evdev_key: u32, pressed: bool) -> (u32, Option<String>, Modifiers) {
        let Some(state) = self.state.as_ref() else {
            return (evdev_key, None, self.modifiers);
        };
        let Some(code_u32) = evdev_key.checked_add(8) else {
            return (0, None, self.modifiers);
        };
        let code = xkb::Keycode::new(code_u32);
        let sym = state.key_get_one_sym(code).raw();
        let text = if pressed {
            let utf8 = state.key_get_utf8(code);
            if utf8.is_empty() { None } else { Some(utf8) }
        } else {
            None
        };
        (sym, text, self.modifiers)
    }
}

struct ClientState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    xkb: XkbState,
    table: SurfaceTable,
    live: HashMap<WindowId, LiveWindow>,
    surface_to_window: HashMap<u32, WindowId>,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            compositor: None,
            shm: None,
            wm_base: None,
            seat: None,
            keyboard: None,
            pointer: None,
            xkb: XkbState::default(),
            table: SurfaceTable::new(),
            live: HashMap::new(),
            surface_to_window: HashMap::new(),
        }
    }
}

/// Multi-window Wayland presenter over `wl_shm` and `xdg_shell`.
pub struct WaylandPresenter {
    connection: Connection,
    queue: EventQueue<ClientState>,
    state: ClientState,
}

impl WaylandPresenter {
    /// Connect to the Wayland compositor named by `WAYLAND_DISPLAY`.
    pub fn connect() -> io::Result<Self> {
        let connection = Connection::connect_to_env()
            .map_err(|err| io::Error::other(format!("Wayland connection failed: {err}")))?;
        let mut queue = connection.new_event_queue();
        let qh = queue.handle();
        connection.display().get_registry(&qh, ());
        let mut state = ClientState::default();
        queue
            .roundtrip(&mut state)
            .map_err(|err| io::Error::other(format!("Wayland registry roundtrip failed: {err}")))?;
        if state.compositor.is_none() || state.shm.is_none() || state.wm_base.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "compositor missing wl_compositor, wl_shm, or xdg_wm_base",
            ));
        }
        Ok(Self {
            connection,
            queue,
            state,
        })
    }

    /// Open a new `xdg_toplevel` window with its own `app_id`, `Pixels`, and SHM pool.
    pub fn open_window(
        &mut self,
        config: WindowConfig,
        initial_pixels: PixelSize,
    ) -> io::Result<WindowId> {
        let id = self.state.table.open_window(config.clone(), initial_pixels)?;
        let Some(compositor) = self.state.compositor.clone() else {
            self.state.table.close_window(id);
            return Err(io::Error::other("wl_compositor unavailable"));
        };
        let Some(wm_base) = self.state.wm_base.clone() else {
            self.state.table.close_window(id);
            return Err(io::Error::other("xdg_wm_base unavailable"));
        };
        let qh = self.queue.handle();
        let surface = compositor.create_surface(&qh, id);
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, id);
        let xdg_toplevel = xdg_surface.get_toplevel(&qh, id);
        xdg_toplevel.set_app_id(config.app_id);
        xdg_toplevel.set_title(config.title);
        surface.commit();

        let protocol_id = surface.id().protocol_id();
        self.state.surface_to_window.insert(protocol_id, id);
        self.state.live.insert(
            id,
            LiveWindow {
                surface,
                xdg_surface,
                xdg_toplevel,
                pool: None,
                configured: false,
            },
        );
        self.connection
            .flush()
            .map_err(|err| io::Error::other(format!("Wayland flush failed: {err}")))?;
        Ok(id)
    }

    pub fn close_window(&mut self, id: WindowId) {
        if let Some(live) = self.state.live.remove(&id) {
            self.state
                .surface_to_window
                .remove(&live.surface.id().protocol_id());
            live.destroy();
        }
        self.state.table.close_window(id);
        let _ = self.connection.flush();
    }

    pub fn window(&self, id: WindowId) -> Option<&SurfaceSlot> {
        self.state.table.window(id)
    }

    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut SurfaceSlot> {
        self.state.table.window_mut(id)
    }

    pub fn is_configured(&self, id: WindowId) -> bool {
        self.state
            .live
            .get(&id)
            .is_some_and(|live| live.configured)
    }

    /// Blit and commit the window's current `Pixels` into a free SHM buffer slot.
    /// Returns `Ok(false)` when both buffers are still held by the compositor.
    pub fn present(&mut self, id: WindowId) -> io::Result<bool> {
        let Some(pixels_size) = self.state.table.window(id).map(|slot| slot.pixels_size) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "unknown window id",
            ));
        };
        let Some(shm) = self.state.shm.clone() else {
            return Err(io::Error::other("wl_shm unavailable"));
        };
        let qh = self.queue.handle();

        let needs_pool = self
            .state
            .live
            .get(&id)
            .map(|live| live.pool.as_ref().is_none_or(|p| p.size != pixels_size))
            .unwrap_or(false);
        if needs_pool {
            let new_pool = ShmPool::create(&shm, id, pixels_size, &qh)?;
            if let Some(live) = self.state.live.get_mut(&id)
                && let Some(old) = live.pool.replace(new_pool)
            {
                old.destroy();
            }
            if let Some(slot) = self.state.table.window_mut(id) {
                slot.ring = crate::shm::BufferRing::new();
            }
        }

        let Some(buf_index) = self
            .state
            .table
            .window_mut(id)
            .and_then(|slot| slot.ring.acquire())
        else {
            return Ok(false);
        };

        let Some(live) = self.state.live.get_mut(&id) else {
            self.state.table.release_buffer(id, buf_index);
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "window surface missing",
            ));
        };
        let Some(pool) = live.pool.as_mut() else {
            self.state.table.release_buffer(id, buf_index);
            return Err(io::Error::other("SHM pool missing"));
        };
        let Some(dst) = pool.slot_slice_mut(buf_index) else {
            self.state.table.release_buffer(id, buf_index);
            return Err(io::Error::other("SHM slot out of range"));
        };
        let Some(slot) = self.state.table.window_mut(id) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "unknown window id",
            ));
        };
        if !crate::shm::blit_pixels_xrgb8888(&slot.raster, pixels_size, dst) {
            slot.ring.release(buf_index);
            return Err(io::Error::other("SHM blit failed"));
        }
        slot.presented_frames = slot.presented_frames.saturating_add(1);

        let width_i32 = i32::try_from(pixels_size.width).unwrap_or(i32::MAX);
        let height_i32 = i32::try_from(pixels_size.height).unwrap_or(i32::MAX);
        live.surface.attach(Some(&pool.buffers[buf_index]), 0, 0);
        live.surface.damage_buffer(0, 0, width_i32, height_i32);
        live.surface.commit();
        self.connection
            .flush()
            .map_err(|err| io::Error::other(format!("Wayland flush failed: {err}")))?;
        Ok(true)
    }

    /// Dispatch pending Wayland events, optionally waiting up to `timeout` for readable input.
    pub fn poll_events(&mut self, timeout: Duration) -> io::Result<Vec<WindowEvent>> {
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|err| io::Error::other(format!("Wayland dispatch failed: {err}")))?;
        self.connection
            .flush()
            .map_err(|err| io::Error::other(format!("Wayland flush failed: {err}")))?;

        if let Some(guard) = self.connection.prepare_read() {
            let mut pfd = libc::pollfd {
                fd: self.connection.as_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
            let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
            if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                guard
                    .read()
                    .map_err(|err| io::Error::other(format!("Wayland read failed: {err}")))?;
                self.queue
                    .dispatch_pending(&mut self.state)
                    .map_err(|err| io::Error::other(format!("Wayland dispatch failed: {err}")))?;
            } else {
                drop(guard);
            }
        }
        Ok(self.state.table.drain_events())
    }
}

delegate_noop!(ClientState: ignore wl_compositor::WlCompositor);
delegate_noop!(ClientState: ignore wl_shm::WlShm);
delegate_noop!(ClientState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(ClientState: ignore wl_surface::WlSurface);

impl Dispatch<wl_registry::WlRegistry, ()> for ClientState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => {
                state.compositor = Some(registry.bind(name, version.min(5), qh, ()));
            }
            "wl_shm" => {
                state.shm = Some(registry.bind(name, version.min(1), qh, ()));
            }
            "xdg_wm_base" => {
                state.wm_base = Some(registry.bind(name, version.min(5), qh, ()));
            }
            "wl_seat" => {
                state.seat = Some(registry.bind(name, version.min(7), qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for ClientState {
    fn event(
        _: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, WindowId> for ClientState {
    fn event(
        state: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        window_id: &WindowId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            if let Some(live) = state.live.get_mut(window_id) {
                live.configured = true;
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, WindowId> for ClientState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        window_id: &WindowId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                let pixels = match (u32::try_from(width), u32::try_from(height)) {
                    (Ok(w), Ok(h)) if w > 0 && h > 0 => PixelSize {
                        width: w,
                        height: h,
                    },
                    _ => state
                        .table
                        .window(*window_id)
                        .map_or(DEFAULT_PIXELS, |slot| slot.pixels_size),
                };
                state.table.handle_configure(*window_id, pixels);
            }
            xdg_toplevel::Event::Close => {
                state.table.handle_close_request(*window_id);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (WindowId, usize)> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        &(window_id, slot_index): &(WindowId, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) {
            state.table.release_buffer(window_id, slot_index);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for ClientState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        else {
            return;
        };
        if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(qh, ()));
        }
        if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
            state.pointer = Some(seat.get_pointer(qh, ()));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                let len = usize::try_from(size).unwrap_or(0);
                if len > 0
                    && len <= 1024 * 1024
                    && let Ok(map) = unsafe { MmapOptions::new().len(len).map(fd.as_raw_fd()) }
                {
                    let trimmed = map.split(|&b| b == 0).next().unwrap_or(&map);
                    if let Ok(text) = std::str::from_utf8(trimmed) {
                        state.xkb.load_keymap(text);
                    }
                }
            }
            wl_keyboard::Event::Enter { surface, .. } => {
                if let Some(&window_id) = state.surface_to_window.get(&surface.id().protocol_id()) {
                    state.table.handle_keyboard_enter(window_id);
                }
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                if let Some(&window_id) = state.surface_to_window.get(&surface.id().protocol_id()) {
                    state.table.handle_keyboard_leave(window_id);
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                state
                    .xkb
                    .update_modifiers(mods_depressed, mods_latched, mods_locked, group);
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(key_state),
                ..
            } => {
                let pressed = matches!(key_state, wl_keyboard::KeyState::Pressed);
                let (sym, text, modifiers) = state.xkb.translate_key(key, pressed);
                state.table.handle_key(sym, text, modifiers, pressed);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                if let Some(&window_id) = state.surface_to_window.get(&surface.id().protocol_id()) {
                    state
                        .table
                        .handle_pointer_enter(window_id, surface_x, surface_y);
                }
            }
            wl_pointer::Event::Leave { surface, .. } => {
                if let Some(&window_id) = state.surface_to_window.get(&surface.id().protocol_id()) {
                    state.table.handle_pointer_leave(window_id);
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.table.handle_pointer_motion(surface_x, surface_y);
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(button_state),
                ..
            } => {
                let pressed = matches!(button_state, wl_pointer::ButtonState::Pressed);
                state
                    .table
                    .handle_pointer_button(PointerButton::from_linux_code(button), pressed);
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(axis),
                value,
                ..
            } => {
                let steps = if value > 0.0 {
                    1
                } else if value < 0.0 {
                    -1
                } else {
                    0
                };
                if steps != 0 {
                    match axis {
                        wl_pointer::Axis::VerticalScroll => {
                            state.table.handle_pointer_scroll(steps, 0);
                        }
                        wl_pointer::Axis::HorizontalScroll => {
                            state.table.handle_pointer_scroll(0, steps);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}
