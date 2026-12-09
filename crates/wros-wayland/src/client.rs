//! Linux Wayland client backed by `wl_shm`, `xdg_shell`, `wl_seat`, and `xkbcommon`.

use crate::{
    Modifiers, PixelSize, PointerButton, WindowConfig, WindowEvent, WindowId,
    shm::{BUFFER_COUNT, buffer_bytes, stride_bytes},
    surface::{DEFAULT_PIXELS, SurfaceSlot, SurfaceTable},
};
use memmap2::{MmapMut, MmapOptions};
use ratatui::{
    backend::{Backend, ClearType, WindowSize},
    buffer::Cell,
    layout::{Position, Size},
};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
    os::fd::{AsFd, AsRawFd, FromRawFd},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry,
        wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use xkbcommon::xkb::{self, compose};
use zeroize::Zeroizing;

pub(crate) fn map_wayland_err(
    context: &str,
    err: wayland_client::backend::WaylandError,
) -> io::Error {
    match err {
        wayland_client::backend::WaylandError::Io(io_err)
            if matches!(
                io_err.kind(),
                io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::NotConnected
            ) =>
        {
            io::Error::new(io::ErrorKind::BrokenPipe, format!("{context}: {io_err}"))
        }
        other => io::Error::other(format!("{context}: {other}")),
    }
}

pub(crate) fn map_dispatch_err(context: &str, err: wayland_client::DispatchError) -> io::Error {
    match err {
        wayland_client::DispatchError::Backend(wl_err) => map_wayland_err(context, wl_err),
        other => io::Error::other(format!("{context}: {other}")),
    }
}

pub(crate) fn poll_queue<State>(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    timeout: Duration,
    allow_empty_read: bool,
) -> io::Result<()> {
    queue
        .dispatch_pending(state)
        .map_err(|err| map_dispatch_err("Wayland dispatch failed", err))?;
    connection
        .flush()
        .map_err(|err| map_wayland_err("Wayland flush failed", err))?;

    if let Some(guard) = connection.prepare_read() {
        let mut pfd = libc::pollfd {
            fd: connection.as_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
        if rc > 0 && (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            drop(guard);
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Wayland compositor disconnected",
            ));
        }
        if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
            match guard.read() {
                Ok(_) => {}
                // The Rust backend can consume only wl_display.delete_id messages
                // and reach WouldBlock without dispatching an event.
                Err(wayland_client::backend::WaylandError::Io(err))
                    if allow_empty_read && err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) => return Err(map_wayland_err("Wayland read failed", err)),
            }
            queue
                .dispatch_pending(state)
                .map_err(|err| map_dispatch_err("Wayland dispatch failed", err))?;
        } else {
            drop(guard);
        }
    }
    Ok(())
}

pub(crate) struct ShmPool {
    pub(crate) pool_id: u64,
    _file: File,
    mmap: MmapMut,
    pool: wl_shm_pool::WlShmPool,
    pub(crate) buffers: [wl_buffer::WlBuffer; BUFFER_COUNT],
    pub(crate) size: PixelSize,
    frame_bytes: usize,
}

impl ShmPool {
    pub(crate) fn create<State>(
        shm: &wl_shm::WlShm,
        window_id: WindowId,
        pool_id: u64,
        size: PixelSize,
        qh: &QueueHandle<State>,
    ) -> io::Result<Self>
    where
        State: Dispatch<wl_shm_pool::WlShmPool, ()>
            + Dispatch<wl_buffer::WlBuffer, (WindowId, u64, usize)>
            + 'static,
    {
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
            (window_id, pool_id, 0),
        );
        let buf1 = pool.create_buffer(
            frame_i32,
            width_i32,
            height_i32,
            stride,
            wl_shm::Format::Xrgb8888,
            qh,
            (window_id, pool_id, 1),
        );

        Ok(Self {
            pool_id,
            _file: file,
            mmap,
            pool,
            buffers: [buf0, buf1],
            size,
            frame_bytes,
        })
    }

    pub(crate) fn slot_slice_mut(&mut self, index: usize) -> Option<&mut [u8]> {
        let start = index.checked_mul(self.frame_bytes)?;
        let end = start.checked_add(self.frame_bytes)?;
        self.mmap.get_mut(start..end)
    }

    pub(crate) fn destroy(self) {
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

/// XKB keyboard and compose translator shared between the live Wayland client and unit tests.
pub struct XkbState {
    context: xkb::Context,
    state: Option<xkb::State>,
    compose: Option<compose::State>,
    modifiers: Modifiers,
}

impl Default for XkbState {
    fn default() -> Self {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let compose = load_compose_state(&context);
        Self {
            context,
            state: None,
            compose,
            modifiers: Modifiers::default(),
        }
    }
}

fn load_compose_state(context: &xkb::Context) -> Option<compose::State> {
    let path = std::env::var_os("WROS_PATH_X11_COMPOSE")
        .map(std::path::PathBuf::from)
        .or_else(|| option_env!("WROS_PATH_X11_COMPOSE").map(std::path::PathBuf::from))
        .unwrap_or_else(|| std::path::PathBuf::from("/usr/share/X11/locale/en_US.UTF-8/Compose"));
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let table = compose::Table::new_from_buffer(
        context,
        bytes,
        "en_US.UTF-8",
        compose::FORMAT_TEXT_V1,
        compose::COMPILE_NO_FLAGS,
    )
    .ok()?;
    Some(compose::State::new(&table, compose::STATE_NO_FLAGS))
}

impl XkbState {
    pub fn load_keymap(&mut self, text: &str) {
        if let Some(keymap) = xkb::Keymap::new_from_string(
            &self.context,
            text.to_owned(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        ) {
            self.state = Some(xkb::State::new(&keymap));
            if let Some(comp) = self.compose.as_mut() {
                comp.reset();
            }
            self.refresh_modifiers();
        }
    }

    pub fn load_named_layout(&mut self, layout: &str, variant: &str) -> bool {
        let Some(keymap) = xkb::Keymap::new_from_names(
            &self.context,
            "evdev",
            "pc105",
            layout,
            variant,
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        ) else {
            return false;
        };
        self.state = Some(xkb::State::new(&keymap));
        if let Some(comp) = self.compose.as_mut() {
            comp.reset();
        }
        self.refresh_modifiers();
        true
    }

    pub fn load_compose_buffer(&mut self, bytes: Vec<u8>) -> bool {
        let Ok(table) = compose::Table::new_from_buffer(
            &self.context,
            bytes,
            "en_US.UTF-8",
            compose::FORMAT_TEXT_V1,
            compose::COMPILE_NO_FLAGS,
        ) else {
            return false;
        };
        self.compose = Some(compose::State::new(&table, compose::STATE_NO_FLAGS));
        true
    }

    pub fn reset_compose(&mut self) {
        if let Some(comp) = self.compose.as_mut() {
            comp.reset();
        }
    }

    pub(crate) fn forget_keymap(&mut self) {
        self.state = None;
        self.modifiers = Modifiers::default();
        self.reset_compose();
    }

    pub(crate) fn layout_status(&self) -> Option<(u32, String, bool)> {
        let state = self.state.as_ref()?;
        let group = state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        let map = state.get_keymap();
        let caps = state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_EFFECTIVE);
        Some((group, map.layout_get_name(group).to_owned(), caps))
    }

    pub(crate) fn key_symbol(&self, key: u32) -> Option<(u32, Modifiers)> {
        let code = xkb::Keycode::new(key.checked_add(8)?);
        let sym = self.state.as_ref()?.key_get_one_sym(code);
        Some((sym.raw(), self.modifiers))
    }

    // Keep translated password text in one wiped scratch buffer. The receiver consumes it
    // synchronously while dispatching wl_keyboard, without creating a WindowEvent or String.
    pub(crate) fn with_key_text(&mut self, key: u32, receive: impl FnOnce(u32, &str, Modifiers)) {
        let Some(code) = key.checked_add(8).map(xkb::Keycode::new) else {
            return;
        };
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let sym = state.key_get_one_sym(code);
        if sym.raw() == 0xff1b {
            self.reset_compose();
            receive(sym.raw(), "", self.modifiers);
            return;
        }
        let Some(composed) = self.compose_key(sym) else {
            return;
        };
        let mut scratch = Zeroizing::new([0u8; 64]);
        let ptr = scratch.as_mut_ptr().cast();
        let len = if composed {
            let Some(comp) = self.compose.as_mut() else {
                return;
            };
            let len = unsafe {
                xkb::ffi::compose::xkb_compose_state_get_utf8(
                    comp.get_raw_ptr(),
                    ptr,
                    scratch.len(),
                )
            };
            comp.reset();
            len
        } else if let Some(state) = self.state.as_ref() {
            unsafe {
                xkb::ffi::xkb_state_key_get_utf8(
                    state.get_raw_ptr(),
                    code.into(),
                    ptr,
                    scratch.len(),
                )
            }
        } else {
            return;
        };
        let text = usize::try_from(len)
            .ok()
            .filter(|len| *len < scratch.len())
            .and_then(|len| std::str::from_utf8(&scratch[..len]).ok())
            .unwrap_or_default();
        receive(sym.raw(), text, self.modifiers);
    }

    fn compose_key(&mut self, sym: xkb::Keysym) -> Option<bool> {
        if self.modifiers.ctrl || self.modifiers.logo {
            self.reset_compose();
        } else if let Some(comp) = self.compose.as_mut() {
            comp.feed(sym);
            match comp.status() {
                compose::Status::Composing => return None,
                compose::Status::Composed => return Some(true),
                compose::Status::Cancelled => {
                    comp.reset();
                    return None;
                }
                compose::Status::Nothing => {}
            }
        }
        Some(false)
    }

    pub fn update_modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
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

    /// Translate an evdev keycode into `(keysym, utf8_text, modifiers)`.
    /// Returns `None` while a dead-key compose sequence is still in progress or cancelled.
    pub fn translate_key(
        &mut self,
        evdev_key: u32,
        pressed: bool,
    ) -> Option<(u32, Option<String>, Modifiers)> {
        let (sym, fallback_utf8) = {
            let Some(state) = self.state.as_ref() else {
                return Some((evdev_key, None, self.modifiers));
            };
            let code_u32 = evdev_key.checked_add(8)?;
            let code = xkb::Keycode::new(code_u32);
            let sym = state.key_get_one_sym(code);
            let utf8 = if pressed {
                let s = state.key_get_utf8(code);
                if s.is_empty() { None } else { Some(s) }
            } else {
                None
            };
            (sym, utf8)
        };
        let mut composed_text = None;

        if pressed
            && self.compose_key(sym)?
            && let Some(comp) = self.compose.as_mut()
        {
            composed_text = comp.utf8();
            comp.reset();
        }

        let text = composed_text.or(fallback_utf8);
        Some((sym.raw(), text, self.modifiers))
    }
}

struct ClientState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    outputs: Vec<wl_output::WlOutput>,
    output_scale: i32,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    repeat_info: Option<(i32, i32)>,
    xkb: XkbState,
    table: SurfaceTable,
    live: HashMap<WindowId, LiveWindow>,
    surface_to_window: HashMap<u32, WindowId>,
    next_pool_id: u64,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            compositor: None,
            shm: None,
            wm_base: None,
            seat: None,
            outputs: Vec::new(),
            output_scale: 1,
            keyboard: None,
            pointer: None,
            repeat_info: None,
            xkb: XkbState::default(),
            table: SurfaceTable::new(),
            live: HashMap::new(),
            surface_to_window: HashMap::new(),
            next_pool_id: 0,
        }
    }
}

/// Multi-window Wayland presenter over `wl_shm` and `xdg_shell`.
pub struct WaylandPresenter {
    connection: Connection,
    queue: EventQueue<ClientState>,
    state: ClientState,
    primary_window: Option<WindowId>,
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
            primary_window: None,
        })
    }

    /// Connect to Wayland, open one primary toplevel surface, and wait until the
    /// compositor acknowledges its first `xdg_surface.configure`.
    pub fn connect_toplevel(config: WindowConfig) -> io::Result<Self> {
        let mut presenter = Self::connect()?;
        let id = presenter.open_window(config, DEFAULT_PIXELS)?;
        presenter.primary_window = Some(id);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !presenter.is_configured(id) && Instant::now() < deadline {
            let _ = presenter.poll_events(Duration::from_millis(50))?;
        }
        Ok(presenter)
    }

    pub fn primary_window(&self) -> Option<WindowId> {
        self.primary_window
    }

    /// Open a new `xdg_toplevel` window with its own `app_id`, `Pixels`, and SHM pool.
    pub fn open_window(
        &mut self,
        config: WindowConfig,
        initial_pixels: PixelSize,
    ) -> io::Result<WindowId> {
        let id = self
            .state
            .table
            .open_window(config.clone(), initial_pixels)?;
        let Some(compositor) = self.state.compositor.clone() else {
            self.state.table.close_window(id);
            return Err(io::Error::other("wl_compositor unavailable"));
        };
        let Some(wm_base) = self.state.wm_base.clone() else {
            self.state.table.close_window(id);
            return Err(io::Error::other("xdg_wm_base unavailable"));
        };
        let qh = self.queue.handle();
        let surface = compositor.create_surface(&qh, ());
        let scale = self.state.output_scale.max(1);
        surface.set_buffer_scale(scale);
        if let Some(slot) = self.state.table.window_mut(id) {
            slot.set_scale(u32::try_from(scale).unwrap_or(1));
        }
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
        if self.primary_window.is_none() {
            self.primary_window = Some(id);
        }
        self.connection
            .flush()
            .map_err(|err| map_wayland_err("Wayland flush failed", err))?;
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
        if self.primary_window == Some(id) {
            self.primary_window = self.state.live.keys().next().copied();
        }
        let _ = self.connection.flush();
    }

    pub fn window(&self, id: WindowId) -> Option<&SurfaceSlot> {
        self.state.table.window(id)
    }

    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut SurfaceSlot> {
        self.state.table.window_mut(id)
    }

    pub fn is_configured(&self, id: WindowId) -> bool {
        self.state.live.get(&id).is_some_and(|live| live.configured)
    }

    pub fn first_frame_committed(&self, id: WindowId) -> bool {
        self.state
            .table
            .window(id)
            .is_some_and(|slot| slot.completed_frames > 0)
    }

    pub fn repeat_info(&self) -> Option<(i32, i32)> {
        self.state.repeat_info
    }

    /// Dispatch pending Wayland traffic and drop only queued keyboard/pointer input,
    /// preserving lifecycle events (Resized, Focus, CloseRequested, FrameDone).
    pub fn drain_input(&mut self) -> io::Result<()> {
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|err| map_dispatch_err("Wayland dispatch failed", err))?;
        self.connection
            .flush()
            .map_err(|err| map_wayland_err("Wayland flush failed", err))?;
        self.state.table.drain_input();
        Ok(())
    }

    /// Blit and commit the window's current `Pixels` into a free SHM buffer slot.
    /// Returns `Ok(false)` before the first acknowledged `xdg_surface.configure` or
    /// when both buffers are still held by the compositor.
    pub fn present(&mut self, id: WindowId) -> io::Result<bool> {
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|err| map_dispatch_err("Wayland dispatch failed", err))?;
        if !self.is_configured(id) {
            self.state.table.mark_pending_present(id);
            return Ok(false);
        }
        let Some(pixels_size) = self.state.table.window(id).map(|slot| slot.pixels_size) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "unknown window id"));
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
            self.state.next_pool_id = self.state.next_pool_id.saturating_add(1);
            let pool_id = self.state.next_pool_id;
            let new_pool = ShmPool::create(&shm, id, pool_id, pixels_size, &qh)?;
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
            self.state.table.mark_pending_present(id);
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
            return Err(io::Error::new(io::ErrorKind::NotFound, "unknown window id"));
        };
        if !crate::shm::blit_pixels_xrgb8888(&slot.raster, pixels_size, dst) {
            slot.ring.release(buf_index);
            return Err(io::Error::other("SHM blit failed"));
        }
        crate::image::composite(&slot.images, pixels_size, dst);
        slot.presented_frames = slot.presented_frames.saturating_add(1);
        slot.pending_present = false;

        let width_i32 = i32::try_from(pixels_size.width).unwrap_or(i32::MAX);
        let height_i32 = i32::try_from(pixels_size.height).unwrap_or(i32::MAX);
        let _frame_cb = live.surface.frame(&qh, id);
        live.surface.attach(Some(&pool.buffers[buf_index]), 0, 0);
        live.surface.damage_buffer(0, 0, width_i32, height_i32);
        live.surface.commit();
        self.connection
            .flush()
            .map_err(|err| map_wayland_err("Wayland flush failed", err))?;
        Ok(true)
    }

    /// Dispatch pending Wayland events, optionally waiting up to `timeout` for readable input.
    pub fn poll_events(&mut self, timeout: Duration) -> io::Result<Vec<WindowEvent>> {
        self.poll_window_events(timeout, false)
    }

    /// Also accept a readable batch that only acknowledges destroyed objects.
    pub fn poll_events_allow_empty_read(
        &mut self,
        timeout: Duration,
    ) -> io::Result<Vec<WindowEvent>> {
        self.poll_window_events(timeout, true)
    }

    fn poll_window_events(
        &mut self,
        timeout: Duration,
        allow_empty_read: bool,
    ) -> io::Result<Vec<WindowEvent>> {
        poll_queue(
            &self.connection,
            &mut self.queue,
            &mut self.state,
            timeout,
            allow_empty_read,
        )?;
        self.present_pending()?;
        Ok(self.state.table.drain_events())
    }

    fn present_pending(&mut self) -> io::Result<()> {
        for id in self.state.table.pending_present_windows() {
            let _ = self.present(id)?;
        }
        Ok(())
    }
}

impl Backend for WaylandPresenter {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let Some(id) = self.primary_window else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no primary window"));
        };
        let Some(slot) = self.state.table.window_mut(id) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "primary window closed",
            ));
        };
        slot.raster.draw(content).map_err(io::Error::other)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        let Some(id) = self.primary_window else {
            return Ok(());
        };
        if let Some(slot) = self.state.table.window_mut(id) {
            slot.raster.hide_cursor().map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        let Some(id) = self.primary_window else {
            return Ok(());
        };
        if let Some(slot) = self.state.table.window_mut(id) {
            slot.raster.show_cursor().map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        let Some(id) = self.primary_window else {
            return Ok(Position::ORIGIN);
        };
        let Some(slot) = self.state.table.window_mut(id) else {
            return Ok(Position::ORIGIN);
        };
        slot.raster.get_cursor_position().map_err(io::Error::other)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let Some(id) = self.primary_window else {
            return Ok(());
        };
        if let Some(slot) = self.state.table.window_mut(id) {
            slot.raster
                .set_cursor_position(position)
                .map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        self.clear_region(ClearType::All)
    }

    fn clear_region(&mut self, kind: ClearType) -> io::Result<()> {
        let Some(id) = self.primary_window else {
            return Ok(());
        };
        if let Some(slot) = self.state.table.window_mut(id) {
            slot.raster.clear_region(kind).map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn size(&self) -> io::Result<Size> {
        let Some(id) = self.primary_window else {
            return Ok(Size::new(80, 25));
        };
        let Some(slot) = self.state.table.window(id) else {
            return Ok(Size::new(80, 25));
        };
        Ok(Size::new(slot.cell_size.columns, slot.cell_size.rows))
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let Some(id) = self.primary_window else {
            return Ok(WindowSize {
                columns_rows: Size::new(80, 25),
                pixels: Size::new(640, 400),
            });
        };
        let Some(slot) = self.state.table.window(id) else {
            return Ok(WindowSize {
                columns_rows: Size::new(80, 25),
                pixels: Size::new(640, 400),
            });
        };
        Ok(WindowSize {
            columns_rows: Size::new(slot.cell_size.columns, slot.cell_size.rows),
            pixels: Size::new(
                u16::try_from(slot.pixels_size.width).unwrap_or(u16::MAX),
                u16::try_from(slot.pixels_size.height).unwrap_or(u16::MAX),
            ),
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        let Some(id) = self.primary_window else {
            return Ok(());
        };
        if let Some(slot) = self.state.table.window_mut(id) {
            slot.raster.flush().map_err(io::Error::other)?;
        }
        let _ = self.present(id)?;
        Ok(())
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
            "wl_output" => {
                state
                    .outputs
                    .push(registry.bind(name, version.min(3), qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            let scale = factor.max(1);
            state.output_scale = scale;
            let scale_u32 = u32::try_from(scale).unwrap_or(1);
            for (id, live) in &state.live {
                live.surface.set_buffer_scale(scale);
                if let Some(slot) = state.table.window_mut(*id) {
                    slot.set_scale(scale_u32);
                }
            }
        }
    }
}

impl Dispatch<wl_callback::WlCallback, WindowId> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        window_id: &WindowId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            state.table.handle_frame_done(*window_id);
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

impl Dispatch<wl_buffer::WlBuffer, (WindowId, u64, usize)> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        &(window_id, pool_id, slot_index): &(WindowId, u64, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release)
            && state
                .live
                .get(&window_id)
                .and_then(|live| live.pool.as_ref())
                .is_some_and(|pool| pool.pool_id == pool_id)
        {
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
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                state.repeat_info = Some((rate, delay));
            }
            wl_keyboard::Event::Enter { surface, .. } => {
                if let Some(&window_id) = state.surface_to_window.get(&surface.id().protocol_id()) {
                    state.xkb.reset_compose();
                    state.table.handle_keyboard_enter(window_id);
                }
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                if let Some(&window_id) = state.surface_to_window.get(&surface.id().protocol_id()) {
                    state.xkb.reset_compose();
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
                if let Some((sym, text, modifiers)) = state.xkb.translate_key(key, pressed) {
                    state.table.handle_key(sym, text, modifiers, pressed);
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixStream};
    use wayland_client::{DispatchError, backend::WaylandError};

    #[test]
    fn closing_the_companion_tolerates_a_delete_only_read() -> Result<(), Box<dyn std::error::Error>>
    {
        let (client, mut wire) = UnixStream::pair()?;
        let connection = Connection::from_socket(client)?;
        let queue = connection.new_event_queue();
        let qh = queue.handle();
        let registry = connection.display().get_registry(&qh, ());
        let state = ClientState {
            compositor: Some(registry.bind(1, 5, &qh, ())),
            wm_base: Some(registry.bind(2, 5, &qh, ())),
            ..ClientState::default()
        };
        let mut presenter = WaylandPresenter {
            connection,
            queue,
            state,
            primary_window: None,
        };
        let primary = presenter.open_window(
            WindowConfig::new("wros.grimoire", "Grimoire"),
            DEFAULT_PIXELS,
        )?;
        let companion = presenter.open_window(
            WindowConfig::new("wros.grimoire.companion", "Grimoire"),
            DEFAULT_PIXELS,
        )?;
        let live = &presenter.state.live[&companion];
        let deleted = [
            live.xdg_toplevel.id(),
            live.xdg_surface.id(),
            live.surface.id(),
        ];
        presenter.close_window(companion);
        for id in deleted {
            // wl_display.delete_id (object 1, opcode 1, 12 bytes), and nothing else.
            for word in [1u32, (12 << 16) | 1, id.protocol_id()] {
                wire.write_all(&word.to_ne_bytes())?;
            }
        }

        assert!(
            presenter
                .poll_events_allow_empty_read(Duration::ZERO)?
                .is_empty()
        );
        assert_eq!(presenter.primary_window(), Some(primary));
        assert!(presenter.window(companion).is_none());

        drop(wire);
        assert_eq!(
            presenter
                .poll_events_allow_empty_read(Duration::ZERO)
                .err()
                .map(|error| error.kind()),
            Some(io::ErrorKind::BrokenPipe)
        );
        Ok(())
    }

    #[test]
    fn disconnect_io_errors_map_to_broken_pipe() {
        for kind in [
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::NotConnected,
        ] {
            let err = map_wayland_err("flush", WaylandError::Io(io::Error::new(kind, "gone")));
            assert_eq!(err.kind(), io::ErrorKind::BrokenPipe, "kind={kind:?}");

            let derr = map_dispatch_err(
                "dispatch",
                DispatchError::Backend(WaylandError::Io(io::Error::new(kind, "gone"))),
            );
            assert_eq!(derr.kind(), io::ErrorKind::BrokenPipe, "kind={kind:?}");
        }

        let other = map_wayland_err(
            "flush",
            WaylandError::Io(io::Error::new(io::ErrorKind::PermissionDenied, "denied")),
        );
        assert_eq!(other.kind(), io::ErrorKind::Other);
    }
}
