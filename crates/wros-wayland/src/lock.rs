//! A dedicated ext-session-lock connection. It binds no desktop or paste protocols.

use crate::{
    Modifiers, PixelSize, WindowId,
    client::{ShmPool, XkbState, map_wayland_err, poll_queue},
    shm::{BufferRing, blit_pixels_scaled, cells_for_pixels},
};
use ratatui::{Frame, Terminal};
use std::{
    collections::HashMap,
    fs::File,
    io,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{fs::FileExt, net::UnixStream},
    },
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_seat,
        wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1 as manager, ext_session_lock_surface_v1 as role,
    ext_session_lock_v1 as lock,
};
use wros_graphics::Pixels;
use xkbcommon::xkb::keysyms;

#[cfg(test)]
mod tests;

const OUTPUT_PIXEL_BUDGET: u64 = 24_000_000;
const BUFFER_RELEASE_WAIT: Duration = Duration::from_secs(1);

/// Input is delivered synchronously from the focused lock surface, never as queued text.
pub trait LockInput {
    fn clear_entry(&mut self);
    fn keyboard_status(&mut self, layout: &str, caps: bool);
    fn key(&mut self, sym: u32, text: &str, modifiers: Modifiers);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Pending,
    Locked,
    Unlocking,
    Unlocked,
    Failed,
}

#[derive(Clone, Copy)]
enum Sync {
    Heartbeat(u64),
    Unlock,
}

#[derive(Clone, Copy)]
struct Configure {
    serial: u32,
    logical: PixelSize,
}

struct HeldEdit {
    key: u32,
    next: Instant,
}

fn repeats_in_password(sym: u32) -> bool {
    use keysyms::*;
    [
        KEY_BackSpace,
        KEY_Delete,
        KEY_Home,
        KEY_Left,
        KEY_Right,
        KEY_End,
    ]
    .contains(&sym)
}

struct LockSurface {
    surface: wl_surface::WlSurface,
    role: role::ExtSessionLockSurfaceV1,
    pending: Option<Configure>,
    logical: Option<PixelSize>,
    pool: Option<ShmPool>,
    ring: BufferRing,
    terminal: Option<Terminal<Pixels>>,
    committed: bool,
    dirty: bool,
}

impl LockSurface {
    fn logical_size(&self) -> Option<PixelSize> {
        self.pending.map(|pending| pending.logical).or(self.logical)
    }

    fn destroy(self) {
        self.role.destroy();
        self.surface.destroy();
        if let Some(pool) = self.pool {
            pool.destroy();
        }
    }
}

struct Output {
    proxy: wl_output::WlOutput,
    scale: u32,
    next_scale: u32,
    surface: Option<LockSurface>,
}

struct State<I> {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    lock: Option<lock::ExtSessionLockV1>,
    outputs: HashMap<u32, Output>,
    seat: Option<(u32, wl_seat::WlSeat)>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    focus: Option<u32>,
    group: Option<u32>,
    xkb: XkbState,
    repeat_info: Option<(Duration, Duration)>,
    held_edit: Option<HeldEdit>,
    input: I,
    accepting_input: bool,
    input_sync: Option<u64>,
    phase: Phase,
    next_pool: u64,
    completed_sync: u64,
}

impl<I: LockInput + 'static> State<I> {
    fn create_surfaces(&mut self, qh: &QueueHandle<Self>) {
        let (Some(compositor), Some(lock)) = (&self.compositor, &self.lock) else {
            return;
        };
        if !matches!(self.phase, Phase::Pending | Phase::Locked) {
            return;
        }
        for (&name, output) in &mut self.outputs {
            if output.surface.is_none() {
                let surface = compositor.create_surface(qh, ());
                let role = lock.get_lock_surface(&surface, &output.proxy, qh, name);
                output.surface = Some(LockSurface {
                    surface,
                    role,
                    pending: None,
                    logical: None,
                    pool: None,
                    ring: BufferRing::new(),
                    terminal: None,
                    committed: false,
                    dirty: true,
                });
            }
        }
    }

    fn focused_form(&self) -> bool {
        self.focus
            .and_then(|name| self.outputs.get(&name))
            .and_then(|output| output.surface.as_ref())
            .is_some_and(|surface| surface.committed)
    }

    fn clear_entry(&mut self) {
        self.held_edit = None;
        self.xkb.reset_compose();
        self.input.clear_entry();
    }

    fn update_layout(&mut self) {
        if let Some((group, layout, caps)) = self.xkb.layout_status() {
            if self.group != Some(group) {
                self.clear_entry();
            }
            self.group = Some(group);
            self.input.keyboard_status(&layout, caps);
        } else {
            self.group = None;
            self.input.keyboard_status("", false);
        }
    }

    fn load_keymap(&mut self, file: &File, size: usize) {
        // Compositor clients can share one open file description, including its offset.
        let mut bytes = vec![0; size];
        if file.read_exact_at(&mut bytes, 0).is_ok()
            && let Some(text) = bytes.strip_suffix(&[0])
            && let Ok(text) = std::str::from_utf8(text)
        {
            self.xkb.load_keymap(text);
        }
    }

    fn accepts_keys(&self) -> bool {
        self.phase == Phase::Locked
            && self.input_ready()
            && self.group.is_some()
            && self.focused_form()
    }

    fn input_ready(&self) -> bool {
        self.accepting_input && self.input_sync.is_none()
    }

    fn repeat_edit(&mut self, now: Instant) {
        if let Some(held) = &mut self.held_edit
            && now >= held.next
        {
            let key = held.key;
            if self.accepts_keys()
                && let Some((sym, mods)) = self.xkb.key_symbol(key)
                && repeats_in_password(sym)
                && !mods.logo
                && let Some((interval, _)) = self.repeat_info
            {
                self.input.key(sym, "", mods);
                self.held_edit = Some(HeldEdit {
                    key,
                    next: now + interval,
                });
            } else {
                self.held_edit = None;
            }
        }
    }
}

/// The lock owns its connection. Dropping it on any error leaves sway's cover in place.
pub struct LockPresenter<I: LockInput + 'static> {
    connection: Connection,
    queue: EventQueue<State<I>>,
    state: State<I>,
    release_deadline: Option<Instant>,
}

impl<I: LockInput + 'static> LockPresenter<I> {
    pub fn connect(stream: UnixStream, input: I) -> io::Result<Self> {
        let connection = Connection::from_socket(stream).map_err(io::Error::other)?;
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let state = State {
            compositor: None,
            shm: None,
            lock: None,
            outputs: HashMap::new(),
            seat: None,
            keyboard: None,
            focus: None,
            group: None,
            xkb: XkbState::default(),
            repeat_info: None,
            held_edit: None,
            input,
            accepting_input: false,
            input_sync: None,
            phase: Phase::Pending,
            next_pool: 0,
            completed_sync: 0,
        };
        Ok(Self {
            connection,
            queue,
            state,
            release_deadline: None,
        })
    }

    pub fn requested(&self) -> bool {
        self.state.lock.is_some()
    }

    pub fn phase(&self) -> Phase {
        self.state.phase
    }

    pub fn input(&mut self) -> &mut I {
        &mut self.state.input
    }

    pub fn set_accepting_input(&mut self, accepting: bool) {
        if self.state.accepting_input && !accepting {
            self.state.held_edit = None;
            self.state.xkb.reset_compose();
        }
        self.state.accepting_input = accepting;
    }

    pub fn block_input_until_sync(&mut self, serial: u64) {
        self.state.held_edit = None;
        self.state.xkb.reset_compose();
        self.state.input_sync = Some(serial);
    }

    pub fn input_ready(&self) -> bool {
        self.state.input_ready()
    }

    pub fn repeat_timeout(&self) -> Option<Duration> {
        self.state
            .held_edit
            .as_ref()
            .map(|held| held.next.saturating_duration_since(Instant::now()))
    }

    pub fn paint_timeout(&self) -> Option<Duration> {
        self.release_deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    pub fn repeat_edit(&mut self) {
        self.state.repeat_edit(Instant::now());
    }

    pub fn dispatch(&mut self) -> io::Result<()> {
        poll_queue(
            &self.connection,
            &mut self.queue,
            &mut self.state,
            Duration::ZERO,
        )
        .map(|_| ())
    }

    pub fn flush(&self) -> io::Result<()> {
        self.connection
            .flush()
            .map_err(|err| map_wayland_err("Wayland lock flush failed", err))
    }

    pub fn redraw(&mut self) {
        for output in self.state.outputs.values_mut() {
            if let Some(surface) = &mut output.surface {
                surface.dirty = true;
            }
        }
    }

    pub fn paint(&mut self, mut draw: impl FnMut(&mut Frame, &I)) -> io::Result<usize> {
        if !matches!(self.state.phase, Phase::Pending | Phase::Locked) {
            return Ok(0);
        }
        let Some(shm) = self.state.shm.as_ref() else {
            return Ok(0);
        };
        let qh = self.queue.handle();
        let mut painted = 0;
        let mut unsupported = 0;
        let mut unsupported_focus = None;
        let mut awaiting_release = false;
        let mut pixels = self
            .state
            .outputs
            .values()
            .filter_map(|output| output.surface.as_ref()?.pool.as_ref())
            .map(|pool| pixels_in(pool.size))
            .sum::<u64>();
        // Drop stale allocations before painting so waiting outputs can use the freed
        // budget regardless of iteration order. The compositor still owns the cover.
        for output in self.state.outputs.values_mut() {
            if let Some(surface) = &mut output.surface
                && !surface.committed
                && let (Some(logical), Some(pool)) = (surface.logical_size(), surface.pool.as_ref())
            {
                let previous = pixels_in(pool.size);
                if fitting_size(
                    logical,
                    output.scale,
                    OUTPUT_PIXEL_BUDGET - (pixels - previous),
                )
                .is_none()
                    && let Some(pool) = surface.pool.take()
                {
                    pool.destroy();
                    surface.terminal = None;
                    surface.ring = BufferRing::new();
                    pixels -= previous;
                }
            }
        }
        for (&name, output) in &mut self.state.outputs {
            let Some(surface) = &mut output.surface else {
                continue;
            };
            let Some(logical) = surface.logical_size() else {
                continue;
            };
            // Reserve the frames already in use. A new output can use scale 1 or
            // wait behind the compositor's cover without displacing those forms.
            let previous = surface.pool.as_ref().map_or(0, |pool| pixels_in(pool.size));
            let available = OUTPUT_PIXEL_BUDGET - (pixels - previous);
            let Some((physical, scale)) = fitting_size(logical, output.scale, available) else {
                unsupported += 1;
                if self.state.phase == Phase::Locked && self.state.focus == Some(name) {
                    unsupported_focus = Some(name);
                }
                continue;
            };
            if !surface.dirty {
                continue;
            }
            if surface
                .pool
                .as_ref()
                .is_none_or(|pool| pool.size != physical)
                || surface.logical != Some(logical)
            {
                let cells = cells_for_pixels(logical);
                let terminal = Terminal::new(wros_graphics::raster(cells.columns, cells.rows))
                    .map_err(io::Error::other)?;
                self.state.next_pool += 1;
                let replacement = ShmPool::create(
                    shm,
                    WindowId(u64::from(name)),
                    self.state.next_pool,
                    physical,
                    wl_shm::Format::Xrgb8888,
                    &qh,
                )?;
                if let Some(old) = surface.pool.replace(replacement) {
                    old.destroy();
                }
                pixels = pixels - previous + pixels_in(physical);
                surface.terminal = Some(terminal);
                surface.ring = BufferRing::new();
            }
            let (Some(pool), Some(terminal)) = (surface.pool.as_mut(), surface.terminal.as_mut())
            else {
                continue;
            };
            let Some(index) = surface.ring.acquire() else {
                awaiting_release = true;
                continue;
            };
            terminal
                .draw(|frame| draw(frame, &self.state.input))
                .map_err(io::Error::other)?;
            let buffer = pool
                .slot_slice_mut(index)
                .ok_or_else(|| io::Error::other("invalid SHM slot"))?;
            if !blit_pixels_scaled(terminal.backend(), physical, scale, buffer) {
                return Err(io::Error::other("lock frame blit failed"));
            }
            // Each commit uses the latest configure and its exact logical size.
            if let Some(pending) = surface.pending.take() {
                surface.role.ack_configure(pending.serial);
            }
            surface.surface.set_buffer_scale(scale as i32);
            surface.surface.attach(Some(&pool.buffers[index]), 0, 0);
            surface
                .surface
                .damage_buffer(0, 0, physical.width as i32, physical.height as i32);
            surface.surface.commit();
            surface.logical = Some(logical);
            surface.committed = true;
            surface.dirty = false;
            painted += 1;
        }
        if let Some(name) = unsupported_focus {
            if !self.state.outputs.iter().any(|(&other, output)| {
                other != name && output.surface.as_ref().is_some_and(|form| form.committed)
            }) {
                if awaiting_release {
                    let now = Instant::now();
                    let deadline = self
                        .release_deadline
                        .get_or_insert(now + BUFFER_RELEASE_WAIT);
                    if now < *deadline {
                        return Ok(painted);
                    }
                }
                return Err(io::Error::other("no lock output fits the rendering budget"));
            }
            // Sway refocuses a mapped form when the old role is destroyed. A fresh
            // role can receive configures under the compositor's cover until it fits.
            if let Some(surface) = self
                .state
                .outputs
                .get_mut(&name)
                .and_then(|output| output.surface.take())
            {
                self.state.focus = None;
                self.state.clear_entry();
                surface.destroy();
                self.state.create_surfaces(&qh);
            }
        } else if unsupported != 0 && unsupported == self.state.outputs.len() {
            return Err(io::Error::other("no lock output fits the rendering budget"));
        }
        self.release_deadline = None;
        Ok(painted)
    }

    pub fn sync(&self, serial: u64) {
        self.connection
            .display()
            .sync(&self.queue.handle(), Sync::Heartbeat(serial));
    }

    pub fn completed_sync(&self) -> u64 {
        self.state.completed_sync
    }

    pub fn can_unlock(&self) -> bool {
        self.state.phase == Phase::Locked && self.input_ready() && self.state.focused_form()
    }

    /// The caller must have a current PAM success. The compositor acknowledgement, focused
    /// committed form and input gate must still be current at the point of the request.
    pub fn unlock_after_authentication(&mut self) -> io::Result<()> {
        if !self.can_unlock() {
            return Err(io::Error::other("lock no longer ready to unlock"));
        }
        let lock = self
            .state
            .lock
            .take()
            .ok_or_else(|| io::Error::other("lock object missing"))?;
        self.state.phase = Phase::Unlocking;
        self.state.accepting_input = false;
        self.state.clear_entry();
        lock.unlock_and_destroy();
        for output in self.state.outputs.values_mut() {
            if let Some(surface) = output.surface.take() {
                surface.destroy();
            }
        }
        self.connection
            .display()
            .sync(&self.queue.handle(), Sync::Unlock);
        Ok(())
    }
}

impl<I: LockInput + 'static> AsFd for LockPresenter<I> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.connection.as_fd()
    }
}

fn pixels_in(size: PixelSize) -> u64 {
    u64::from(size.width) * u64::from(size.height)
}

fn fitting_size(logical: PixelSize, scale: u32, available: u64) -> Option<(PixelSize, u32)> {
    [scale, 1].into_iter().find_map(|scale| {
        physical_size(logical, scale)
            .filter(|&size| pixels_in(size) <= available)
            .map(|size| (size, scale))
    })
}

fn physical_size(logical: PixelSize, scale: u32) -> Option<PixelSize> {
    let width = logical.width.saturating_mul(scale);
    let height = logical.height.saturating_mul(scale);
    let size = PixelSize { width, height };
    (width != 0
        && height != 0
        && width <= 8_192
        && height <= 8_192
        && pixels_in(size) <= 12_000_000)
        .then_some(size)
}

macro_rules! ignore_events {
    ($($object:ty),+ $(,)?) => {
        $(impl<I: LockInput + 'static> Dispatch<$object, ()> for State<I> {
            fn event(_: &mut Self, _: &$object, _: <$object as Proxy>::Event, _: &(),
                _: &Connection, _: &QueueHandle<Self>) {}
        })+
    };
}

ignore_events!(
    wl_compositor::WlCompositor,
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
    manager::ExtSessionLockManagerV1
);

impl<I: LockInput + 'static> Dispatch<wl_registry::WlRegistry, ()> for State<I> {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_compositor" if version >= 4 && state.compositor.is_none() => {
                    state.compositor = Some(registry.bind(name, version.min(5), qh, ()));
                }
                "wl_shm" if state.shm.is_none() => {
                    state.shm = Some(registry.bind(name, 1, qh, ()));
                }
                "ext_session_lock_manager_v1"
                    if state.lock.is_none() && state.phase == Phase::Pending =>
                {
                    let manager: manager::ExtSessionLockManagerV1 = registry.bind(name, 1, qh, ());
                    state.lock = Some(manager.lock(qh, ()));
                    manager.destroy();
                }
                "wl_seat" if version >= 5 && state.seat.is_none() => {
                    state.seat = Some((name, registry.bind(name, version.min(7), qh, ())));
                }
                "wl_output" if version >= 3 => {
                    let proxy = registry.bind(name, 3, qh, name);
                    state.outputs.insert(
                        name,
                        Output {
                            proxy,
                            scale: 1,
                            next_scale: 1,
                            surface: None,
                        },
                    );
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(output) = state.outputs.remove(&name) {
                    if state.focus == Some(name) {
                        state.focus = None;
                        state.clear_entry();
                    }
                    if let Some(surface) = output.surface {
                        surface.destroy();
                    }
                    output.proxy.release();
                }
                if state.seat.as_ref().is_some_and(|(id, _)| *id == name) {
                    // A replacement locker rediscovering the seat can accept input again.
                    state.phase = Phase::Failed;
                }
            }
            _ => {}
        }
        state.create_surfaces(qh);
    }
}

impl<I: LockInput + 'static> Dispatch<lock::ExtSessionLockV1, ()> for State<I> {
    fn event(
        state: &mut Self,
        proxy: &lock::ExtSessionLockV1,
        event: lock::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            lock::Event::Locked if state.phase == Phase::Pending => state.phase = Phase::Locked,
            lock::Event::Finished => {
                if state.phase == Phase::Pending {
                    proxy.destroy();
                }
                state.phase = Phase::Failed;
                state.clear_entry();
            }
            _ => state.phase = Phase::Failed,
        }
    }
}

impl<I: LockInput + 'static> Dispatch<role::ExtSessionLockSurfaceV1, u32> for State<I> {
    fn event(
        state: &mut Self,
        _: &role::ExtSessionLockSurfaceV1,
        event: role::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let role::Event::Configure {
            serial,
            width,
            height,
        } = event
            && let Some(surface) = state
                .outputs
                .get_mut(name)
                .and_then(|output| output.surface.as_mut())
        {
            let logical = PixelSize { width, height };
            // A screen that comes back on says its size again. The form it had is still
            // there, and so is what the writer has typed since waking (#315).
            let same = surface.committed && surface.logical == Some(logical);
            surface.pending = Some(Configure { serial, logical });
            surface.committed = same;
            surface.dirty = true;
            if !same && state.focus == Some(*name) {
                state.clear_entry();
            }
        }
    }
}

impl<I: LockInput + 'static> Dispatch<wl_output::WlOutput, u32> for State<I> {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(name) else {
            return;
        };
        match event {
            wl_output::Event::Scale { factor } => output.next_scale = factor.max(1) as u32,
            wl_output::Event::Done if output.next_scale != output.scale => {
                output.scale = output.next_scale;
                if let Some(surface) = &mut output.surface {
                    surface.dirty = true;
                }
            }
            _ => {}
        }
    }
}

impl<I: LockInput + 'static> Dispatch<wl_buffer::WlBuffer, (WindowId, u64, usize)> for State<I> {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        &(window, pool, index): &(WindowId, u64, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release)
            && let Some(surface) = state
                .outputs
                .get_mut(&(window.0 as u32))
                .and_then(|output| output.surface.as_mut())
            && surface
                .pool
                .as_ref()
                .is_some_and(|current| current.pool_id == pool)
        {
            surface.ring.release(index);
        }
    }
}

impl<I: LockInput + 'static> Dispatch<wl_callback::WlCallback, Sync> for State<I> {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        sync: &Sync,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match sync {
            Sync::Heartbeat(serial) => {
                state.completed_sync = *serial;
                if state.input_sync == Some(*serial) {
                    state.input_sync = None;
                }
            }
            Sync::Unlock if state.phase == Phase::Unlocking => state.phase = Phase::Unlocked,
            Sync::Unlock => state.phase = Phase::Failed,
        }
    }
}

impl<I: LockInput + 'static> Dispatch<wl_seat::WlSeat, ()> for State<I> {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Keyboard) {
                if state.keyboard.is_none() {
                    state.keyboard = Some(seat.get_keyboard(qh, ()));
                }
            } else if let Some(keyboard) = state.keyboard.take() {
                keyboard.release();
                state.focus = None;
                state.clear_entry();
                state.repeat_info = None;
                state.xkb.forget_keymap();
                state.update_layout();
            }
        }
    }
}

impl<I: LockInput + 'static> Dispatch<wl_keyboard::WlKeyboard, ()> for State<I> {
    fn event(
        state: &mut Self,
        keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.keyboard.as_ref() != Some(keyboard) {
            return;
        }
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                state.clear_entry();
                state.xkb.forget_keymap();
                if format == WEnum::Value(wl_keyboard::KeymapFormat::XkbV1) && size <= 1024 * 1024 {
                    state.load_keymap(&File::from(fd), size as usize);
                }
                state.update_layout();
            }
            wl_keyboard::Event::Enter { surface, .. } => {
                state.clear_entry();
                state.focus = state.outputs.iter().find_map(|(&name, output)| {
                    output
                        .surface
                        .as_ref()
                        .filter(|lock| lock.surface == surface)
                        .map(|_| name)
                });
                // The compositor follows enter with a modifiers event for the actual keyboard.
                state.group = None;
            }
            wl_keyboard::Event::Leave { .. } => {
                state.focus = None;
                state.clear_entry();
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
                state.update_layout();
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                state.held_edit = None;
                state.repeat_info = (rate > 0 && delay >= 0).then(|| {
                    (
                        Duration::from_millis((1000 / rate as u64).max(1)),
                        Duration::from_millis(delay as u64),
                    )
                });
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(key_state),
                ..
            } => match key_state {
                wl_keyboard::KeyState::Pressed if state.accepts_keys() => {
                    state.held_edit = None;
                    state.xkb.with_key_text(key, |sym, text, mods| {
                        state.input.key(sym, text, mods);
                        if repeats_in_password(sym)
                            && !mods.logo
                            && let Some((_, delay)) = state.repeat_info
                        {
                            state.held_edit = Some(HeldEdit {
                                key,
                                next: Instant::now() + delay,
                            });
                        }
                    });
                }
                wl_keyboard::KeyState::Released
                    if state.held_edit.as_ref().is_some_and(|held| held.key == key) =>
                {
                    state.held_edit = None;
                }
                _ => {}
            },
            _ => {}
        }
    }
}
