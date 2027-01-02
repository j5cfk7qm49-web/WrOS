//! Linux Wayland client backed by `wl_shm`, `xdg_shell`, `wl_seat`, and `xkbcommon`.

use crate::{
    BarEdge, LayerShellSupport, Modifiers, OutputChange, OutputId, OutputInfo, PixelRect,
    PixelSize, PointerButton, WindowConfig, WindowEvent, WindowId,
    layer::{
        LayerBook, LayerKeyboard, LayerLevel, LayerSpec, MAX_LAYER_SHELL_VERSION, OutputTable,
        resolve_configure,
    },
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
    collections::{BTreeMap, HashMap},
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
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};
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
) -> io::Result<bool> {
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
                    if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) => return Err(map_wayland_err("Wayland read failed", err)),
            }
            queue
                .dispatch_pending(state)
                .map_err(|err| map_dispatch_err("Wayland dispatch failed", err))?;
            return Ok(true);
        }
        // An interrupted poll does not establish that input has drained.
        if rc < 0 {
            return Ok(true);
        }
    }
    Ok(false)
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
        format: wl_shm::Format,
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
            format,
            qh,
            (window_id, pool_id, 0),
        );
        let buf1 = pool.create_buffer(
            frame_i32,
            width_i32,
            height_i32,
            stride,
            format,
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

enum LiveRole {
    Toplevel {
        xdg_surface: xdg_surface::XdgSurface,
        xdg_toplevel: xdg_toplevel::XdgToplevel,
    },
    Layer(ZwlrLayerSurfaceV1),
}

struct LiveWindow {
    surface: wl_surface::WlSurface,
    role: LiveRole,
    pool: Option<ShmPool>,
    configured: bool,
}

impl LiveWindow {
    fn destroy(self) {
        if let Some(pool) = self.pool {
            pool.destroy();
        }
        match self.role {
            LiveRole::Toplevel {
                xdg_surface,
                xdg_toplevel,
            } => {
                xdg_toplevel.destroy();
                xdg_surface.destroy();
            }
            LiveRole::Layer(layer_surface) => layer_surface.destroy(),
        }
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
            // With Super, a number key is its number whatever Shift makes of it.
            if self.modifiers.logo
                && let Some(digit) = number_on(state, code)
            {
                self.reset_compose();
                return Some((digit, None, self.modifiers));
            }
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

/// The digit a key can type, on any of its levels.
fn number_on(state: &xkb::State, code: xkb::Keycode) -> Option<u32> {
    let map = state.get_keymap();
    let layout = state.key_get_layout(code);
    (0..map.num_levels_for_key(code, layout))
        .flat_map(|level| map.key_get_syms_by_level(code, layout, level))
        .map(|sym| sym.raw())
        .find(|sym| (0x30..=0x39).contains(sym))
}

struct ClientState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    seat_name: Option<u32>,
    /// Every seat there is, by name, with its version.
    seats: BTreeMap<u32, u32>,
    output_proxies: HashMap<u32, wl_output::WlOutput>,
    output_table: OutputTable,
    layer_shell: Option<(ZwlrLayerShellV1, u32)>,
    layers: LayerBook,
    before_detach: Vec<WindowEvent>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    repeat_info: Option<(i32, i32)>,
    xkb: XkbState,
    table: SurfaceTable,
    live: HashMap<WindowId, LiveWindow>,
    surface_to_window: HashMap<u32, WindowId>,
    next_pool_id: u64,
}

impl ClientState {
    /// Tear down one layer surface (closed by the compositor, or its output went away):
    /// destroy its protocol objects and SHM pool, drop its slot, and tell the caller
    /// with a `CloseRequested` event. Safe to call twice.
    fn drop_layer_surface(&mut self, id: WindowId) {
        self.layers.remove(id);
        if let Some(live) = self.live.remove(&id) {
            self.surface_to_window
                .remove(&live.surface.id().protocol_id());
            live.destroy();
        }
        if self.table.window(id).is_some() {
            self.table.handle_close_request(id);
            self.table.close_window(id);
        }
    }

    /// The output's global went away: drop it and every layer surface on it.
    fn remove_output(&mut self, name: u32) {
        let output = OutputId(name);
        self.output_table.remove(output);
        for id in self.layers.remove_output(output) {
            self.drop_layer_surface(id);
        }
        if let Some(proxy) = self.output_proxies.remove(&name)
            && proxy.version() >= 3
        {
            proxy.release();
        }
    }
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            compositor: None,
            shm: None,
            wm_base: None,
            seat: None,
            seat_name: None,
            seats: BTreeMap::new(),
            output_proxies: HashMap::new(),
            output_table: OutputTable::default(),
            layer_shell: None,
            layers: LayerBook::default(),
            before_detach: Vec::new(),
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
        // Second round trip so every output's name, scale and `done` have arrived.
        queue
            .roundtrip(&mut state)
            .map_err(|err| io::Error::other(format!("Wayland output roundtrip failed: {err}")))?;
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
        // Raster and input both use logical pixels. The default surface scale
        // is one, including on mixed-scale outputs, just as it is for bars.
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
                role: LiveRole::Toplevel {
                    xdg_surface,
                    xdg_toplevel,
                },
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
        self.state.layers.remove(id);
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

    /// Whether the compositor offers `zwlr_layer_shell_v1`. Absence is a normal value:
    /// the caller falls back to per-view bars.
    pub fn layer_shell_support(&self) -> LayerShellSupport {
        LayerShellSupport::from_offered(
            self.state.layer_shell.as_ref().map(|(_, version)| *version),
        )
    }

    /// Outputs the compositor has fully announced, in advertised order.
    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.state.output_table.announced()
    }

    /// Outputs added or removed since the last call. Bars on a removed output are already
    /// gone by then (each reported as `CloseRequested`).
    pub fn take_output_changes(&mut self) -> Vec<OutputChange> {
        self.state.output_table.take_changes()
    }

    /// Whether `id` is a layer-shell surface (bar or overlay) rather than a toplevel.
    pub fn is_layer_surface(&self, id: WindowId) -> bool {
        self.state.layers.contains(id)
    }

    /// The output a layer surface was created on.
    pub fn layer_output(&self, id: WindowId) -> Option<OutputId> {
        self.state.layers.output_of(id)
    }

    /// Open a bar on `output`: full width, `height` pixels, on the top layer, anchored to
    /// `edge`, with an exclusive zone equal to `height` and no keyboard interactivity.
    /// Draw into it with `window_mut(id).raster` and `present(id)`, as for a toplevel.
    pub fn open_bar(
        &mut self,
        output: OutputId,
        edge: BarEdge,
        height: u32,
    ) -> io::Result<WindowId> {
        self.open_layer_surface(output, LayerSpec::bar(edge, height)?)
    }

    /// Open an overlay-layer surface at `rect` (output-local pixels) with `on_demand`
    /// keyboard interactivity. Key events arrive as `WindowEvent::Key` for the returned
    /// id once the compositor gives it focus; Esc handling stays with the caller. Close it
    /// with `close_window`.
    pub fn open_overlay(&mut self, output: OutputId, rect: PixelRect) -> io::Result<WindowId> {
        self.open_layer_surface(output, LayerSpec::overlay(rect)?)
    }

    fn open_layer_surface(&mut self, output: OutputId, spec: LayerSpec) -> io::Result<WindowId> {
        let support = self.layer_shell_support();
        let Some((shell, _)) = self.state.layer_shell.clone() else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "compositor does not offer zwlr_layer_shell_v1",
            ));
        };
        if spec.keyboard == LayerKeyboard::OnDemand && !support.supports_on_demand() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "zwlr_layer_shell_v1 is older than version 4 (no on_demand keyboard)",
            ));
        }
        let Some(output_proxy) = self.state.output_proxies.get(&output.raw()).cloned() else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "unknown or removed output",
            ));
        };
        let Some(compositor) = self.state.compositor.clone() else {
            return Err(io::Error::other("wl_compositor unavailable"));
        };
        let id = self.state.table.open_window(
            WindowConfig::new(spec.namespace, spec.namespace),
            spec.initial_pixels(),
        )?;
        let qh = self.queue.handle();
        let surface = compositor.create_surface(&qh, ());
        let level = match spec.level {
            LayerLevel::Top => zwlr_layer_shell_v1::Layer::Top,
            LayerLevel::Overlay => zwlr_layer_shell_v1::Layer::Overlay,
        };
        let layer_surface = shell.get_layer_surface(
            &surface,
            Some(&output_proxy),
            level,
            spec.namespace.to_owned(),
            &qh,
            id,
        );
        layer_surface.set_size(spec.size.0, spec.size.1);
        layer_surface.set_anchor(Anchor::from_bits_truncate(spec.anchors.bits()));
        layer_surface.set_exclusive_zone(spec.exclusive_zone);
        layer_surface.set_margin(
            spec.margin.top,
            spec.margin.right,
            spec.margin.bottom,
            spec.margin.left,
        );
        layer_surface.set_keyboard_interactivity(match spec.keyboard {
            LayerKeyboard::None => KeyboardInteractivity::None,
            LayerKeyboard::OnDemand => KeyboardInteractivity::OnDemand,
        });
        surface.commit();

        self.state
            .surface_to_window
            .insert(surface.id().protocol_id(), id);
        self.state.live.insert(
            id,
            LiveWindow {
                surface,
                role: LiveRole::Layer(layer_surface),
                pool: None,
                configured: false,
            },
        );
        self.state.layers.add(id, output);
        if let Err(err) = self.connection.flush() {
            // Leave nothing the caller can't reach: destroy the surface and drop its slot,
            // so a retry doesn't create a second bar on the same edge.
            self.close_window(id);
            return Err(map_wayland_err("Wayland flush failed", err));
        }
        Ok(id)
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

    /// Before changing a sign-in prompt, also discard input already readable
    /// on the socket. Never accept a new answer behind a continuous backlog.
    pub fn drain_prompt_input(&mut self) -> io::Result<()> {
        for _ in 0..64 {
            let read = poll_queue(
                &self.connection,
                &mut self.queue,
                &mut self.state,
                Duration::ZERO,
            )?;
            self.drain_input()?;
            if !read {
                self.state.xkb.reset_compose();
                return Ok(());
            }
        }
        Err(io::Error::other("Wayland input did not drain"))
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
        self.state.before_detach.retain(|event| {
            !matches!(
                event,
                WindowEvent::Key { .. }
                    | WindowEvent::PointerMove { .. }
                    | WindowEvent::PointerButton { .. }
                    | WindowEvent::PointerScroll { .. }
            )
        });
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
            // Everything else is solid, which spares the compositor blending it.
            let see_through = self
                .state
                .table
                .window(id)
                .is_some_and(|slot| slot.config.app_id == crate::layer::NAMESPACE_OVERLAY);
            let format = if see_through {
                wl_shm::Format::Argb8888
            } else {
                wl_shm::Format::Xrgb8888
            };
            let new_pool = ShmPool::create(&shm, id, pool_id, pixels_size, format, &qh)?;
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
        crate::shm::clear_cells(&slot.holes, pixels_size, dst);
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
        poll_queue(&self.connection, &mut self.queue, &mut self.state, timeout)?;
        self.present_pending()?;
        let mut events = self.state.table.drain_events();
        if !self.state.before_detach.is_empty() {
            let mut first = std::mem::take(&mut self.state.before_detach);
            first.append(&mut events);
            return Ok(first);
        }
        Ok(events)
    }

    /// Kept for callers that explicitly allow delete-only batches.
    pub fn poll_events_allow_empty_read(
        &mut self,
        timeout: Duration,
    ) -> io::Result<Vec<WindowEvent>> {
        self.poll_events(timeout)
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
            slot.clear_region(kind);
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
delegate_noop!(ClientState: ignore ZwlrLayerShellV1);

impl Dispatch<wl_registry::WlRegistry, ()> for ClientState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let (name, interface, version) = match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => (name, interface, version),
            wl_registry::Event::GlobalRemove { name } => {
                if state.output_proxies.contains_key(&name) {
                    state.remove_output(name);
                }
                state.seats.remove(&name);
                if state.seat_name == Some(name)
                    && let Some(seat) = state.seat.clone()
                {
                    state.set_devices(&seat, wl_seat::Capability::empty(), qh);
                    state.seat = None;
                    state.seat_name = None;
                    if seat.version() >= 5 {
                        seat.release();
                    }
                    state.take_seat(registry, qh);
                }
                return;
            }
            _ => return,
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
                // One writer, one seat. Taking another would leave the devices of the first.
                state.seats.insert(name, version);
                state.take_seat(registry, qh);
            }
            "wl_output" => {
                state.output_table.add(OutputId(name));
                state
                    .output_proxies
                    .insert(name, registry.bind(name, version.min(4), qh, name));
            }
            "zwlr_layer_shell_v1" => {
                let bound = version.min(MAX_LAYER_SHELL_VERSION);
                state.layer_shell = Some((registry.bind(name, bound, qh, ()), bound));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let output = OutputId(*name);
        match event {
            wl_output::Event::Name { name } => state.output_table.set_name(output, name),
            wl_output::Event::Done => state.output_table.mark_done(output),
            wl_output::Event::Scale { factor } => {
                let scale = factor.max(1);
                state.output_table.set_scale(output, scale);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, WindowId> for ClientState {
    fn event(
        state: &mut Self,
        layer_surface: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        window_id: &WindowId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer_surface.ack_configure(serial);
                if let Some(live) = state.live.get_mut(window_id) {
                    live.configured = true;
                }
                if let Some(current) = state.table.window(*window_id).map(|slot| slot.pixels_size) {
                    let pixels = resolve_configure(current, width, height);
                    state.table.handle_configure(*window_id, pixels);
                }
            }
            zwlr_layer_surface_v1::Event::Closed => state.drop_layer_surface(*window_id),
            _ => {}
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
        if state.seat.as_ref() != Some(seat) {
            return;
        }
        state.set_devices(seat, caps, qh);
    }
}

impl ClientState {
    /// Bind a seat if there is one and none is bound. They are only announced once.
    fn take_seat(&mut self, registry: &wl_registry::WlRegistry, qh: &QueueHandle<Self>) {
        if self.seat.is_none()
            && let Some((&name, &version)) = self.seats.first_key_value()
        {
            self.seat = Some(registry.bind(name, version.min(7), qh, ()));
            self.seat_name = Some(name);
        }
    }

    fn set_devices(
        &mut self,
        seat: &wl_seat::WlSeat,
        caps: wl_seat::Capability,
        qh: &QueueHandle<Self>,
    ) {
        let state = self;
        let keys = caps.contains(wl_seat::Capability::Keyboard);
        let pointer = caps.contains(wl_seat::Capability::Pointer);
        if !pointer && state.pointer.is_some() {
            // What the pointer did last goes with it, so that no button stays down. What was
            // typed stays, also when the keyboard goes: it's the writer's words.
            state.before_detach.extend(state.table.drain_events());
            state.before_detach.retain(|event| {
                !matches!(
                    event,
                    WindowEvent::PointerMove { .. }
                        | WindowEvent::PointerButton { .. }
                        | WindowEvent::PointerScroll { .. }
                )
            });
        }
        if keys {
            state
                .keyboard
                .get_or_insert_with(|| seat.get_keyboard(qh, ()));
        } else if let Some(old) = state.keyboard.take() {
            state.repeat_info = None;
            state.xkb.forget_keymap();
            if let Some(id) = state.table.keyboard_focus() {
                state.table.handle_keyboard_leave(id);
            }
            if old.version() >= 3 {
                old.release();
            }
        }
        if pointer {
            state
                .pointer
                .get_or_insert_with(|| seat.get_pointer(qh, ()));
        } else if let Some(old) = state.pointer.take() {
            if let Some(id) = state.table.pointer_focus() {
                state.table.handle_pointer_leave(id);
                if let Some(slot) = state.table.window_mut(id) {
                    slot.pointer_cell = crate::CellPos { column: 0, row: 0 };
                }
            }
            if old.version() >= 3 {
                old.release();
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ClientState {
    fn event(
        state: &mut Self,
        device: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.keyboard.as_ref() != Some(device) {
            return;
        }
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
        device: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.pointer.as_ref() != Some(device) {
            return;
        }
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

#[cfg(any(test, feature = "test-presenter"))]
impl WaylandPresenter {
    pub fn name_output_for_test(&mut self, output: OutputId, name: &str) {
        self.state.output_table.set_name(output, name.into());
    }

    /// A presenter on a socket nobody answers, with a fake output and layer shell bound
    /// the way the registry would have bound them.
    pub fn layer_presenter(
        outputs: &[u32],
        with_shell: bool,
    ) -> Result<(WaylandPresenter, std::os::unix::net::UnixStream), Box<dyn std::error::Error>>
    {
        let (client, wire) = std::os::unix::net::UnixStream::pair()?;
        let connection = Connection::from_socket(client)?;
        let queue = connection.new_event_queue();
        let qh = queue.handle();
        let registry = connection.display().get_registry(&qh, ());
        let mut state = ClientState {
            compositor: Some(registry.bind(1, 5, &qh, ())),
            shm: Some(registry.bind(2, 1, &qh, ())),
            ..ClientState::default()
        };
        if with_shell {
            state.layer_shell = Some((registry.bind(3, 4, &qh, ()), 4));
        }
        for &name in outputs {
            state.output_table.add(OutputId(name));
            state
                .output_proxies
                .insert(name, registry.bind(name, 4, &qh, name));
            state.output_table.mark_done(OutputId(name));
        }
        let presenter = WaylandPresenter {
            connection,
            queue,
            state,
            primary_window: None,
        };
        Ok((presenter, wire))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixStream};
    use wayland_client::{DispatchError, backend::WaylandError};

    #[test]
    fn changing_prompt_discards_keys_waiting_on_the_socket()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut p, mut wire) = WaylandPresenter::layer_presenter(&[], false)?;
        let qh = p.queue.handle();
        let registry = p.connection.display().get_registry(&qh, ());
        let seat: wl_seat::WlSeat = registry.bind(5, 7, &qh, ());
        p.state
            .set_devices(&seat, wl_seat::Capability::Keyboard, &qh);
        let keyboard = p.state.keyboard.as_ref().unwrap().id().protocol_id();
        let id = p
            .state
            .table
            .open_window(WindowConfig::new("test", "Test"), DEFAULT_PIXELS)?;
        p.state.table.handle_keyboard_enter(id);
        let mut press = |key| {
            // wl_keyboard.key (opcode 3), serial, time, evdev key, pressed.
            for word in [keyboard, (24 << 16) | 3, 1, 0, key, 1] {
                wire.write_all(&word.to_ne_bytes())?;
            }
            std::io::Result::Ok(())
        };
        press(30)?;
        p.drain_prompt_input()?;
        press(31)?;
        let events = p.poll_events(Duration::ZERO)?;
        assert!(matches!(
            &events[..],
            [
                WindowEvent::FocusGained { .. },
                WindowEvent::Key { keysym: 31, .. }
            ]
        ));
        Ok(())
    }

    #[test]
    fn changing_prompt_forgets_a_pending_accent() -> Result<(), Box<dyn std::error::Error>> {
        let (mut p, _wire) = WaylandPresenter::layer_presenter(&[], false)?;
        let xkb = &mut p.state.xkb;
        assert!(xkb.load_named_layout("us", "intl"));
        assert!(xkb.load_compose_buffer(b"<dead_acute> <e> : \"\xc3\xa9\" eacute\n".to_vec()));
        assert!(xkb.translate_key(40, true).is_none());
        p.drain_prompt_input()?;
        let (_, text, _) = p.state.xkb.translate_key(18, true).unwrap();
        assert_eq!(text.as_deref(), Some("e"));
        Ok(())
    }

    #[test]
    fn ordinary_poll_accepts_a_delete_only_read() -> Result<(), Box<dyn std::error::Error>> {
        let (mut p, mut wire) = WaylandPresenter::layer_presenter(&[], false)?;
        let qh = p.queue.handle();
        let surface = p.state.compositor.as_ref().unwrap().create_surface(&qh, ());
        let id = surface.id().protocol_id();
        surface.destroy();
        for word in [1u32, (12 << 16) | 1, id] {
            wire.write_all(&word.to_ne_bytes())?;
        }
        assert!(p.poll_events(Duration::ZERO)?.is_empty());
        drop(wire);
        assert!(p.poll_events(Duration::ZERO).is_err());
        Ok(())
    }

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
        let LiveRole::Toplevel {
            xdg_surface,
            xdg_toplevel,
        } = &live.role
        else {
            return Err("companion is not a toplevel".into());
        };
        let deleted = [xdg_toplevel.id(), xdg_surface.id(), live.surface.id()];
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
    fn toplevel_keeps_logical_extent_across_output_scales() -> Result<(), Box<dyn std::error::Error>>
    {
        use std::io::Read;
        let (mut p, mut wire) = WaylandPresenter::layer_presenter(&[10, 11], false)?;
        let qh = p.queue.handle();
        let registry = p.connection.display().get_registry(&qh, ());
        p.state.wm_base = Some(registry.bind(4, 5, &qh, ()));
        let mut windows = Vec::new();
        for (name, factor, width) in [(10, 1, 960), (11, 2, 961)] {
            let output = p.state.output_proxies[&name].clone();
            <ClientState as Dispatch<wl_output::WlOutput, u32>>::event(
                &mut p.state,
                &output,
                wl_output::Event::Scale { factor },
                &name,
                &p.connection,
                &qh,
            );
            let size = PixelSize {
                width,
                height: width - 420,
            };
            let id = p.open_window(WindowConfig::new("test", "Test"), DEFAULT_PIXELS)?;
            p.state.table.handle_configure(id, size);
            p.state.live.get_mut(&id).unwrap().configured = true;
            assert!(p.present(id)?);
            let slot = p.window(id).unwrap();
            let cells = slot.cell_size;
            p.state.table.handle_pointer_enter(
                id,
                f64::from(width - 1),
                f64::from(size.height - 1),
            );
            let pos = p.window(id).unwrap().pointer_cell;
            assert_eq!((pos.column + 1, pos.row + 1), (cells.columns, cells.rows));
            windows.push((id, size));
        }
        assert!(p.outputs().iter().any(|output| output.scale == 2));
        p.state.remove_output(11);
        p.connection.flush()?;
        wire.set_nonblocking(true)?;
        let mut bytes = Vec::new();
        let err = wire.read_to_end(&mut bytes).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        let words = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_ne_bytes)
            .collect::<Vec<_>>();
        for (id, size) in windows {
            let live = &p.state.live[&id];
            let mut scale = 1;
            let mut attached = None;
            let mut at = 0;
            while at < words.len() {
                let header = words[at + 1];
                if words[at] == live.surface.id().protocol_id() {
                    match header & 0xffff {
                        8 => scale = words[at + 2],
                        1 => attached = Some(words[at + 2]),
                        _ => {}
                    }
                }
                assert!(header >> 16 >= 8);
                at += (header >> 16) as usize / 4;
            }
            let pool = live.pool.as_ref().unwrap();
            assert!(attached.is_some());
            assert_eq!(pool.size.width, size.width * scale);
            assert_eq!(pool.size.height, size.height * scale);
        }
        Ok(())
    }

    #[test]
    fn rc36_i244_rebind_only_the_removed_device() -> Result<(), Box<dyn std::error::Error>> {
        let (mut p, _wire) = WaylandPresenter::layer_presenter(&[], false)?;
        let qh = p.queue.handle();
        let registry = p.connection.display().get_registry(&qh, ());
        let seat: wl_seat::WlSeat = registry.bind(5, 7, &qh, ());
        p.state.seat = Some(seat.clone());
        let id = p
            .state
            .table
            .open_window(WindowConfig::new("test", "Test"), DEFAULT_PIXELS)?;
        let caps = |state: &mut ClientState, value| {
            <ClientState as Dispatch<wl_seat::WlSeat, ()>>::event(
                state,
                &seat,
                wl_seat::Event::Capabilities {
                    capabilities: WEnum::Value(value),
                },
                &(),
                &p.connection,
                &qh,
            );
        };
        let k = wl_seat::Capability::Keyboard;
        let m = wl_seat::Capability::Pointer;
        caps(&mut p.state, k | m);
        let old = p.state.keyboard.clone().unwrap();
        let pointer = p.state.pointer.clone().unwrap();
        p.state.table.handle_keyboard_enter(id);
        p.state.table.handle_pointer_enter(id, 30.0, 30.0);
        p.state.repeat_info = Some((20, 300));
        caps(&mut p.state, m);
        assert!(p.state.keyboard.is_none() && p.state.repeat_info.is_none());
        assert_eq!(p.state.table.keyboard_focus(), None);
        assert_eq!(p.state.table.pointer_focus(), Some(id));
        caps(&mut p.state, k | m);
        let new = p.state.keyboard.clone().unwrap();
        assert_ne!(old, new);
        assert_eq!(p.state.pointer.as_ref(), Some(&pointer));
        <ClientState as Dispatch<wl_keyboard::WlKeyboard, ()>>::event(
            &mut p.state,
            &old,
            wl_keyboard::Event::RepeatInfo {
                rate: 10,
                delay: 100,
            },
            &(),
            &p.connection,
            &qh,
        );
        assert!(p.state.repeat_info.is_none());
        caps(&mut p.state, k);
        assert!(p.state.pointer.is_none());
        assert_eq!(p.state.table.pointer_focus(), None);
        caps(&mut p.state, k | m);
        assert_ne!(p.state.pointer.as_ref(), Some(&pointer));
        assert_eq!(p.state.keyboard.as_ref(), Some(&new));

        // A second seat changes nothing. Once the first has gone, the second is taken.
        p.state.seat_name = Some(5);
        p.state.seats.insert(5, 7);
        let registry_event = |state: &mut ClientState, event| {
            <ClientState as Dispatch<wl_registry::WlRegistry, ()>>::event(
                state,
                &registry,
                event,
                &(),
                &p.connection,
                &qh,
            );
        };
        let second = || wl_registry::Event::Global {
            name: 6,
            interface: "wl_seat".into(),
            version: 7,
        };
        registry_event(&mut p.state, second());
        assert_eq!(p.state.seat.as_ref(), Some(&seat));
        registry_event(&mut p.state, wl_registry::Event::GlobalRemove { name: 5 });
        assert!(p.state.keyboard.is_none() && p.state.pointer.is_none());
        assert!(p.state.seat.is_some() && p.state.seat.as_ref() != Some(&seat));
        registry_event(&mut p.state, wl_registry::Event::GlobalRemove { name: 6 });
        assert!(p.state.seat.is_none());
        Ok(())
    }

    #[test]
    fn what_was_typed_before_the_keyboard_went_is_kept() -> Result<(), Box<dyn std::error::Error>> {
        let (mut p, _wire) = WaylandPresenter::layer_presenter(&[], false)?;
        let qh = p.queue.handle();
        let registry = p.connection.display().get_registry(&qh, ());
        let seat: wl_seat::WlSeat = registry.bind(5, 7, &qh, ());
        let id = p
            .state
            .table
            .open_window(WindowConfig::new("test", "Test"), DEFAULT_PIXELS)?;
        let (keys, pointer) = (wl_seat::Capability::Keyboard, wl_seat::Capability::Pointer);
        for left in [pointer, wl_seat::Capability::empty()] {
            p.state.set_devices(&seat, keys | pointer, &qh);
            p.state.table.handle_keyboard_enter(id);
            p.state.table.drain_events();
            let none = Modifiers::default();
            p.state.table.handle_key(0x61, Some("a".into()), none, true);
            p.state.set_devices(&seat, left, &qh);
            let mut events = std::mem::take(&mut p.state.before_detach);
            events.append(&mut p.state.table.drain_events());
            assert!(
                matches!(
                    &events[..],
                    [WindowEvent::Key { text: Some(text), .. }, WindowEvent::FocusLost { .. }]
                        if text == "a"
                ),
                "{events:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn missing_layer_shell_is_a_value_and_opening_is_unsupported()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut presenter, _wire) = WaylandPresenter::layer_presenter(&[10], false)?;
        assert_eq!(presenter.layer_shell_support(), LayerShellSupport::Absent);
        let err = presenter.open_bar(OutputId(10), BarEdge::Top, 16).err();
        assert_eq!(err.map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
        Ok(())
    }

    #[test]
    fn a_layer_open_that_cannot_flush_leaves_nothing_behind()
    -> Result<(), Box<dyn std::error::Error>> {
        // Nobody reads the other end, so the socket fills and a flush eventually fails.
        let (mut presenter, _wire) = WaylandPresenter::layer_presenter(&[10], true)?;
        let mut opened = 0;
        let mut failed = false;
        for _ in 0..100_000 {
            match presenter.open_bar(OutputId(10), BarEdge::Top, 16) {
                Ok(_) => opened += 1,
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        assert!(failed, "the socket never filled");
        assert_eq!(presenter.state.layers.len(), opened, "layers");
        assert_eq!(presenter.state.live.len(), opened, "live");
        assert_eq!(presenter.state.table.window_count(), opened, "slots");
        Ok(())
    }

    #[test]
    fn bars_register_and_unplugging_an_output_drops_only_its_surfaces()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut presenter, _wire) = WaylandPresenter::layer_presenter(&[10, 11], true)?;
        assert_eq!(
            presenter.layer_shell_support(),
            LayerShellSupport::Available { version: 4 }
        );
        let top = presenter.open_bar(OutputId(10), BarEdge::Top, 16)?;
        let bottom = presenter.open_bar(OutputId(10), BarEdge::Bottom, 32)?;
        let other = presenter.open_bar(OutputId(11), BarEdge::Top, 16)?;
        let menu = presenter.open_overlay(
            OutputId(11),
            PixelRect {
                x: 8,
                y: 16,
                width: 160,
                height: 96,
            },
        )?;
        assert!(presenter.is_layer_surface(top));
        assert_eq!(presenter.layer_output(menu), Some(OutputId(11)));
        assert_eq!(
            presenter.window(top).map(|s| s.pixels_size.height),
            Some(16)
        );
        assert_eq!(
            presenter.window(bottom).map(|s| s.pixels_size.height),
            Some(32)
        );

        // Configure the first bar and present it, so a pool and buffers exist to be freed.
        presenter.state.table.handle_configure(
            top,
            PixelSize {
                width: 640,
                height: 16,
            },
        );
        if let Some(live) = presenter.state.live.get_mut(&top) {
            live.configured = true;
        }
        assert!(presenter.present(top)?);
        assert!(presenter.state.live[&top].pool.is_some());

        let _ = presenter.state.table.drain_events();
        presenter.state.remove_output(10);

        assert!(presenter.window(top).is_none());
        assert!(presenter.window(bottom).is_none());
        assert!(!presenter.state.live.contains_key(&top));
        assert!(!presenter.state.live.contains_key(&bottom));
        assert_eq!(presenter.state.surface_to_window.len(), 2);
        assert!(presenter.window(other).is_some());
        assert!(presenter.window(menu).is_some());
        assert_eq!(presenter.state.layers.len(), 2);
        assert_eq!(
            presenter.take_output_changes(),
            vec![
                OutputChange::Added(OutputId(10)),
                OutputChange::Added(OutputId(11)),
                OutputChange::Removed(OutputId(10)),
            ]
        );
        let closed: Vec<WindowId> = presenter
            .state
            .table
            .drain_events()
            .into_iter()
            .filter_map(|event| match event {
                WindowEvent::CloseRequested { window } => Some(window),
                _ => None,
            })
            .collect();
        assert_eq!(closed.len(), 2);
        assert!(closed.contains(&top) && closed.contains(&bottom));

        // A late present, a repeat teardown and a new bar on the dead output are all quiet.
        assert!(!presenter.present(top)?);
        presenter.state.drop_layer_surface(top);
        presenter.state.remove_output(10);
        let err = presenter.open_bar(OutputId(10), BarEdge::Top, 16).err();
        assert_eq!(err.map(|e| e.kind()), Some(io::ErrorKind::NotFound));

        presenter.close_window(menu);
        assert!(!presenter.is_layer_surface(menu));
        assert_eq!(presenter.state.layers.len(), 1);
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
